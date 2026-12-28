//! Categories: moving apps between them, and changing, renaming and removing them, each with
//! its undo. Files must follow the app, and nothing else may.

mod common;

use std::path::Path;

use common::{Env, installer, key, linux, portable};
use molt_core::config::{Category, Config};
use molt_core::state::{InstalledRecord, StateFile};
use molt_core::{AppType, MoltError};
use molt_engine::command::Place;
use molt_engine::job::UndoId;
use molt_engine::{Ack, Command};

/// `one` and `two` are portable and installed in Games; `setup` is an installer app there.
fn env() -> Env {
    let env = Env::new(linux());
    let root = env.apps_dir();
    let mut state = StateFile::default();
    let mut apps = Vec::new();
    for name in ["one", "two"] {
        let dir = root.join("games").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), "program").unwrap();
        std::fs::write(dir.join("settings.ini"), name).unwrap();
        let mut def = portable(name, &dir);
        def.dir = None;
        apps.push(def);
        state.apps.insert(
            key(name, AppType::Portable),
            InstalledRecord {
                tag: "v1.0.0".into(),
                version: "1.0.0".into(),
                asset_name: None,
                installed_at: None,
                files: vec![name.into()],
                extra: Default::default(),
            },
        );
    }
    apps.push(installer("setup"));
    for app in &mut apps {
        app.category = Some("Games".into());
    }
    let category = |name: &str, dir: &str| Category {
        name: name.into(),
        dir: root.join(dir).to_string_lossy().into_owned(),
        extra: Default::default(),
    };
    env.store()
        .save_config(&Config {
            portable_root: Some(root.join("loose").to_string_lossy().into_owned()),
            categories: vec![
                category("Games", "games"),
                category("Empty", "empty"),
                category("Tools", "tools"),
            ],
            apps,
            ..Config::default()
        })
        .unwrap();
    env.store().save_state(&state).unwrap();
    env
}

fn has(dir: &Path, name: &str) -> bool {
    std::fs::read_to_string(dir.join(name).join("settings.ini")).is_ok_and(|s| s == name)
}

fn names(env: &Env) -> Vec<String> {
    let categories = env.config().categories;
    categories.into_iter().map(|c| c.name).collect()
}

