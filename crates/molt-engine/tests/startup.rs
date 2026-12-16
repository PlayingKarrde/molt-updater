//! Startup recovery under the update lock, newer journals, temp-file cleanup, and the
//! config rules (validate, never save over an unreadable config, saves locked between
//! processes).

mod common;

use std::path::Path;
use std::time::{Duration, SystemTime};

use common::*;
use molt_core::outcome::Outcome;
use molt_core::status::RowState;
use molt_core::{AppType, MoltError};
use molt_engine::Command;
use molt_engine::command::{Selection, UpdateScope};
use molt_engine::event::Event;
use molt_install::RetryPolicy;
use molt_install::fs::StdFs;
use molt_install::swap::{self, SwapOptions};

/// Swap `new` into `target` and stop before the commit, as a process would mid-swap.
fn swap_in_flight(journal: &Path, target: &Path, new: &str) -> swap::Swapped {
    let staged = swap::begin(&StdFs, journal, target).unwrap();
    std::fs::write(staged.stage().join("tool"), new).unwrap();
    let stage = staged.stage().to_path_buf();
    staged
        .swap_in(
            &StdFs,
            &stage,
            &["tool".to_owned()],
            &SwapOptions {
                prev_manifest: &[],
                carry_over: true,
                retry: &RetryPolicy::default(),
            },
        )
        .unwrap()
}

fn tool_dir(env: &Env) -> std::path::PathBuf {
    let dir = env.apps_dir().join("tool");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tool"), "old").unwrap();
    dir
}

fn entries(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn startup_rolls_back_a_crashed_swap_when_the_lock_is_free() {
    let env = Env::new(linux());
    let dir = tool_dir(&env);
    env.write_config(vec![portable("tool", &dir)]);
    let journal = env.paths.journal_dir();
    drop(swap_in_flight(&journal, &dir, "half-done"));
    assert_eq!(
        std::fs::read_to_string(dir.join("tool")).unwrap(),
        "half-done"
    );

    let mut e = env.start();
    e.ready().await;
    assert_eq!(std::fs::read_to_string(dir.join("tool")).unwrap(), "old");
    assert!(entries(&journal).is_empty(), "{:?}", entries(&journal));
    assert_eq!(entries(&env.apps_dir()), vec!["tool"]);
    e.stop().await;
}

/// R2 carry-forward (HIGH): recovery runs under the update lock, so an engine starting
/// while another process swaps never rolls that swap back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_engine_does_not_roll_back_a_swap_in_flight() {
    let env = Env::new(linux());
    let dir = tool_dir(&env);
    env.write_config(vec![portable("tool", &dir)]);
    let journal = env.paths.journal_dir();

    // "The CLI": holds the update lock and is mid-swap.
    let cli = env.store();
    let lock = cli.acquire_update_lock().unwrap();
    let swapped = swap_in_flight(&journal, &dir, "new");

    let mut e = env.start();
    e.ready().await;
    // Give any (wrong) background recovery a moment.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(std::fs::read_to_string(dir.join("tool")).unwrap(), "new");
    assert_eq!(entries(&journal).len(), 1, "the CLI's journal is untouched");

    // The CLI finishes and lets go; nothing was lost.
    swapped.commit(&StdFs).unwrap();
    drop(lock);
    assert_eq!(std::fs::read_to_string(dir.join("tool")).unwrap(), "new");
    assert_eq!(entries(&env.apps_dir()), vec!["tool"]);
    e.stop().await;
}

