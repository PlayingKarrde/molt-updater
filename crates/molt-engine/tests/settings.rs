//! What Settings asks of the engine: the portable apps folder, and opening Molt's places.

mod common;

use common::{Env, key, linux, portable};
use molt_core::config::Config;
use molt_core::state::{InstalledRecord, StateFile};
use molt_core::{AppType, MoltError};
use molt_engine::command::{Place, PortableRootChange};
use molt_engine::event::{Event, ToastAction, ToastKind};
use molt_engine::{Ack, Command, Query, Reply};

/// One installed app in the portable apps folder, with a file of the user's beside it.
fn env_with_app() -> Env {
    let env = Env::new(linux());
    let old = env.apps_dir();
    let dir = old.join("tool");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tool"), "program").unwrap();
    std::fs::write(dir.join("settings.ini"), "mine").unwrap();
    let mut def = portable("tool", &dir);
    def.dir = None;
    env.store()
        .save_config(&Config {
            portable_root: Some(old.to_string_lossy().into_owned()),
            apps: vec![def],
            ..Config::default()
        })
        .unwrap();
    let mut state = StateFile::default();
    state.apps.insert(
        key("tool", AppType::Portable),
        InstalledRecord {
            tag: "v1.0.0".into(),
            version: "1.0.0".into(),
            asset_name: None,
            installed_at: None,
            files: vec!["tool".into()],
            extra: Default::default(),
        },
    );
    env.store().save_state(&state).unwrap();
    env
}

fn change(root: &std::path::Path, apps: PortableRootChange) -> Command {
    Command::SetPortableRoot {
        root: Some(root.to_string_lossy().into_owned()),
        apps,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn moving_the_portable_folder_moves_the_apps_and_its_toast_undoes_it() {
    let env = env_with_app();
    let (old, new) = (env.apps_dir(), env.dir.path().join("elsewhere"));
    let mut engine = env.start();
    engine.ready().await;

    let impact = Query::PortableRootImpact {
        root: Some(new.to_string_lossy().into_owned()),
    };
    match engine.handle.query(impact).await.unwrap() {
        Reply::PortableRootImpact(moves) => assert_eq!(moves.len(), 1),
        other => panic!("{other:?}"),
    }

    let ack = engine.send(change(&new, PortableRootChange::Move)).await;
    assert!(matches!(ack, Ok(Ack::Relocated { .. })), "{ack:?}");
    let settings = |root: &std::path::Path| std::fs::read_to_string(root.join("tool/settings.ini"));
    assert_eq!(settings(&new).unwrap(), "mine");
    assert!(!old.join("tool").exists());

    let toast = engine
        .until("the Relocated toast", |e| {
            matches!(e, Event::Toast { toast } if matches!(toast.kind, ToastKind::Relocated { .. }))
        })
        .await;
    let Event::Toast { toast } = toast else {
        unreachable!()
    };
    let Some(ToastAction::Undo { undo }) = toast.action else {
        panic!("no Undo on {toast:?}");
    };
    engine
        .send(Command::Undo { expect: Some(undo) })
        .await
        .unwrap();
    assert_eq!(settings(&old).unwrap(), "mine");
    assert!(!new.join("tool").exists());
    assert_eq!(
        env.config().portable_root.as_deref(),
        Some(&*old.to_string_lossy())
    );
    engine.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leaving_the_apps_changes_only_the_setting() {
    let env = env_with_app();
    let (old, new) = (env.apps_dir(), env.dir.path().join("elsewhere"));
    let mut engine = env.start();
    engine.ready().await;
    let ack = engine.send(change(&new, PortableRootChange::Leave)).await;
    assert_eq!(ack.unwrap(), Ack::Done);
    assert!(old.join("tool/tool").exists());
    assert!(!new.join("tool").exists());
    assert_eq!(
        env.config().portable_root.as_deref(),
        Some(&*new.to_string_lossy())
    );
    engine.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn opening_molts_places() {
    let env = Env::new(linux());
    env.write_config(Vec::new());
    let mut engine = env.start();
    engine.ready().await;
    for place in [Place::ConfigFile, Place::ConfigFolder, Place::DataFolder] {
        engine.send(Command::OpenPlace { place }).await.unwrap();
    }
    let want = [
        &env.paths.config_file,
        &env.paths.config_dir,
        &env.paths.data_dir,
    ]
    .map(|p| p.to_string_lossy().into_owned());
    assert_eq!(*env.platform.0.opened.lock().unwrap(), want);
    let place = Place::PortableRoot;
    let refused = engine.send(Command::OpenPlace { place }).await;
    assert!(matches!(refused, Err(MoltError::PortableFolderUnset)));
    engine.stop().await;
}