fn undo_id(ack: Result<Ack, MoltError>) -> UndoId {
    match ack {
        Ok(Ack::Undoable { undo }) => undo,
        other => panic!("not undoable: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn moving_an_app_takes_its_files_and_undo_brings_them_back() {
    let env = env();
    let root = env.apps_dir();
    let before = env.config();
    let mut e = env.start();
    e.ready().await;
    for (to, dir) in [(Some("tools"), "tools"), (None, "loose")] {
        let ack = e
            .send(Command::MoveToCategory {
                keys: vec![key("one", AppType::Portable)],
                category: to.map(Into::into),
            })
            .await;
        assert!(matches!(ack, Ok(Ack::Relocated { .. })), "{ack:?}");
        assert!(has(&root.join(dir), "one"), "{dir}");
        assert!(!root.join("games/one").exists());
        assert!(has(&root.join("games"), "two"));
        // The category's own spelling, not the caller's.
        let now = env.config().apps[0].category.clone();
        assert_eq!(now.as_deref(), to.map(|_| "Tools"));

        e.send(Command::Undo { expect: None }).await.unwrap();
        assert!(has(&root.join("games"), "one"));
        assert!(!root.join(dir).join("one").exists());
        assert_eq!(env.config(), before);
    }
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_installer_app_changes_category_without_moving_anything() {
    let env = env();
    let before = env.config();
    let mut e = env.start();
    e.ready().await;
    let ack = e
        .send(Command::MoveToCategory {
            keys: vec![key("setup", AppType::Installer)],
            category: Some("Tools".into()),
        })
        .await;
    let undo = undo_id(ack);
    assert_eq!(env.config().apps[2].category.as_deref(), Some("Tools"));
    e.send(Command::Undo { expect: Some(undo) }).await.unwrap();
    assert_eq!(env.config(), before);
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_taken_folder_stops_the_whole_move() {
    let env = env();
    let root = env.apps_dir();
    let before = env.config();
    // Someone else's file where `two` would go.
    std::fs::create_dir_all(root.join("tools")).unwrap();
    std::fs::write(root.join("tools/two"), "not a folder").unwrap();
    let mut e = env.start();
    e.ready().await;
    let ack = e
        .send(Command::MoveToCategory {
            keys: vec![key("one", AppType::Portable), key("two", AppType::Portable)],
            category: Some("Tools".into()),
        })
        .await;
    assert!(ack.is_err(), "{ack:?}");
    assert!(has(&root.join("games"), "one") && has(&root.join("games"), "two"));
    assert!(!root.join("tools/one").exists());
    let kept = std::fs::read_to_string(root.join("tools/two")).unwrap();
    assert_eq!(kept, "not a folder");
    assert_eq!(env.config(), before);
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_category_folder_change_moves_every_app_in_it() {
    let env = env();
    let root = env.apps_dir();
    let before = env.config();
    let mut e = env.start();
    e.ready().await;
    let ack = e
        .send(Command::EditCategory {
            name: "Games".into(),
            rename: None,
            dir: Some(root.join("play").to_string_lossy().into_owned()),
        })
        .await;
    assert!(matches!(ack, Ok(Ack::Relocated { ref moves }) if moves.len() == 2));
    assert!(has(&root.join("play"), "one") && has(&root.join("play"), "two"));
    assert!(!root.join("games/one").exists() && !root.join("games/two").exists());
    e.send(Command::Undo { expect: None }).await.unwrap();
    assert!(has(&root.join("games"), "one") && has(&root.join("games"), "two"));
    assert_eq!(env.config(), before);
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn renaming_keeps_the_apps_and_moves_no_files() {
    let env = env();
    let root = env.apps_dir();
    // Names match whatever their case, beyond ASCII too.
    let mut before = env.config();
    before.categories[0].name = "Études".into();
    before.apps[0].category = Some("éTUDES".into());
    before.apps[1].category = Some("Études".into());
    before.apps[2].category = Some("études".into());
    env.store().save_config(&before).unwrap();
    let mut e = env.start();
    e.ready().await;
    let ack = e
        .send(Command::EditCategory {
            name: "Études".into(),
            rename: Some("Play".into()),
            dir: None,
        })
        .await;
    let undo = undo_id(ack);
    assert_eq!(names(&env), ["Play", "Empty", "Tools"]);
    let apps = env.config().apps;
    assert!(apps.iter().all(|a| a.category.as_deref() == Some("Play")));
    assert!(has(&root.join("games"), "one"));

    let taken = Command::EditCategory {
        name: "Play".into(),
        rename: Some("tools".into()),
        dir: None,
    };
    assert!(e.send(taken).await.is_err());
    assert_eq!(names(&env), ["Play", "Empty", "Tools"]);

    e.send(Command::Undo { expect: Some(undo) }).await.unwrap();
    assert_eq!(env.config(), before);
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_an_empty_category_can_be_removed_and_undo_puts_it_back_in_place() {
    let env = env();
    let mut e = env.start();
    e.ready().await;
    let remove = |name: &str| Command::RemoveCategory { name: name.into() };
    let refused = e.send(remove("Games")).await;
    assert!(
        matches!(refused, Err(MoltError::CategoryNotEmpty { apps: 3, .. })),
        "{refused:?}"
    );
    let undo = undo_id(e.send(remove("Empty")).await);
    assert_eq!(names(&env), ["Games", "Tools"]);
    e.send(Command::Undo { expect: Some(undo) }).await.unwrap();
    assert_eq!(names(&env), ["Games", "Empty", "Tools"]);

    let place = Place::Category("tools".into());
    e.send(Command::OpenPlace { place }).await.unwrap();
    let tools = env.apps_dir().join("tools").to_string_lossy().into_owned();
    assert_eq!(*env.platform.0.opened.lock().unwrap(), [tools]);

    let order = vec!["Tools".into(), "Games".into()];
    e.send(Command::ReorderCategories { order }).await.unwrap();
    assert_eq!(names(&env), ["Tools", "Games", "Empty"]);
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reordering_apps_changes_nothing_but_their_order() {
    let env = env();
    let mut e = env.start();
    e.ready().await;
    let before = env.config();
    // Apps the order leaves out follow; ones that aren't tracked are ignored.
    let order = vec![
        key("setup", AppType::Installer),
        key("gone", AppType::Portable),
        key("two", AppType::Portable),
    ];
    e.send(Command::ReorderApps { order }).await.unwrap();
    let mut expected = before.clone();
    expected.apps.reverse();
    assert_eq!(env.config(), expected);
    let games = env.apps_dir().join("games");
    assert!(has(&games, "one") && has(&games, "two"));
    e.stop().await;
}
