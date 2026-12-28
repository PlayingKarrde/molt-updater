//! Checks and updates end to end on fakes: the mocked release goes through the real
//! verification and the real swap into a temp dir.

mod common;

use std::time::Duration;

use common::*;
use molt_core::outcome::{Outcome, SkipReason};
use molt_core::status::RowState;
use molt_core::{AppType, MoltError};
use molt_engine::command::{CancelTarget, Selection, UpdateScope};
use molt_engine::event::{Event, ToastKind, ToastLevel};
use molt_engine::{Command, JobId};

fn update(apps: Selection) -> Command {
    Command::Update {
        apps,
        scope: UpdateScope::UpdatesAndInstalls,
        include_held: false,
        dry_run: false,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn check_then_update_a_portable_app_through_the_real_swap() {
    let env = Env::new(linux());
    let dir = env.apps_dir().join("tool");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tool"), "old").unwrap();
    std::fs::write(dir.join("settings.ini"), "mine").unwrap();
    env.write_config(vec![portable("tool", &dir)]);
    // Installed 1.0.0 by Molt before.
    let mut state = molt_core::state::StateFile::default();
    let k = key("tool", AppType::Portable);
    state.apps.insert(
        k.clone(),
        molt_core::state::InstalledRecord {
            tag: "v1.0.0".into(),
            version: "1.0.0".into(),
            asset_name: None,
            installed_at: None,
            files: vec!["tool".into()],
            extra: Default::default(),
        },
    );
    env.store().save_state(&state).unwrap();
    env.releases
        .set("tool", release("v1.2.0", &["tool-1.2.0-linux-x64.zip"]));
    env.releases.file(
        "tool-1.2.0-linux-x64.zip",
        zip_bytes(&[("tool-1.2.0/tool", "new"), ("tool-1.2.0/README", "r")]),
    );

    let mut e = env.start();
    e.ready().await;
    let summary = e.check(Selection::All).await;
    assert_eq!(summary.counts.available, 1, "{summary:?}");
    let row = e.row(&k).await;
    assert!(matches!(row.state, RowState::UpdateAvailable), "{row:?}");
    assert_eq!(row.asset.as_deref(), Some("tool-1.2.0-linux-x64.zip"));

    e.send(update(Selection::Apps(vec![k.clone()])))
        .await
        .unwrap();
    let finished = e
        .until("JobFinished", |ev| matches!(ev, Event::JobFinished { .. }))
        .await;
    let Event::JobFinished { result, .. } = finished else {
        unreachable!()
    };
    assert_eq!(result.outcome, Outcome::Updated, "{result:?}");
    assert_eq!(result.from.as_deref(), Some("1.0.0"));
    assert_eq!(result.to.as_deref(), Some("1.2.0"));
    e.batch_done().await;

    // On disk: the new version, the user's file carried over, no swap leftovers.
    assert_eq!(std::fs::read_to_string(dir.join("tool")).unwrap(), "new");
    assert_eq!(
        std::fs::read_to_string(dir.join("settings.ini")).unwrap(),
        "mine"
    );
    let siblings: Vec<String> = std::fs::read_dir(env.apps_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(siblings, vec!["tool".to_owned()]);
    let journal = env.paths.journal_dir();
    assert!(
        !journal.exists() || std::fs::read_dir(&journal).unwrap().next().is_none(),
        "journal left behind"
    );
    let staging = env.paths.staging_dir();
    assert!(!staging.exists() || std::fs::read_dir(&staging).unwrap().next().is_none());
    // The record was saved after the swap.
    let saved = env.store().load_state().unwrap();
    let rec = &saved.apps[&k];
    assert_eq!(rec.tag, "v1.2.0");
    assert_eq!(rec.asset_name.as_deref(), Some("tool-1.2.0-linux-x64.zip"));
    assert!(rec.files.contains(&"tool".to_owned()), "{:?}", rec.files);
    // The row says Updated, and the download wasn't verified (no digest): a notice says so.
    let row = e.row(&k).await;
    assert_eq!(row.state, RowState::Updated);
    assert_eq!(row.notice, Some(molt_core::status::Notice::Unverified));
    assert_eq!(
        row.installed.and_then(|i| i.version).as_deref(),
        Some("1.2.0")
    );
    assert_transitions(&e.states_of(&k));
    // Progress reached the end.
    assert!(e.seen.iter().any(|ev| matches!(
        ev,
        Event::Progress { bytes, total: Some(t), .. } if bytes == t
    )));
    e.stop().await;

    // The check cache survives a restart: the row comes back from it, marked stale.
    let mut again = env.start();
    again.ready().await;
    let row = again.row(&k).await;
    assert!(row.flags.stale, "{row:?}");
    assert_eq!(row.state, RowState::Current, "Updated persists as Current");
    again.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fifty_apps_check_with_exactly_one_inventory_scan() {
    let env = Env::new(windows());
    let mut apps = Vec::new();
    let mut inventory = Vec::new();
    for i in 0..50 {
        let name = format!("app{i}");
        apps.push(installer(&name));
        env.releases.set(
            &name,
            release("v2.0.0", &[&format!("{name}-2.0.0-setup.exe")]),
        );
        inventory.push(record(&name, "1.0.0"));
    }
    env.platform.set_inventory(inventory);
    // A slow scan, so every job is waiting on it at once.
    *env.platform.0.scan_delay.lock().unwrap() = Duration::from_millis(200);
    env.write_config(apps);
    let mut e = env.start();
    e.ready().await;
    // Let the launch scan finish first.
    let launch_scan = tokio::time::Instant::now();
    while env.platform.scans() == 0 && launch_scan.elapsed() < WAIT {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    let before = env.platform.scans();
    assert_eq!(before, 1, "one scan at launch");

    let summary = e.check(Selection::All).await;
    assert_eq!(summary.counts.available, 50, "{summary:?}");
    assert_eq!(
        env.platform.scans() - before,
        1,
        "one scan for the whole batch"
    );
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rate_limit_pauses_every_job_and_resumes() {
    let env = Env::new(windows());
    env.write_config(vec![installer("a"), installer("b")]);
    for n in ["a", "b"] {
        env.releases
            .set(n, release("v2.0.0", &[&format!("{n}-setup.exe")]));
    }
    // The first request (whichever app's) is refused.
    env.releases
        .0
        .next_errors
        .lock()
        .unwrap()
        .push_back(MoltError::RateLimited {
            limit: molt_core::error::RateLimitKind::Primary {
                reset: Some(molt_core::Timestamp(NOW + 300)),
            },
            authenticated: false,
        });
    // One request at a time: b waits for a's slot, and by then a has been refused.
    let mut env = env;
    env.limits.net = 1;
    let mut e = env.start();
    e.ready().await;
    let a = key("a", AppType::Installer);
    let b = key("b", AppType::Installer);
    // By name: Check all would also look for Molt's own update.
    let summary = e.check(Selection::Apps(vec![a.clone(), b.clone()])).await;
    assert_eq!(summary.counts.available, 2, "{summary:?}");
    assert!(
        e.seen
            .iter()
            .any(|ev| matches!(ev, Event::RateLimitPaused { .. }))
    );
    assert!(
        e.seen
            .iter()
            .any(|ev| matches!(ev, Event::RateLimitResumed))
    );
    for k in [&a, &b] {
        let states = e.states_of(k);
        assert!(
            states
                .iter()
                .any(|s| matches!(s, RowState::WaitingGithub { .. })),
            "{k}: {states:?}"
        );
        assert_transitions(&states);
    }
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_bad_token_stops_the_rest_of_the_batch() {
    let mut env = Env::new(windows());
    // No app waits for a slot behind another, so `a` is always the first to answer.
    env.limits.net = 1000;
    // Enough apps that `a` fails while the batch is still being set up.
    let rest: Vec<String> = (0..200).map(|i| format!("app-{i}")).collect();
    let mut apps = vec![installer("a")];
    apps.extend(rest.iter().map(|n| installer(n)));
    env.write_config(apps);
    env.releases.fail(
        "a",
        MoltError::BadToken {
            token: molt_core::error::TokenSource::Saved,
        },
    );
    for n in &rest {
        env.releases
            .set(n, release("v2.0.0", &[&format!("{n}-setup.exe")]));
        env.releases.delay(n, Duration::from_secs(5));
    }
    let mut e = env.start();
    e.ready().await;
    let summary = e.check(Selection::All).await;
    assert!(summary.stopped_by.is_some(), "{summary:?}");
    let results: Vec<_> = e
        .seen
        .iter()
        .filter_map(|ev| match ev {
            Event::JobFinished { result, .. } => Some(result.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 1 + rest.len());
    for r in &results {
        if r.key.repo.repo == "a" {
            assert!(matches!(
                r.outcome,
                Outcome::Failed {
                    error: MoltError::BadToken { .. }
                }
            ));
        } else {
            assert_eq!(
                r.outcome,
                Outcome::Skipped {
                    reason: SkipReason::RunStopped
                },
                "{r:?}"
            );
        }
    }
    assert!(e.seen.iter().any(|ev| matches!(
        ev,
        Event::Banner {
            banner: molt_engine::event::Banner::BadToken { .. }
        }
    )));
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn progress_is_coalesced_per_row() {
    let env = Env::new(linux());
    let dir = env.apps_dir().join("tool");
    env.write_config(vec![portable("tool", &dir)]);
    env.releases
        .set("tool", release("v1.0.0", &["tool-1.0.0-linux-x64.zip"]));
    env.releases.file(
        "tool-1.0.0-linux-x64.zip",
        zip_bytes(&[("tool", &"x".repeat(20_000))]),
    );
    env.releases
        .0
        .chunks
        .store(1000, std::sync::atomic::Ordering::SeqCst);
    let mut e = env.start();
    e.ready().await;
    let k = key("tool", AppType::Portable);
    e.send(update(Selection::Apps(vec![k.clone()])))
        .await
        .unwrap();
    let s = e.batch_done().await;
    assert_eq!(s.counts.installed, 1, "{s:?}");
    let progress: Vec<(u64, Option<u64>)> = e
        .seen
        .iter()
        .filter_map(|ev| match ev {
            Event::Progress { bytes, total, .. } => Some((*bytes, *total)),
            _ => None,
        })
        .collect();
    assert!(!progress.is_empty());
    // 1000 callbacks in well under a second: a handful of events, the last one complete.
    assert!(progress.len() < 20, "{} progress events", progress.len());
    let (bytes, total) = *progress.last().unwrap();
    assert_eq!(Some(bytes), total);
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_app_is_skipped_by_update_all_but_still_checked() {
    let env = Env::new(windows());
    let mut held = installer("held");
    held.paused = true;
    env.write_config(vec![held]);
    env.platform.set_inventory(vec![record("held", "1.0.0")]);
    env.releases
        .set("held", release("v2.0.0", &["held-2.0.0-setup.exe"]));
    let mut e = env.start();
    e.ready().await;
    let s = e.check(Selection::All).await;
    assert_eq!(s.counts.available, 1);
    e.send(update(Selection::All)).await.unwrap();
    e.batch_done().await;
    let last = e
        .seen
        .iter()
        .rev()
        .find_map(|ev| match ev {
            Event::JobFinished { result, .. } => Some(result.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        last.outcome,
        Outcome::Skipped {
            reason: SkipReason::Paused
        }
    );
    assert!(env.platform.0.ran.lock().unwrap().is_empty());
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dry_run_says_what_it_would_do_and_changes_nothing() {
    let env = Env::new(linux());
    let dir = env.apps_dir().join("tool");
    env.write_config(vec![portable("tool", &dir)]);
    env.releases
        .set("tool", release("v1.0.0", &["tool-1.0.0-linux-x64.zip"]));
    let mut e = env.start();
    e.ready().await;
    let k = key("tool", AppType::Portable);
    e.send(Command::Update {
        apps: Selection::All,
        scope: UpdateScope::UpdatesAndInstalls,
        include_held: false,
        dry_run: true,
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
    assert_eq!(
        r.outcome,
        Outcome::DryRun {
            plan: format!("extract tool-1.0.0-linux-x64.zip -> {}", dir.display()),
            install: true,
        }
    );
    assert!(!dir.exists());
    assert_eq!(
        env.releases
            .0
            .downloads
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    let row = e.row(&k).await;
    assert!(!matches!(
        row.state,
        RowState::Updated | RowState::Installed
    ));
    e.stop().await;
}

fn batch_toast_level(seen: &[Event]) -> ToastLevel {
    seen.iter()
        .find_map(|ev| match ev {
            Event::Toast { toast } if matches!(toast.kind, ToastKind::BatchFinished { .. }) => {
                Some(toast.level)
            }
            _ => None,
        })
        .expect("a batch-finished toast")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_batch_toast_is_a_success_only_when_nothing_failed() {
    for (error, want) in [
        (None, ToastLevel::Success),
        (Some(MoltError::RepoMissing), ToastLevel::Warning),
    ] {
        let env = Env::new(linux());
        let dir = env.apps_dir().join("tool");
        env.write_config(vec![portable("tool", &dir)]);
        env.releases
            .set("tool", release("v1.0.0", &["tool-1.0.0-linux-x64.zip"]));
        if let Some(error) = error {
            env.releases.fail("tool", error);
        }
        let mut e = env.start();
        e.ready().await;
        e.check(Selection::All).await;
        assert_eq!(batch_toast_level(&e.seen), want);
        e.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_a_download_leaves_nothing_behind() {
    let env = Env::new(linux());
    let dir = env.apps_dir().join("tool");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tool"), "old").unwrap();
    env.write_config(vec![portable("tool", &dir)]);
    env.releases
        .set("tool", release("v2.0.0", &["tool-2.0.0-linux-x64.zip"]));
    env.releases
        .file("tool-2.0.0-linux-x64.zip", zip_bytes(&[("tool", "new")]));
    *env.releases.0.chunk_delay.lock().unwrap() = Duration::from_millis(200);
    let mut e = env.start();
    e.ready().await;
    let k = key("tool", AppType::Portable);
    e.send(update(Selection::Apps(vec![k.clone()])))
        .await
        .unwrap();
    let started = e
        .until(
            "Downloading",
            |ev| matches!(ev, Event::AppState { app } if app.state == RowState::Downloading),
        )
        .await;
    drop(started);
    let job = e
        .seen
        .iter()
        .find_map(|ev| match ev {
            Event::JobStarted { job, .. } => Some(*job),
            _ => None,
        })
        .unwrap_or(JobId(0));
    e.send(Command::Cancel {
        target: CancelTarget::Job(job),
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
    assert_eq!(r.outcome, Outcome::Cancelled);
    assert_eq!(batch_toast_level(&e.seen), ToastLevel::Info);
    assert_eq!(std::fs::read_to_string(dir.join("tool")).unwrap(), "old");
    let staging = env.paths.staging_dir();
    assert!(!staging.exists() || std::fs::read_dir(&staging).unwrap().next().is_none());
    assert_transitions(&e.states_of(&k));
    e.stop().await;
}

/// The CLI's `update --updates-only` (and the GUI's "Update N") send their command right
/// after `Ready`, before the launch scan has said which apps are installed. The scope
/// must still pick the installed ones.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn updates_only_and_install_missing_wait_for_the_launch_scan() {
    for (scope, wanted) in [
        (UpdateScope::UpdatesOnly, "have"),
        (UpdateScope::InstallMissing, "lack"),
    ] {
        for explicit in [false, true] {
            let env = Env::new(linux());
            *env.platform.0.scan_delay.lock().unwrap() = Duration::from_millis(300);
            let have_dir = env.apps_dir().join("have");
            std::fs::create_dir_all(&have_dir).unwrap();
            std::fs::write(have_dir.join("have"), "old").unwrap();
            let lack_dir = env.apps_dir().join("lack");
            env.write_config(vec![
                portable("have", &have_dir),
                portable("lack", &lack_dir),
            ]);
            let mut state = molt_core::state::StateFile::default();
            state.apps.insert(
                key("have", AppType::Portable),
                molt_core::state::InstalledRecord {
                    tag: "v1.0.0".into(),
                    version: "1.0.0".into(),
                    asset_name: None,
                    installed_at: None,
                    files: vec!["have".into()],
                    extra: Default::default(),
                },
            );
            env.store().save_state(&state).unwrap();
            for name in ["have", "lack"] {
                env.releases.set(
                    name,
                    release("v2.0.0", &[&format!("{name}-2.0.0-linux-x64.zip")]),
                );
            }

            let mut e = env.start();
            e.ready().await;
            let apps = if explicit {
                Selection::Apps(vec![
                    key("have", AppType::Portable),
                    key("lack", AppType::Portable),
                ])
            } else {
                Selection::All
            };
            let ack = e
                .send(Command::Update {
                    apps,
                    scope,
                    include_held: false,
                    dry_run: true,
                })
                .await
                .unwrap();
            // One job, not none: a scope judged before the scan plans nothing.
            assert!(
                matches!(&ack, molt_engine::Ack::Started { jobs, .. } if jobs.len() == 1),
                "{scope:?} explicit={explicit}: {ack:?}"
            );
            let summary = e.batch_done().await;
            let planned: Vec<String> = e
                .seen
                .iter()
                .filter_map(|ev| match ev {
                    Event::JobFinished { result, .. } => Some(result.key.repo.repo.clone()),
                    _ => None,
                })
                .collect();
            assert_eq!(
                planned,
                vec![wanted.to_owned()],
                "{scope:?} explicit={explicit}: {summary:?}"
            );
            e.stop().await;
        }
    }
}
