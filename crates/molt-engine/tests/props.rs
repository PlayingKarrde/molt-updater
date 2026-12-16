//! Property tests: install lanes never admit two installs at once, and a cancel at any
//! point leaves config, state, journal and disk consistent.

mod common;

use std::time::Duration;

use common::*;
use molt_core::AppType;
use molt_core::config::InstallerKind;
use molt_core::outcome::Outcome;
use molt_engine::Command;
use molt_engine::command::{CancelTarget, Selection, UpdateScope};
use molt_engine::event::Event;
use proptest::prelude::*;

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap()
}

fn update_all() -> Command {
    Command::Update {
        apps: Selection::All,
        scope: UpdateScope::UpdatesAndInstalls,
        include_held: false,
        dry_run: false,
    }
}

fn kind_strategy() -> impl Strategy<Value = InstallerKind> {
    prop_oneof![
        Just(InstallerKind::Msi),
        Just(InstallerKind::Nsis),
        Just(InstallerKind::Inno),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 12, ..ProptestConfig::default() })]

    /// Windows: one msiexec at a time, one other installer at a time, whatever the mix
    /// and the download timing.
    #[test]
    fn no_two_installs_ever_share_a_lane(
        kinds in prop::collection::vec(kind_strategy(), 2..7),
        chunk_ms in 0u64..4,
        run_ms in 5u64..25,
    ) {
        runtime().block_on(async {
            let env = Env::new(windows());
            let mut apps = Vec::new();
            for (i, kind) in kinds.iter().enumerate() {
                let name = format!("app{i}");
                let file = match kind {
                    InstallerKind::Msi => format!("{name}-2.0.0-x64.msi"),
                    _ => format!("{name}-2.0.0-setup.exe"),
                };
                let mut def = installer(&name);
                def.installer_kind = Some(*kind);
                apps.push(def);
                env.releases.set(&name, release("v2.0.0", &[&file]));
                env.releases.file(&file, vec![0u8; 64]);
                env.platform
                    .0
                    .installs
                    .lock()
                    .unwrap()
                    .insert(file.clone(), record(&name, "2.0.0"));
            }
            *env.releases.0.chunk_delay.lock().unwrap() = Duration::from_millis(chunk_ms);
            *env.platform.0.run_delay.lock().unwrap() = Duration::from_millis(run_ms);
            env.write_config(apps);
            let mut e = env.start();
            e.ready().await;
            e.send(update_all()).await.unwrap();
            let s = e.batch_done().await;
            assert_eq!(s.counts.installed as usize, kinds.len(), "{s:?}");
            let max = env.platform.0.max_active.lock().unwrap().clone();
            for (lane, n) in &max {
                assert!(*n <= 1, "lane {lane} ran {n} installs at once");
            }
            assert_eq!(env.platform.0.ran.lock().unwrap().len(), kinds.len());
            for k in kinds.iter().enumerate().map(|(i, _)| key(&format!("app{i}"), AppType::Installer)) {
                assert_transitions(&e.states_of(&k));
            }
            e.stop().await;
        });
    }

    /// Cancel after the k-th event of an update: the job either finished (new version,
    /// new record) or left everything as it was (old version, old record). Never a
    /// journal, a staging file, a swap leftover, or a changed config.
    #[test]
    fn cancelling_at_any_point_leaves_a_consistent_state(k in 0usize..30, chunk_ms in 1u64..6) {
        runtime().block_on(async {
            let env = Env::new(linux());
            let dir = env.apps_dir().join("tool");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("tool"), "old").unwrap();
            env.write_config(vec![portable("tool", &dir)]);
            let tk = key("tool", AppType::Portable);
            let mut state = molt_core::state::StateFile::default();
            state.apps.insert(tk.clone(), molt_core::state::InstalledRecord {
                tag: "v1.0.0".into(),
                version: "1.0.0".into(),
                asset_name: None,
                installed_at: None,
                files: vec!["tool".into()],
                extra: Default::default(),
            });
            env.store().save_state(&state).unwrap();
            env.releases.set("tool", release("v2.0.0", &["tool-2.0.0-linux-x64.zip"]));
            env.releases.file("tool-2.0.0-linux-x64.zip", zip_bytes(&[("tool", "new")]));
            env.releases.0.chunks.store(8, std::sync::atomic::Ordering::SeqCst);
            *env.releases.0.chunk_delay.lock().unwrap() = Duration::from_millis(chunk_ms);
            let config_before = std::fs::read(&env.paths.config_file).unwrap();

            let mut e = env.start();
            e.ready().await;
            let start = e.seen.len();
            e.send(Command::Update {
                apps: Selection::Apps(vec![tk.clone()]),
                scope: UpdateScope::UpdatesAndInstalls,
                include_held: false,
                dry_run: false,
            })
            .await
            .unwrap();
            let mut finished = false;
            while e.seen.len() - start < k && !finished {
                let ev = e.until("an event", |_| true).await;
                finished = matches!(ev, Event::BatchFinished { .. });
            }
            e.send(Command::Cancel { target: CancelTarget::App(tk.clone()) }).await.unwrap();
            if !finished {
                e.batch_done().await;
            }
            let result = e
                .seen
                .iter()
                .find_map(|ev| match ev {
                    Event::JobFinished { result, .. } => Some(result.clone()),
                    _ => None,
                })
                .unwrap();
            let on_disk = std::fs::read_to_string(dir.join("tool")).unwrap();
            let record = env.store().load_state().unwrap().apps[&tk].tag.clone();
            match result.outcome {
                Outcome::Cancelled => {
                    assert_eq!(on_disk, "old");
                    assert_eq!(record, "v1.0.0");
                }
                Outcome::Updated => {
                    assert_eq!(on_disk, "new");
                    assert_eq!(record, "v2.0.0");
                }
                other => panic!("unexpected outcome {other:?}"),
            }
            assert_eq!(std::fs::read(&env.paths.config_file).unwrap(), config_before);
            let empty = |p: std::path::PathBuf| {
                !p.exists() || std::fs::read_dir(&p).unwrap().next().is_none()
            };
            assert!(empty(env.paths.journal_dir()), "journal left behind");
            assert!(empty(env.paths.staging_dir()), "staging left behind");
            let siblings: Vec<_> = std::fs::read_dir(env.apps_dir()).unwrap().collect();
            assert_eq!(siblings.len(), 1, "swap leftovers beside the app");
            assert_transitions(&e.states_of(&tk));
            e.stop().await;
        });
    }
}