/// The other half: recovery that had to wait runs the first time the engine takes the
/// lock, before its own swap.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deferred_recovery_runs_when_the_engine_first_takes_the_lock() {
    let env = Env::new(linux());
    let dir = tool_dir(&env);
    // Another app's swap crashed: only startup recovery (not the next swap of `tool`)
    // puts it back.
    let other = env.apps_dir().join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("tool"), "old").unwrap();
    env.write_config(vec![portable("tool", &dir), portable("other", &other)]);
    let journal = env.paths.journal_dir();
    let lock = env.store().acquire_update_lock().unwrap();
    // A process that crashed mid-swap, and another that holds the lock now.
    drop(swap_in_flight(&journal, &other, "half-done"));

    let mut e = env.start();
    e.ready().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        std::fs::read_to_string(other.join("tool")).unwrap(),
        "half-done"
    );
    drop(lock);

    env.releases
        .set("tool", release("v2.0.0", &["tool-2.0.0-linux-x64.zip"]));
    env.releases
        .file("tool-2.0.0-linux-x64.zip", zip_bytes(&[("tool", "v2")]));
    let k = key("tool", AppType::Portable);
    e.send(Command::Update {
        apps: Selection::Apps(vec![k]),
        scope: UpdateScope::UpdatesAndInstalls,
        include_held: false,
        dry_run: false,
    })
    .await
    .unwrap();
    let s = e.batch_done().await;
    assert_eq!(s.counts.failed, 0, "{s:?}");
    assert_eq!(std::fs::read_to_string(dir.join("tool")).unwrap(), "v2");
    assert_eq!(std::fs::read_to_string(other.join("tool")).unwrap(), "old");
    assert!(entries(&journal).is_empty(), "{:?}", entries(&journal));
    assert_eq!(entries(&env.apps_dir()), vec!["other", "tool"]);
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_update_waits_for_another_process_holding_the_lock() {
    let env = Env::new(linux());
    let dir = env.apps_dir().join("tool");
    env.write_config(vec![portable("tool", &dir)]);
    env.releases
        .set("tool", release("v2.0.0", &["tool-2.0.0-linux-x64.zip"]));
    env.releases
        .file("tool-2.0.0-linux-x64.zip", zip_bytes(&[("tool", "v2")]));
    let mut e = env.start();
    e.ready().await;
    let lock = env.store().acquire_update_lock().unwrap();
    let k = key("tool", AppType::Portable);
    e.send(Command::Update {
        apps: Selection::Apps(vec![k.clone()]),
        scope: UpdateScope::UpdatesAndInstalls,
        include_held: false,
        dry_run: false,
    })
    .await
    .unwrap();
    e.until("queued for the update lock", |ev| {
        matches!(ev, Event::AppState { app } if matches!(app.state, RowState::Queued { reason: molt_core::status::QueueReason::UpdateLock, .. }))
    })
    .await;
    assert!(
        !dir.exists(),
        "nothing installed while the CLI holds the lock"
    );
    drop(lock);
    let s = e.batch_done().await;
    assert_eq!(s.counts.installed, 1, "{s:?}");
    assert!(e.seen.iter().any(|ev| matches!(
        ev,
        Event::BannerCleared {
            kind: molt_engine::event::BannerKind::UpdateLocked
        }
    )));
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_newer_journal_blocks_its_app_and_is_never_cleared() {
    let env = Env::new(linux());
    let dir = tool_dir(&env);
    env.write_config(vec![portable("tool", &dir)]);
    let journal = env.paths.journal_dir();
    std::fs::create_dir_all(&journal).unwrap();
    let jp = swap::journal::swap_journal_path(&journal, &dir);
    std::fs::write(&jp, r#"{"version": 99, "phase": "future"}"#).unwrap();
    env.releases
        .set("tool", release("v2.0.0", &["tool-2.0.0-linux-x64.zip"]));
    env.releases
        .file("tool-2.0.0-linux-x64.zip", zip_bytes(&[("tool", "v2")]));

    let mut e = env.start();
    e.ready().await;
    let k = key("tool", AppType::Portable);
    let row = e.row(&k).await;
    assert!(matches!(row.state, RowState::Failed { .. }), "{row:?}");
    e.send(Command::Update {
        apps: Selection::Apps(vec![k.clone()]),
        scope: UpdateScope::UpdatesAndInstalls,
        include_held: true,
        dry_run: false,
    })
    .await
    .unwrap();
    e.batch_done().await;
    let r = e
        .seen
        .iter()
        .find_map(|ev| match ev {
            Event::JobFinished { result, .. } => Some(result.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        matches!(
            r.outcome,
            Outcome::Failed {
                error: MoltError::Io { .. }
            }
        ),
        "{r:?}"
    );
    assert!(jp.exists(), "a newer Molt's journal is never cleared");
    assert_eq!(std::fs::read_to_string(dir.join("tool")).unwrap(), "old");
    assert_eq!(
        env.releases
            .0
            .downloads
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn startup_removes_old_tmp_files_and_staging_leftovers() {
    let env = Env::new(linux());
    env.write_config(vec![]);
    let old = SystemTime::now() - Duration::from_secs(2 * 60 * 60);
    let ancient = SystemTime::now() - Duration::from_secs(2 * 24 * 60 * 60);
    let stale_cfg = env.paths.config_dir.join("config.json.tmp-4242-1");
    let stale_state = env.paths.data_dir.join("state.json.tmp-4242-2");
    let fresh = env.paths.config_dir.join("config.json.tmp-4243-1");
    for p in [&stale_cfg, &stale_state, &fresh] {
        std::fs::write(p, "partial").unwrap();
    }
    for p in [&stale_cfg, &stale_state] {
        std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    let staging = env.paths.staging_dir();
    let leftover = staging.join("dl-old");
    std::fs::create_dir_all(&leftover).unwrap();
    let mut open = std::fs::File::options();
    #[cfg(windows)]
    {
        // A directory handle on Windows needs backup semantics, and the time change needs
        // write access (FILE_FLAG_BACKUP_SEMANTICS).
        use std::os::windows::fs::OpenOptionsExt;
        open.write(true).custom_flags(0x0200_0000);
    }
    #[cfg(not(windows))]
    open.read(true);
    open.open(&leftover)
        .and_then(|f| f.set_modified(ancient))
        .unwrap();
    let recent = staging.join("dl-recent");
    std::fs::create_dir_all(&recent).unwrap();

    let mut e = env.start();
    e.ready().await;
    assert!(!stale_cfg.exists());
    assert!(!stale_state.exists());
    assert!(
        fresh.exists(),
        "a write in progress elsewhere is left alone"
    );
    assert!(!leftover.exists());
    assert!(recent.exists());
    assert!(env.paths.config_file.exists(), "Molt's own files stay");
    e.stop().await;
}

// ---- config ----------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unreadable_config_is_reported_and_never_saved_over() {
    let env = Env::new(linux());
    std::fs::write(&env.paths.config_file, "{ not json").unwrap();
    let mut e = env.start();
    let ev = e
        .until("ConfigUnreadable", |ev| {
            matches!(ev, Event::ConfigUnreadable { .. })
        })
        .await;
    assert!(matches!(
        ev,
        Event::ConfigUnreadable {
            at_launch: true,
            ..
        }
    ));
    e.ready().await;
    let err = e
        .send(Command::AddApp {
            def: Box::new(installer("x")),
            install: false,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, MoltError::Config(_)), "{err:?}");
    assert_eq!(
        std::fs::read_to_string(&env.paths.config_file).unwrap(),
        "{ not json"
    );
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_edit_that_breaks_the_config_is_refused_before_saving() {
    let env = Env::new(linux());
    env.write_config(vec![installer("a")]);
    let before = std::fs::read(&env.paths.config_file).unwrap();
    let mut e = env.start();
    e.ready().await;
    let mut bad = installer("b");
    bad.category = Some("Nowhere".into());
    let err = e
        .send(Command::AddApp {
            def: Box::new(bad),
            install: false,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, MoltError::Config(_)), "{err:?}");
    assert_eq!(std::fs::read(&env.paths.config_file).unwrap(), before);
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_portable_app_without_a_folder_is_reported_per_app() {
    let env = Env::new(linux());
    let homeless = molt_core::config::AppDef::new(repo("homeless"), AppType::Portable);
    env.write_config(vec![homeless, installer("fine")]);
    let mut e = env.start();
    e.ready().await;
    assert!(e.seen.iter().any(|ev| matches!(
        ev,
        Event::Banner {
            banner: molt_engine::event::Banner::PortableFolderUnset { apps: 1 }
        }
    )));
    // The rest of the config still works: other edits save.
    e.send(Command::SetPaused {
        key: key("fine", AppType::Installer),
        paused: true,
    })
    .await
    .unwrap();
    assert!(
        env.config()
            .apps
            .iter()
            .any(|a| a.repo == "fine" && a.paused)
    );
    e.stop().await;
}

/// Two engines (GUI and CLI) adding apps at once: every save reads the file afresh under
/// the config lock, so none is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn saves_from_two_processes_never_lose_each_others_changes() {
    let env = Env::new(linux());
    env.write_config(vec![]);
    let mut one = env.start();
    let mut two = env.start();
    one.ready().await;
    two.ready().await;
    let add = |e: &molt_engine::EngineHandle, name: String| {
        e.submit(Command::AddApp {
            def: Box::new(installer(&name)),
            install: false,
        })
    };
    let mut pending = Vec::new();
    for i in 0..10 {
        pending.push(add(&one.handle, format!("gui{i}")));
        pending.push(add(&two.handle, format!("cli{i}")));
    }
    for p in pending {
        p.wait().await.unwrap();
    }
    let names: std::collections::BTreeSet<String> =
        env.config().apps.into_iter().map(|a| a.repo).collect();
    assert_eq!(names.len(), 20, "{names:?}");
    one.stop().await;
    two.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn install_fields_are_locked_only_for_the_app_that_is_updating() {
    let env = Env::new(linux());
    let dir = env.apps_dir().join("busy");
    let other = env.apps_dir().join("idle");
    env.write_config(vec![portable("busy", &dir), portable("idle", &other)]);
    env.releases
        .set("busy", release("v2.0.0", &["busy-2.0.0-linux-x64.zip"]));
    env.releases
        .file("busy-2.0.0-linux-x64.zip", zip_bytes(&[("busy", "v2")]));
    *env.releases.0.chunk_delay.lock().unwrap() = Duration::from_millis(250);
    let mut e = env.start();
    e.ready().await;
    let busy = key("busy", AppType::Portable);
    let idle = key("idle", AppType::Portable);
    e.send(Command::Update {
        apps: Selection::Apps(vec![busy.clone()]),
        scope: UpdateScope::UpdatesAndInstalls,
        include_held: false,
        dry_run: false,
    })
    .await
    .unwrap();
    e.until(
        "Downloading",
        |ev| matches!(ev, Event::AppState { app } if app.state == RowState::Downloading),
    )
    .await;
    let patch = |asset: &str| molt_core::config::AppPatch {
        asset: Some(Some(molt_core::config::AssetPattern(asset.into()))),
        ..Default::default()
    };
    let err = e
        .send(Command::EditApp {
            key: busy.clone(),
            patch: patch("*.zip"),
        })
        .await
        .unwrap_err();
    assert_eq!(err, MoltError::AppBusy { app: busy.clone() });
    // Another app's edit goes through, and so does a preference on the busy one.
    e.send(Command::EditApp {
        key: idle.clone(),
        patch: patch("*.zip"),
    })
    .await
    .unwrap();
    e.send(Command::SetPaused {
        key: busy.clone(),
        paused: true,
    })
    .await
    .unwrap();
    // The edit of `idle` starts a check of it (its own batch); wait for the install's.
    e.until(
        "the install's batch",
        |ev| matches!(ev, Event::BatchFinished { summary, .. } if summary.counts.installed == 1),
    )
    .await;
    let cfg = env.config();
    let b = cfg.apps.iter().find(|a| a.repo == "busy").unwrap();
    assert!(b.asset.is_none() && b.paused);
    e.stop().await;
}

/// The config's "check on open" runs at startup only where the settings honour it (the
/// window does; the CLI doesn't, or `molt update` would find its apps busy checking).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn check_on_open_follows_the_engine_settings() {
    for honoured in [true, false] {
        let mut env = Env::new(linux());
        env.check_on_open = honoured;
        let dir = env.apps_dir().join("tool");
        let config = molt_core::config::Config {
            apps: vec![portable("tool", &dir)],
            check_on_open: true,
            ..Default::default()
        };
        env.store().save_config(&config).unwrap();
        env.releases
            .set("tool", release("v1.0.0", &["tool-1.0.0-linux-x64.zip"]));

        let mut e = env.start();
        e.ready().await;
        if honoured {
            let summary = e.batch_done().await;
            assert_eq!(summary.counts.available, 1, "{summary:?}");
        } else {
            // Nothing starts by itself: give a launch batch time to show up, then ask for
            // a check by hand to show the engine is alive and the release is findable.
            let quiet = tokio::time::timeout(Duration::from_millis(700), async {
                while let Some(ev) = e.events.recv().await {
                    e.seen.push(ev);
                }
            })
            .await;
            assert!(quiet.is_err(), "the engine stopped");
            assert!(
                !e.seen
                    .iter()
                    .any(|ev| matches!(ev, Event::BatchStarted { .. } | Event::JobStarted { .. })),
                "a batch started by itself: {:?}",
                e.seen
            );
            let summary = e.check(Selection::All).await;
            assert_eq!(summary.counts.available, 1, "{summary:?}");
        }
        e.stop().await;
    }
}

/// With no saved token, `GITHUB_TOKEN` is the token in use, and the engine says so
/// (git-updater's CLI falls back to the variable too). Clearing a saved token falls back
/// to it again.
#[tokio::test]
async fn the_token_status_names_github_token_when_no_token_is_saved() {
    for set in [true, false] {
        let mut env = Env::new(linux());
        env.env_token = set;
        env.write_config(vec![]);
        let want = if set {
            molt_engine::event::TokenStatus::Env
        } else {
            molt_engine::event::TokenStatus::None
        };

        let mut e = env.start();
        let ev = e
            .until("tokenChanged at launch", |ev| {
                matches!(ev, Event::TokenChanged { .. })
            })
            .await;
        assert!(
            matches!(ev, Event::TokenChanged { status } if status == want),
            "env set: {set}: {ev:?}"
        );
        e.ready().await;

        e.send(Command::SetToken { token: None }).await.unwrap();
        let ev = e
            .until("tokenChanged after clearing", |ev| {
                matches!(ev, Event::TokenChanged { .. })
            })
            .await;
        assert!(
            matches!(ev, Event::TokenChanged { status } if status == want),
            "env set: {set}, after clearing: {ev:?}"
        );
        e.stop().await;
    }
}
