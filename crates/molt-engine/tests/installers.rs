//! Retype persistence and the installer window watcher.

mod common;

use std::time::Duration;

use common::*;
use molt_core::AppType;
use molt_core::config::Config;
use molt_core::outcome::Outcome;
use molt_core::status::RowState;
use molt_engine::Command;
use molt_engine::command::{Selection, UpdateScope};
use molt_engine::event::Event;

fn with_root(env: &Env, apps: Vec<molt_core::config::AppDef>) {
    let config = Config {
        portable_root: Some(env.apps_dir().to_string_lossy().into_owned()),
        apps,
        ..Config::default()
    };
    env.store().save_config(&config).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_check_persists_a_retype() {
    let env = Env::new(windows());
    with_root(&env, vec![installer("tool")]);
    // The project ships only a portable zip for Windows.
    env.releases
        .set("tool", release("v2.0.0", &["tool-2.0.0-win-x64.zip"]));
    let mut e = env.start();
    e.ready().await;
    let s = e.check(Selection::All).await;
    assert_eq!(s.counts.available, 1, "{s:?}");
    let from = key("tool", AppType::Installer);
    let to = key("tool", AppType::Portable);
    assert!(e.seen.iter().any(|ev| matches!(
        ev,
        Event::AppRekeyed { from: f, to: t, .. } if *f == from && *t == to
    )));
    let cfg = env.config();
    assert_eq!(cfg.apps.len(), 1);
    assert_eq!(cfg.apps[0].app_type, AppType::Portable);
    // The default folder isn't pinned, so the app keeps following portableRoot.
    assert_eq!(cfg.apps[0].dir, None);
    let row = e.row(&to).await;
    assert!(
        matches!(row.state, RowState::AvailableToInstall { .. }),
        "{row:?}"
    );
    e.stop().await;
}

/// Reproduced from git-updater (`applyRetypes`): when the other type is already tracked,
/// the config is left alone, but the result still says the app was retyped.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_retype_onto_a_tracked_key_leaves_the_config_alone() {
    let env = Env::new(windows());
    with_root(
        &env,
        vec![
            installer("tool"),
            molt_core::config::AppDef::new(repo("tool"), AppType::Portable),
        ],
    );
    env.releases
        .set("tool", release("v2.0.0", &["tool-2.0.0-win-x64.zip"]));
    let before = std::fs::read(&env.paths.config_file).unwrap();
    let mut e = env.start();
    e.ready().await;
    e.check(Selection::Apps(vec![key("tool", AppType::Installer)]))
        .await;
    let r = e
        .seen
        .iter()
        .find_map(|ev| match ev {
            Event::JobFinished { result, .. } => Some(result.clone()),
            _ => None,
        })
        .unwrap();
    assert!(r.retyped.is_some(), "{r:?}");
    assert_eq!(r.key, key("tool", AppType::Installer));
    assert!(
        !e.seen
            .iter()
            .any(|ev| matches!(ev, Event::AppRekeyed { .. }))
    );
    assert_eq!(std::fs::read(&env.paths.config_file).unwrap(), before);
    e.stop().await;
}

/// An installer Molt can't identify opens in its own window; the watcher polls only that
/// app's inventory entry and checks the app when its version changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_watcher_checks_the_app_once_its_installer_finishes() {
    let env = Env::new(windows());
    env.write_config(vec![installer("tool")]);
    env.platform.set_inventory(vec![record("tool", "1.0.0")]);
    env.releases
        .set("tool", release("v2.0.0", &["tool-2.0.0-setup.exe"]));
    // Not a recognisable installer: no silent switches are guessed.
    env.releases.file(
        "tool-2.0.0-setup.exe",
        b"MZ not an installer we know".to_vec(),
    );
    let mut e = env.start();
    e.ready().await;
    let k = key("tool", AppType::Installer);
    e.send(Command::Update {
        apps: Selection::Apps(vec![k.clone()]),
        scope: UpdateScope::UpdatesAndInstalls,
        include_held: false,
        dry_run: false,
    })
    .await
    .unwrap();
    e.until("WaitingInstaller", |ev| {
        matches!(ev, Event::AppState { app } if matches!(app.state, RowState::WaitingInstaller { .. }))
    })
    .await;
    e.batch_done().await;
    let r = e
        .seen
        .iter()
        .find_map(|ev| match ev {
            Event::JobFinished { result, .. } => Some(result.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(r.outcome, Outcome::WaitingForInstaller);
    let opened = env.platform.0.installers_opened.lock().unwrap().clone();
    assert_eq!(opened.len(), 1);
    assert!(
        opened[0].starts_with(env.paths.staging_dir()),
        "kept under Molt's data folder"
    );
    assert!(env.platform.0.ran.lock().unwrap().is_empty());
    let scans = env.platform.scans();

    // The user finishes the installer.
    env.platform.set_inventory(vec![record("tool", "2.0.0")]);
    e.until("a check after the installer", |ev| {
        matches!(ev, Event::AppState { app } if app.key == k && app.state == RowState::Current)
    })
    .await;
    assert!(
        env.platform
            .0
            .probes
            .load(std::sync::atomic::Ordering::SeqCst)
            >= 1
    );
    assert_eq!(
        env.platform.scans(),
        scans,
        "the watcher never rescans everything"
    );
    assert_transitions(&e.states_of(&k));
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stop_waiting_ends_the_watch() {
    let env = Env::new(windows());
    env.write_config(vec![installer("tool")]);
    env.releases
        .set("tool", release("v2.0.0", &["tool-2.0.0-setup.exe"]));
    env.releases
        .file("tool-2.0.0-setup.exe", b"MZ unknown".to_vec());
    let mut e = env.start();
    e.ready().await;
    let k = key("tool", AppType::Installer);
    e.send(Command::Update {
        apps: Selection::Apps(vec![k.clone()]),
        scope: UpdateScope::UpdatesAndInstalls,
        include_held: false,
        dry_run: false,
    })
    .await
    .unwrap();
    e.batch_done().await;
    assert_eq!(
        match e
            .handle
            .query(molt_engine::Query::QuitImpact)
            .await
            .unwrap()
        {
            molt_engine::Reply::QuitImpact(q) => q.watching,
            _ => unreachable!(),
        },
        vec![k.clone()]
    );
    e.send(Command::StopWaiting { key: k.clone() })
        .await
        .unwrap();
    let row = e.row(&k).await;
    assert!(
        !matches!(row.state, RowState::WaitingInstaller { .. }),
        "{row:?}"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_transitions(&e.states_of(&k));
    e.stop().await;
}
