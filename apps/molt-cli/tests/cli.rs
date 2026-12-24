//! The CLI end to end against a stand-in engine (`common`), in human and `--json` modes.
//!
//! The engine here is a script, not `molt_engine::spawn` (WP-O5): these tests pin what the
//! CLI sends, what it prints and the exit code, for every verb and flag.

mod common;

use common::*;
use molt_cli::exit::Exit;
use molt_core::config::AppDef;
use molt_core::error::{RateLimitKind, TokenSource};
use molt_core::outcome::{Outcome, SkipReason};
use molt_core::status::{Operation, RowState};
use molt_core::{AppType, MoltError, RepoRef};
use molt_engine::Ack;
use molt_engine::command::{
    AssetSummary, CancelTarget, Command, Query, Reply, Selection, TypeOffer, UpdateScope,
    ValidatePreview,
};
use molt_engine::event::{Banner, Event};
use molt_engine::job::{BatchId, JobId};

const APPS: &[&str] = &["a/one#portable", "b/two#installer", "c/three#portable"];

fn mixed_check() -> Vec<molt_core::outcome::AppResult> {
    vec![
        result(
            "a/one#portable",
            Outcome::Available,
            Some("1.0.0"),
            Some("1.1.0"),
        ),
        result("b/two#installer", Outcome::Current, None, Some("2.0.0")),
        result(
            "c/three#portable",
            Outcome::Failed {
                error: MoltError::RepoMissing,
            },
            None,
            None,
        ),
    ]
}

fn mixed_update() -> Vec<molt_core::outcome::AppResult> {
    vec![
        result(
            "a/one#portable",
            Outcome::Updated,
            Some("1.0.0"),
            Some("1.1.0"),
        ),
        result("b/two#installer", Outcome::Current, None, Some("2.0.0")),
        result(
            "c/three#portable",
            Outcome::Failed {
                error: MoltError::RepoMissing,
            },
            None,
            None,
        ),
    ]
}

fn only_apps(selection: &Selection) -> Vec<String> {
    match selection {
        Selection::Apps(keys) => keys.iter().map(ToString::to_string).collect(),
        Selection::All => panic!("expected explicit apps, got All"),
    }
}

// ---- check ----------------------------------------------------------------------------------

#[test]
fn check_prints_the_summary_and_exits_0_even_when_an_app_failed() {
    let ran = run_cli(
        &["check"],
        Script::new(APPS).finishing(Operation::Check, mixed_check()),
    );
    // watch.js printed `summary.text` and returned 0 for a check, failures or not.
    assert_eq!(ran.exit, Exit::Ok);
    assert_eq!(
        ran.stdout,
        "updated 0, current 1, failed 1, available 1\n\
         \x20 ✓ a/one  1.0.0 → 1.1.0\n\
         \x20 · b/two  2.0.0 (already current)\n\
         \x20 ✗ c/three  repository not found (deleted, renamed, or private)\n"
    );
    assert_eq!(ran.stderr, "");
    let commands = ran.commands();
    assert!(matches!(
        commands[0],
        Command::Check {
            apps: Selection::All
        }
    ));
    assert!(
        ran.shut_down_last(),
        "the engine is always shut down: {:?}",
        ran.seen
    );
    assert_eq!(commands.len(), 2);
}

#[test]
fn check_json_is_one_protocol_line_per_event() {
    let ran = run_cli(
        &["check", "--json"],
        Script::new(APPS).finishing(Operation::Check, mixed_check()),
    );
    assert_eq!(ran.exit, Exit::Ok);
    assert_eq!(ran.stderr, "");
    let lines = ran.lines();
    assert!(matches!(lines.first().unwrap().event, Event::Hello { .. }));
    assert!(matches!(lines.last().unwrap().event, Event::Stopped));
    assert!(lines.iter().any(
        |l| matches!(&l.event, Event::BatchFinished { summary, .. } if summary.counts.failed == 1)
    ));
    golden("check.jsonl", &ran.stdout);
}

#[test]
fn json_rows_leave_out_the_release_notes() {
    let mut script = Script::new(APPS).finishing(Operation::Check, mixed_check());
    let mut app = snapshot("a/one#portable", RowState::UpdateAvailable);
    app.latest = Some(molt_core::state::LatestRelease {
        tag: "v1.1.0".into(),
        version: "1.1.0".into(),
        name: None,
        published_at: None,
        notes: Some("NOTES ".repeat(20_000)),
        html_url: Some("https://github.com/a/one/releases/tag/v1.1.0".into()),
    });
    script.start.insert(1, Event::AppState { app });
    let ran = run_cli(&["check", "--json"], script);
    assert!(!ran.stdout.contains("NOTES"));
    // The rest of the release is still there.
    assert!(ran.lines().iter().any(|l| matches!(
        &l.event,
        Event::AppState { app } if app.latest.as_ref().is_some_and(|r| r.tag == "v1.1.0"
            && r.notes.is_none()
            && r.html_url.is_some())
    )));
}

#[test]
fn check_accepts_the_flags_watch_js_ignored() {
    let ran = run_cli(
        &["check", "--dry-run", "--force"],
        Script::new(APPS).finishing(Operation::Check, mixed_check()),
    );
    assert_eq!(ran.exit, Exit::Ok);
    assert!(matches!(
        ran.commands()[0],
        Command::Check {
            apps: Selection::All
        }
    ));
}

#[test]
fn global_flags_may_precede_the_verb() {
    let ran = run_cli(
        &["--json", "check"],
        Script::new(&[]).finishing(Operation::Check, vec![]),
    );
    assert_eq!(ran.exit, Exit::Ok);
    assert!(!ran.lines().is_empty());
}

// ---- --only ---------------------------------------------------------------------------------

fn one_check() -> Script {
    Script::new(APPS).finishing(
        Operation::Check,
        vec![result(
            "a/one#portable",
            Outcome::Current,
            None,
            Some("1.0.0"),
        )],
    )
}

#[test]
fn only_matches_the_id_in_any_case() {
    let ran = run_cli(&["check", "--only", "A/ONE"], one_check());
    assert_eq!(ran.exit, Exit::Ok);
    let Command::Check { apps } = ran.commands()[0] else {
        panic!()
    };
    assert_eq!(only_apps(apps), ["a/one#portable"]);
    assert!(matches!(ran.seen[0], Seen::Query(Query::Snapshot)));
    assert_eq!(
        ran.stdout,
        "updated 0, current 1, failed 0\n  · a/one  1.0.0 (already current)\n"
    );
}

#[test]
fn only_matches_the_full_key_too() {
    let ran = run_cli(&["check", "--only=B/Two#Installer"], {
        Script::new(APPS).finishing(Operation::Check, vec![])
    });
    let Command::Check { apps } = ran.commands()[0] else {
        panic!()
    };
    assert_eq!(only_apps(apps), ["b/two#installer"]);
}

#[test]
fn only_an_id_covers_every_type_tracked_for_that_repo() {
    let both: &[&str] = &["a/one#portable", "a/one#installer", "c/three#portable"];
    let ran = run_cli(
        &["update", "--only", "a/one"],
        Script::new(both).finishing(Operation::Update, vec![]),
    );
    let Command::Update { apps, .. } = ran.commands()[0] else {
        panic!()
    };
    assert_eq!(only_apps(apps), ["a/one#portable", "a/one#installer"]);
}

#[test]
fn only_a_type_picks_that_one_app() {
    let both: &[&str] = &["a/one#portable", "a/one#installer"];
    let ran = run_cli(
        &["check", "--only", "a/one#installer"],
        Script::new(both).finishing(Operation::Check, vec![]),
    );
    let Command::Check { apps } = ran.commands()[0] else {
        panic!()
    };
    assert_eq!(only_apps(apps), ["a/one#installer"]);
}

#[test]
fn only_with_no_match_is_an_empty_summary_and_exit_0_as_before() {
    // watch.js: `--only` matching nothing ran nothing, printed "updated 0, current 0,
    // failed 0" and exited 0. Molt adds a line on stderr saying why.
    let ran = run_cli(
        &["update", "--only", "nobody/nothing"],
        Script::new(APPS).command(|c, _| panic!("no command should be sent, got {c:?}")),
    );
    assert_eq!(ran.exit, Exit::Ok);
    assert_eq!(ran.stdout, "updated 0, current 0, failed 0\n");
    assert_eq!(ran.stderr, "No tracked app matches \"nobody/nothing\".\n");
    assert!(ran.commands().len() == 1 && ran.shut_down_last());
}

// ---- update ---------------------------------------------------------------------------------

#[test]
fn update_prints_the_summary_and_exits_1_when_an_app_failed() {
    let ran = run_cli(
        &["update"],
        Script::new(APPS).finishing(Operation::Update, mixed_update()),
    );
    assert_eq!(ran.exit, Exit::Failed);
    assert_eq!(
        ran.stdout,
        "updated 1, current 1, failed 1\n\
         \x20 ✓ a/one  1.0.0 → 1.1.0\n\
         \x20 · b/two  2.0.0 (already current)\n\
         \x20 ✗ c/three  repository not found (deleted, renamed, or private)\n"
    );
    let Command::Update {
        apps,
        scope,
        include_held,
        dry_run,
    } = ran.commands()[0]
    else {
        panic!()
    };
    assert!(matches!(apps, Selection::All));
    assert_eq!(*scope, UpdateScope::UpdatesAndInstalls);
    assert!(!include_held && !dry_run);
}

#[test]
fn update_with_nothing_failed_exits_0() {
    let ran = run_cli(
        &["update"],
        Script::new(APPS).finishing(
            Operation::Update,
            vec![result(
                "a/one#portable",
                Outcome::Updated,
                Some("1"),
                Some("2"),
            )],
        ),
    );
    assert_eq!(ran.exit, Exit::Ok);
    assert_eq!(
        ran.stdout,
        "updated 1, current 0, failed 0\n  ✓ a/one  1 → 2\n"
    );
}

#[test]
fn update_dry_run_sends_dry_run_and_prints_the_plan() {
    let results = vec![
        result(
            "a/one#portable",
            Outcome::DryRun {
                plan: "extract one-1.1.0.zip -> /apps/one".into(),
                install: false,
            },
            Some("1.0.0"),
            Some("1.1.0"),
        ),
        result(
            "b/two#installer",
            Outcome::DryRun {
                plan: "install two.deb silently".into(),
                install: true,
            },
            None,
            Some("2.1.0"),
        ),
    ];
    let ran = run_cli(
        &["update", "--dry-run"],
        Script::new(APPS).finishing(Operation::Update, results),
    );
    assert_eq!(ran.exit, Exit::Ok);
    assert_eq!(
        ran.stdout,
        "would update 1, current 0, failed 0, would install 1\n\
         \x20 ✓ a/one  1.0.0 → 1.1.0  (extract one-1.1.0.zip -> /apps/one)\n\
         \x20 ✓ b/two  — → 2.1.0  (install two.deb silently)\n"
    );
    assert!(matches!(
        ran.commands()[0],
        Command::Update {
            dry_run: true,
            scope: UpdateScope::UpdatesAndInstalls,
            ..
        }
    ));
}

#[test]
fn update_flags_pick_their_scope() {
    for (flag, want) in [
        ("--force", UpdateScope::Force),
        ("--updates-only", UpdateScope::UpdatesOnly),
    ] {
        let ran = run_cli(
            &["update", flag, "--dry-run"],
            Script::new(APPS).finishing(Operation::Update, vec![]),
        );
        let Command::Update { scope, dry_run, .. } = ran.commands()[0] else {
            panic!()
        };
        assert_eq!(*scope, want, "{flag}");
        assert!(dry_run);
    }
}

#[test]
fn update_json_is_the_protocol_stream() {
    let ran = run_cli(
        &["update", "--json", "--only", "a/one"],
        Script::new(&["a/one#portable"]).finishing(
            Operation::Update,
            vec![result(
                "a/one#portable",
                Outcome::Updated,
                Some("1.0.0"),
                Some("1.1.0"),
            )],
        ),
    );
    assert_eq!(ran.exit, Exit::Ok);
    ran.lines();
    golden("update.jsonl", &ran.stdout);
}

#[test]
fn skipped_and_waiting_apps_are_in_the_summary_and_not_failures() {
    let results = vec![
        result(
            "a/one#portable",
            Outcome::Skipped {
                reason: SkipReason::Paused,
            },
            None,
            Some("1.1.0"),
        ),
        result(
            "b/two#installer",
            Outcome::WaitingForInstaller,
            None,
            Some("2"),
        ),
    ];
    let ran = run_cli(
        &["update"],
        Script::new(APPS).finishing(Operation::Update, results),
    );
    assert_eq!(ran.exit, Exit::Ok);
    assert_eq!(
        ran.stdout,
        "updated 0, current 0, failed 0, waiting 1, skipped 1\n\
         \x20 · a/one  update paused\n\
         \x20 … b/two  waiting for the installer to finish\n"
    );
}

#[test]
fn a_batch_with_nothing_to_run_ends_without_waiting() {
    // Accepted with no batch and no jobs: the CLI must not wait for a BatchFinished.
    let ran = run_cli(&["update"], Script::new(APPS).command(|_, _| Ok(Ack::Done)));
    assert_eq!(ran.exit, Exit::Ok);
    assert_eq!(ran.stdout, "updated 0, current 0, failed 0\n");
}

#[test]
fn jobs_without_a_batch_end_when_every_job_has_finished() {
    let mut script = Script::new(APPS).command(|_, events| {
        events.emit(Event::JobFinished {
            job: JobId(1),
            result: result("a/one#portable", Outcome::Current, None, Some("1")),
        });
        Ok(Ack::Started {
            batch: None,
            jobs: vec![JobId(1), JobId(2)],
        })
    });
    script.die_after_command = true;
    let ran = run_cli(&["check"], script);
    // Job 2 never finishes and the events end: that is an engine failure, not a hang.
    assert_eq!(ran.exit, Exit::Error);

    let ran = run_cli(
        &["check"],
        Script::new(APPS).command(|_, events| {
            for (job, k) in [(1, "a/one#portable"), (2, "b/two#installer")] {
                events.emit(Event::JobFinished {
                    job: JobId(job),
                    result: result(k, Outcome::Current, None, Some("1")),
                });
            }
            Ok(Ack::Started {
                batch: None,
                jobs: vec![JobId(1), JobId(2)],
            })
        }),
    );
    assert_eq!(ran.exit, Exit::Ok);
    // No BatchFinished: the summary is built from the results the CLI saw.
    assert_eq!(
        ran.stdout,
        "updated 0, current 2, failed 0\n  · a/one  1 (already current)\n  · b/two  1 (already current)\n"
    );
}

// ---- list-assets ------------------------------------------------------------------------------

fn validate(tag: &str, assets: &[(&str, u64)]) -> Reply {
    Reply::Validate(Box::new(ValidatePreview {
        repo: RepoRef::new("Owner", "Repo"),
        latest: molt_core::state::LatestRelease {
            tag: tag.into(),
            version: tag.trim_start_matches('v').into(),
            name: None,
            published_at: None,
            notes: None,
            html_url: None,
        },
        assets: assets
            .iter()
            .map(|(name, size)| AssetSummary {
                name: (*name).into(),
                size: *size,
            })
            .collect(),
        portable: TypeOffer::NotPublished,
        installer: TypeOffer::NotPublished,
        tracked_as: vec![],
        default_dir: None,
    }))
}

#[test]
fn list_assets_prints_the_tag_and_the_names() {
    let ran = run_cli(
        &["list-assets", "owner/repo"],
        Script::new(APPS).query(|q| match q {
            Query::Validate { repo, query } => {
                assert_eq!(repo.to_string(), "owner/repo");
                assert!(!query.prerelease && query.tag_prefix.is_none());
                Ok(validate(
                    "v1.2.3",
                    &[("tool-1.2.3.zip", 10), ("tool-1.2.3.deb", 20)],
                ))
            }
            other => panic!("{other:?}"),
        }),
    );
    assert_eq!(ran.exit, Exit::Ok);
    // watch.js: "owner/repo @ tag", then "  name" per asset, as typed.
    assert_eq!(
        ran.stdout,
        "owner/repo @ v1.2.3\n  tool-1.2.3.zip\n  tool-1.2.3.deb\n"
    );
    assert_eq!(ran.stderr, "");
    assert!(ran.commands().len() == 1 && ran.shut_down_last());
}

/// D8-F24: watch.js read the latest stable release whatever the app tracks.
#[test]
fn list_assets_reads_the_release_check_would_use() {
    let tracked = |prerelease: bool, prefix: Option<&str>| {
        let mut app = AppDef::new(RepoRef::new("Owner", "Repo"), AppType::Portable);
        app.prerelease = prerelease;
        app.tag_prefix = prefix.map(Into::into);
        vec![app]
    };
    for (apps, args, prerelease, prefix) in [
        (vec![], &["list-assets", "owner/repo"][..], false, None),
        (vec![], &["list-assets", "owner/repo", "--beta"], true, None),
        (
            tracked(true, None),
            &["list-assets", "owner/repo"],
            true,
            None,
        ),
        (
            tracked(false, Some("desktop-")),
            &["list-assets", "owner/repo"],
            false,
            Some("desktop-"),
        ),
        (
            tracked(false, Some("desktop-")),
            &["list-assets", "owner/repo", "--beta"],
            true,
            Some("desktop-"),
        ),
        // Another repo's settings don't apply.
        (tracked(true, None), &["list-assets", "o/r"], false, None),
    ] {
        let mut script = Script::new(&[]).query(|_| Ok(validate("1", &[])));
        script.config.apps = apps;
        let ran = run_cli(args, script);
        assert_eq!(ran.exit, Exit::Ok);
        let sent = ran
            .seen
            .iter()
            .find_map(|s| match s {
                Seen::Query(Query::Validate { query, .. }) => Some(query.clone()),
                _ => None,
            })
            .expect("a Validate query");
        assert_eq!(
            (sent.prerelease, sent.tag_prefix.as_deref()),
            (prerelease, prefix),
            "{args:?}"
        );
    }
}

#[test]
fn list_assets_with_no_assets() {
    let ran = run_cli(
        &["list-assets", "o/r"],
        Script::new(&[]).query(|_| Ok(validate("1", &[]))),
    );
    assert_eq!(ran.stdout, "o/r @ 1\n  (no assets)\n");
}

#[test]
fn list_assets_json_adds_one_assets_line_to_the_stream() {
    let ran = run_cli(
        &["--json", "list-assets", "owner/repo"],
        Script::new(APPS).query(|_| Ok(validate("v1.2.3", &[("a.zip", 10), ("b.deb", 20)]))),
    );
    assert_eq!(ran.exit, Exit::Ok);
    let value: Vec<serde_json::Value> = ran
        .stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    for (i, v) in value.iter().enumerate() {
        assert_eq!(v["seq"], i as u64);
        assert_eq!(v["v"], 1);
    }
    let assets = value.iter().find(|v| v["event"] == "assets").unwrap();
    assert_eq!(assets["repo"], "owner/repo");
    assert_eq!(assets["tag"], "v1.2.3");
    assert_eq!(assets["assets"][1]["name"], "b.deb");
    golden("list-assets.jsonl", &ran.stdout);
}

#[test]
fn list_assets_failure_is_exit_3_with_the_reason() {
    let ran = run_cli(
        &["list-assets", "ghost/town"],
        Script::new(&[]).query(|_| Err(MoltError::RepoMissing)),
    );
    assert_eq!(ran.exit, Exit::Error);
    assert_eq!(ran.stdout, "");
    assert_eq!(
        ran.stderr,
        "Couldn't list the files for ghost/town: repository not found (deleted, renamed, or private).\n"
    );
    assert!(ran.shut_down_last());
}

#[test]
fn list_assets_does_not_need_a_readable_config() {
    let mut script = Script::new(&[]).query(|_| Ok(validate("1", &[("x", 1)])));
    script.start = vec![
        hello(),
        Event::ConfigUnreadable {
            error: molt_core::config::ConfigError {
                at: None,
                problem: molt_core::config::ConfigProblem::Syntax {
                    line: 1,
                    column: 2,
                    detail: "oops".into(),
                },
            },
            at_launch: true,
        },
        Event::Ready,
    ];
    let ran = run_cli(&["list-assets", "o/r"], script);
    assert_eq!(ran.exit, Exit::Ok);
    assert_eq!(ran.stdout, "o/r @ 1\n  x\n");
}

#[test]
fn list_assets_reads_the_repo_like_watch_js() {
    // watch.js: `const [owner, repo] = arg.split('/')`: a third segment is ignored.
    let ran = run_cli(
        &["list-assets", "a/b/c"],
        Script::new(&[]).query(|q| match q {
            Query::Validate { repo, .. } => {
                assert_eq!(repo.to_string(), "a/b");
                Ok(validate("1", &[]))
            }
            other => panic!("{other:?}"),
        }),
    );
    assert_eq!(ran.stdout, "a/b @ 1\n  (no assets)\n");
}

#[test]
fn list_assets_without_owner_and_repo_is_a_usage_error_before_any_engine_starts() {
    for arg in ["noslash", "/repo", "owner/", ""] {
        let ran = run_cli(&["list-assets", arg], Script::new(&[]));
        assert_eq!(ran.exit, Exit::Usage, "{arg:?}");
        assert!(!ran.engine_started, "{arg:?}");
        assert_eq!(
            ran.stderr,
            "Give the project as owner/repo, for example: molt list-assets owner/repo\n"
        );
    }
}

// ---- usage, help, version --------------------------------------------------------------------

#[test]
fn usage_errors_exit_2_and_start_no_engine() {
    for args in [
        &[][..],
        &["frobnicate"],
        &["list-assets"],
        &["check", "--bogus"],
        &["check", "--only"],
        &["update", "--force", "--updates-only"],
    ] {
        let ran = run_cli(args, Script::new(&[]));
        assert_eq!(ran.exit, Exit::Usage, "{args:?}");
        assert!(!ran.engine_started, "{args:?}");
        assert_eq!(ran.stdout, "", "{args:?}");
        assert!(!ran.stderr.is_empty(), "{args:?}");
    }
}

#[test]
fn state_flag_is_explained_not_ignored() {
    let ran = run_cli(&["check", "--state", "s.json"], Script::new(&[]));
    assert_eq!(ran.exit, Exit::Usage);
    assert!(!ran.engine_started);
    assert_eq!(
        ran.stderr,
        "Molt keeps state.json in its config folder, so there is no --state. Use --config-dir to choose the folder.\n"
    );
}

#[test]
fn help_and_version_exit_0_on_stdout() {
    for args in [
        &["--help"][..],
        &["-h"],
        &["check", "--help"],
        &["update", "-h"],
    ] {
        let ran = run_cli(args, Script::new(&[]));
        assert_eq!(ran.exit, Exit::Ok, "{args:?}");
        assert!(ran.stdout.contains("Usage:"), "{args:?}");
        assert_eq!(ran.stderr, "");
        assert!(!ran.engine_started);
    }
    let ran = run_cli(&["--version"], Script::new(&[]));
    assert_eq!(ran.exit, Exit::Ok);
    assert_eq!(ran.stdout, "molt 0.0.0 (event protocol 1)\n");
}

#[test]
fn top_level_help_documents_the_exit_codes_and_the_environment() {
    let ran = run_cli(&["--help"], Script::new(&[]));
    for needle in [
        "Exit codes:",
        "130  stopped with Ctrl-C",
        "4    another Molt",
        "MOLT_CONFIG_DIR",
        "GITHUB_TOKEN",
        "--json",
        "--config <FILE>",
    ] {
        assert!(
            ran.stdout.contains(needle),
            "missing {needle:?}:\n{}",
            ran.stdout
        );
    }
}

#[test]
fn config_flags_reach_the_engine_as_folders() {
    let ran = run_cli(
        &[
            "check",
            "--config",
            "/s/c.json",
            "--config-dir",
            "/s/cfg",
            "--data-dir",
            "/s/data",
        ],
        Script::new(&[]).finishing(Operation::Check, vec![]),
    );
    let paths = ran.paths.unwrap();
    assert_eq!(paths.config_file, std::path::Path::new("/s/c.json"));
    assert_eq!(paths.config_dir, std::path::Path::new("/s/cfg"));
    assert_eq!(paths.data_dir, std::path::Path::new("/s/data"));
}

// ---- the lock held by another Molt --------------------------------------------------------------

const LOCKED_TEXT: &str = "Another Molt is already updating (process 4242). Nothing was changed. Try again when it finishes.\n";

#[test]
fn a_refused_update_because_of_the_lock_is_exit_4() {
    let ran = run_cli(
        &["update"],
        Script::new(APPS).command(|_, _| Err(MoltError::UpdateLocked { pid: Some(4242) })),
    );
    assert_eq!(ran.exit, Exit::Locked);
    assert_eq!(ran.stdout, "");
    assert_eq!(ran.stderr, LOCKED_TEXT);
    assert!(ran.shut_down_last());
}

#[test]
fn the_lock_without_a_known_pid() {
    let ran = run_cli(
        &["update"],
        Script::new(APPS).command(|_, _| Err(MoltError::UpdateLocked { pid: None })),
    );
    assert_eq!(ran.exit, Exit::Locked);
    assert_eq!(
        ran.stderr,
        "Another Molt is already updating. Nothing was changed. Try again when it finishes.\n"
    );
}

#[test]
fn the_lock_banner_cancels_the_queued_jobs_and_exits_4() {
    // The engine accepts the update, queues behind the other Molt and raises banner B6.
    let ran = run_cli(
        &["update"],
        Script::new(APPS).command(|command, events| match command {
            Command::Update { .. } => {
                events.emit(Event::BatchStarted {
                    batch: BatchId(1),
                    op: Operation::Update,
                    apps: 3,
                });
                events.emit(Event::Banner {
                    banner: Banner::UpdateLocked { pid: Some(4242) },
                });
                Ok(Ack::Started {
                    batch: Some(BatchId(1)),
                    jobs: jobs_of(1, 3),
                })
            }
            Command::Cancel {
                target: CancelTarget::All,
            } => {
                let results: Vec<_> = APPS
                    .iter()
                    .map(|k| result(k, Outcome::Cancelled, None, None))
                    .collect();
                for event in batch_events(1, Operation::Update, &results)
                    .into_iter()
                    .skip(1)
                {
                    events.emit(event);
                }
                Ok(Ack::Done)
            }
            other => panic!("{other:?}"),
        }),
    );
    assert_eq!(ran.exit, Exit::Locked);
    assert_eq!(ran.stdout, "", "no summary of jobs that never ran");
    assert_eq!(ran.stderr, LOCKED_TEXT);
    let cancels = ran
        .commands()
        .into_iter()
        .filter(|c| {
            matches!(
                c,
                Command::Cancel {
                    target: CancelTarget::All
                }
            )
        })
        .count();
    assert_eq!(cancels, 1);
}

#[test]
fn an_app_installed_before_the_lock_was_lost_is_still_listed() {
    // One job installed, then another Molt took the lock: the engine raises B6 and the
    // CLI cancels the rest. "Nothing was changed" would be untrue here.
    let ran = run_cli(
        &["update"],
        Script::new(APPS).command(|command, events| match command {
            Command::Update { .. } => {
                let done = result("a/one#portable", Outcome::Updated, Some("1"), Some("2"));
                events.emit(Event::BatchStarted {
                    batch: BatchId(1),
                    op: Operation::Update,
                    apps: 3,
                });
                events.emit(Event::JobFinished {
                    job: JobId(101),
                    result: done,
                });
                events.emit(Event::Banner {
                    banner: Banner::UpdateLocked { pid: Some(4242) },
                });
                Ok(Ack::Started {
                    batch: Some(BatchId(1)),
                    jobs: jobs_of(1, 3),
                })
            }
            Command::Cancel {
                target: CancelTarget::All,
            } => {
                let results = vec![
                    result("a/one#portable", Outcome::Updated, Some("1"), Some("2")),
                    result("b/two#portable", Outcome::Cancelled, None, None),
                    result("c/three#portable", Outcome::Cancelled, None, None),
                ];
                for event in batch_events(1, Operation::Update, &results)
                    .into_iter()
                    .skip(1)
                {
                    if !matches!(&event, Event::JobFinished { job, .. } if *job == JobId(101))
                        && !matches!(&event, Event::JobStarted { job, .. } if *job == JobId(101))
                    {
                        events.emit(event);
                    }
                }
                Ok(Ack::Done)
            }
            other => panic!("{other:?}"),
        }),
    );
    assert_eq!(ran.exit, Exit::Locked);
    assert!(ran.stdout.contains("✓ a/one  1 → 2"), "{}", ran.stdout);
    assert_eq!(
        ran.stderr,
        "Another Molt is already updating (process 4242). Apps finished before that are listed above; the rest weren't changed. Try again when it finishes.\n"
    );
}

#[test]
fn a_job_that_failed_on_the_lock_is_exit_4() {
    let failed = result(
        "a/one#portable",
        Outcome::Failed {
            error: MoltError::UpdateLocked { pid: Some(4242) },
        },
        None,
        None,
    );
    let ran = run_cli(
        &["update"],
        Script::new(APPS).finishing(Operation::Update, vec![failed]),
    );
    assert_eq!(ran.exit, Exit::Locked);
    assert_eq!(ran.stderr, LOCKED_TEXT);
}

// ---- config and engine trouble ---------------------------------------------------------------------

#[test]
fn an_unreadable_config_is_exit_3_and_nothing_is_run() {
    let mut script = Script::new(&[]).command(|c, _| panic!("{c:?}"));
    script.start = vec![
        hello(),
        Event::ConfigUnreadable {
            error: molt_core::config::ConfigError {
                at: None,
                problem: molt_core::config::ConfigProblem::Syntax {
                    line: 3,
                    column: 7,
                    detail: "expected a value".into(),
                },
            },
            at_launch: true,
        },
        Event::Ready,
    ];
    let ran = run_cli(&["check"], script);
    assert_eq!(ran.exit, Exit::Error);
    assert_eq!(ran.stdout, "");
    assert_eq!(
        ran.stderr,
        "Molt can't read config.json: line 3, column 7: expected a value. Nothing was checked. Fix the file, or restore a backup from the Molt window, then run molt again.\n"
    );
    assert!(ran.commands().len() == 1 && ran.shut_down_last());
}

#[test]
fn an_engine_that_stops_before_ready_is_exit_3() {
    let mut script = Script::new(&[]);
    script.start = vec![hello()];
    script.die_after_start = true;
    let ran = run_cli(&["check"], script);
    assert_eq!(ran.exit, Exit::Error);
    assert_eq!(ran.stderr, "Molt's engine stopped before it was ready.\n");
}

#[test]
fn an_engine_that_stops_mid_run_is_exit_3_and_names_it() {
    let mut script = Script::new(APPS).command(|_, _| {
        // Accepts, then goes away without a BatchFinished.
        Ok(Ack::Started {
            batch: Some(BatchId(1)),
            jobs: jobs_of(1, 3),
        })
    });
    script.die_after_command = true;
    let ran = run_cli(&["update"], script);
    assert_eq!(ran.exit, Exit::Error, "{}", ran.stderr);
    assert_eq!(ran.stdout, "", "no summary of a run that didn't finish");
    assert_eq!(
        ran.stderr,
        "Molt's engine stopped before the run finished.\n"
    );
}

#[test]
fn a_refused_command_is_exit_3_with_the_engines_words() {
    let ran = run_cli(
        &["update"],
        Script::new(APPS).command(|_, _| {
            Err(MoltError::Internal {
                detail: "boom".into(),
            })
        }),
    );
    assert_eq!(ran.exit, Exit::Error);
    assert_eq!(ran.stderr, "internal error: boom\n");
}

#[test]
fn engine_start_failure_is_exit_3() {
    // The closure in `run_cli` can't fail, so call the library directly.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (_press, interrupts) = tokio::sync::mpsc::unbounded_channel();
    let env = test_env();
    let exit = runtime.block_on(molt_cli::run(
        ["molt", "check"],
        molt_cli::Io {
            stdout: &mut out,
            stderr: &mut err,
            clock: &FixedClock,
            env: &env,
            interrupts,
        },
        |_| {
            Err(MoltError::Io {
                op: "open the keyring".into(),
                path: "-".into(),
                detail: "no".into(),
            })
        },
    ));
    assert_eq!(exit, Exit::Error);
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "Molt couldn't start: open the keyring failed for -: no.\n"
    );
}

// ---- rate limits -----------------------------------------------------------------------------------

#[test]
fn a_rate_limit_stops_the_run_like_watch_js_did() {
    let ran = run_cli(
        &["check"],
        Script::new(APPS).command(|command, events| match command {
            Command::Check { .. } => {
                events.emit(Event::BatchStarted {
                    batch: BatchId(1),
                    op: Operation::Check,
                    apps: 3,
                });
                events.emit(Event::RateLimitPaused {
                    reset: Some(molt_core::Timestamp(NOW.0 + 12 * 60_000 - 1)),
                    throttled: false,
                });
                Ok(Ack::Started {
                    batch: Some(BatchId(1)),
                    jobs: jobs_of(1, 3),
                })
            }
            Command::Cancel { .. } => {
                let limited = MoltError::RateLimited {
                    limit: RateLimitKind::Primary { reset: None },
                    authenticated: false,
                };
                let results = vec![
                    result(
                        "a/one#portable",
                        Outcome::Failed { error: limited },
                        None,
                        None,
                    ),
                    result(
                        "b/two#installer",
                        Outcome::Skipped {
                            reason: SkipReason::RunStopped,
                        },
                        None,
                        None,
                    ),
                ];
                for event in batch_events(1, Operation::Check, &results)
                    .into_iter()
                    .skip(1)
                {
                    events.emit(event);
                }
                Ok(Ack::Done)
            }
            other => panic!("{other:?}"),
        }),
    );
    // watch.js: a rate limit ended the run; check still exits 0.
    assert_eq!(ran.exit, Exit::Ok);
    assert_eq!(
        ran.stderr,
        "GitHub's rate limit is used up, so Molt stopped here. It resets in 12 min; run molt again then. A token raises the limit from 60 to 5,000 an hour.\n"
    );
    assert_eq!(
        ran.stdout,
        "updated 0, current 0, failed 1, skipped 1\n\
         \x20 ✗ a/one  GitHub rate limit hit\n\
         \x20 · b/two  not checked: the run stopped early\n"
    );
    assert!(ran.commands().iter().any(|c| matches!(
        c,
        Command::Cancel {
            target: CancelTarget::All
        }
    )));
}

/// The engine doesn't fail the apps a rate limit leaves waiting: the CLI cancels them. The
/// update still didn't happen, and watch.js exited 1.
#[test]
fn an_update_cut_short_by_a_rate_limit_exits_1() {
    for (verb, op, exit) in [
        ("update", Operation::Update, Exit::Failed),
        ("check", Operation::Check, Exit::Ok),
    ] {
        let ran = run_cli(
            &[verb],
            Script::new(APPS).command(move |command, events| match command {
                Command::Check { .. } | Command::Update { .. } => {
                    events.emit(Event::RateLimitPaused {
                        reset: None,
                        throttled: false,
                    });
                    Ok(Ack::Started {
                        batch: Some(BatchId(1)),
                        jobs: jobs_of(1, 1),
                    })
                }
                Command::Cancel { .. } => {
                    let results = [result("a/one#portable", Outcome::Cancelled, None, None)];
                    for event in batch_events(1, op, &results) {
                        events.emit(event);
                    }
                    Ok(Ack::Done)
                }
                other => panic!("{other:?}"),
            }),
        );
        assert_eq!(ran.exit, exit, "{verb}: {}", ran.stdout);
    }
}

#[test]
fn a_rejected_token_is_a_failed_app_and_update_exits_1() {
    let ran = run_cli(
        &["update"],
        Script::new(APPS).finishing(
            Operation::Update,
            vec![result(
                "a/one#portable",
                Outcome::Failed {
                    error: MoltError::BadToken {
                        token: TokenSource::Env,
                    },
                },
                None,
                None,
            )],
        ),
    );
    assert_eq!(ran.exit, Exit::Failed);
    assert!(ran.stdout.contains("GitHub rejected the access token"));
}

// ---- Ctrl-C ------------------------------------------------------------------------------------------

/// An engine that takes an update, "presses Ctrl-C" at once, and finishes the batch as
/// cancelled when it is sent `Cancel`.
fn cancellable(press: Presses, presses: usize) -> Script {
    Script::new(APPS).command(move |command, events| match command {
        Command::Update { .. } | Command::Check { .. } => {
            events.emit(Event::BatchStarted {
                batch: BatchId(1),
                op: Operation::Update,
                apps: 3,
            });
            for _ in 0..presses {
                press.0.send(()).unwrap();
            }
            Ok(Ack::Started {
                batch: Some(BatchId(1)),
                jobs: jobs_of(1, 3),
            })
        }
        Command::Cancel {
            target: CancelTarget::All,
        } => {
            let results = vec![
                result("a/one#portable", Outcome::Updated, Some("1"), Some("2")),
                result("b/two#installer", Outcome::Cancelled, None, None),
                result("c/three#portable", Outcome::Cancelled, None, None),
            ];
            for event in batch_events(1, Operation::Update, &results)
                .into_iter()
                .skip(1)
            {
                events.emit(event);
            }
            Ok(Ack::Done)
        }
        other => panic!("{other:?}"),
    })
}

#[test]
fn ctrl_c_sends_cancel_prints_what_finished_and_exits_130() {
    let ran = run_cli_with(&["update"], |press| cancellable(press, 1));
    assert_eq!(ran.exit, Exit::Interrupted);
    let cancels: Vec<_> = ran
        .commands()
        .into_iter()
        .filter(|c| matches!(c, Command::Cancel { .. }))
        .collect();
    assert_eq!(cancels.len(), 1);
    assert!(matches!(
        cancels[0],
        Command::Cancel {
            target: CancelTarget::All
        }
    ));
    assert_eq!(
        ran.stdout,
        "updated 1, current 0, failed 0, cancelled 2\n\
         \x20 ✓ a/one  1 → 2\n\
         \x20 · b/two  cancelled\n\
         \x20 · c/three  cancelled\n"
    );
    assert_eq!(
        ran.stderr,
        "Cancelling. Installs already under way finish first; press Ctrl-C again to stop waiting.\nCancelled.\n"
    );
    // Cancelled, then shut down cleanly: Stopped was read.
    assert!(ran.shut_down_last());
}

#[test]
fn ctrl_c_in_json_mode_still_ends_the_stream_with_stopped() {
    let ran = run_cli_with(&["--json", "update"], |press| cancellable(press, 1));
    assert_eq!(ran.exit, Exit::Interrupted);
    let lines = ran.lines();
    assert!(matches!(lines.last().unwrap().event, Event::Stopped));
    golden("cancelled.jsonl", &ran.stdout);
}

#[test]
fn a_second_ctrl_c_stops_waiting_and_still_asks_the_engine_to_shut_down() {
    // The engine never finishes the batch.
    let ran = run_cli_with(&["update"], |press| {
        Script::new(APPS).command(move |command, _| match command {
            Command::Update { .. } => {
                press.0.send(()).unwrap();
                press.0.send(()).unwrap();
                Ok(Ack::Started {
                    batch: Some(BatchId(1)),
                    jobs: jobs_of(1, 3),
                })
            }
            Command::Cancel { .. } => Ok(Ack::Done),
            other => panic!("{other:?}"),
        })
    });
    assert_eq!(ran.exit, Exit::Interrupted);
    assert!(ran.shut_down_last());
    assert!(ran.stderr.ends_with(
        "Stopped waiting. An install that was under way is recovered the next time Molt starts.\n"
    ));
    assert_eq!(ran.stdout, "");
}

#[test]
fn ctrl_c_while_the_engine_is_still_starting_cancels_and_exits_130() {
    let ran = run_cli_with(&["check"], |press| {
        press.0.send(()).unwrap();
        // Ready arrives; the press was already waiting. No command may be sent.
        Script::new(APPS).command(|c, _| match c {
            Command::Cancel { .. } => Ok(Ack::Done),
            other => panic!("{other:?}"),
        })
    });
    assert_eq!(ran.exit, Exit::Interrupted);
    assert!(
        !ran.commands()
            .iter()
            .any(|c| matches!(c, Command::Check { .. })),
        "{:?}",
        ran.seen
    );
    assert!(ran.shut_down_last());
}

#[test]
fn ctrl_c_during_list_assets_gives_up_on_the_query() {
    let ran = run_cli_with(&["list-assets", "o/r"], |press| {
        press.0.send(()).unwrap();
        Script::new(&[]).query(|_| Ok(validate("1", &[])))
    });
    assert_eq!(ran.exit, Exit::Interrupted);
    assert_eq!(ran.stdout, "");
    assert!(ran.shut_down_last());
}

// ---- progress and noise ---------------------------------------------------------------------------

#[test]
fn progress_and_row_updates_are_in_the_json_stream_and_not_in_the_text() {
    let ran = run_cli(
        &["update"],
        Script::new(APPS).command(|command, events| match command {
            Command::Update { .. } => {
                events.emit(Event::BatchStarted {
                    batch: BatchId(1),
                    op: Operation::Update,
                    apps: 1,
                });
                events.emit(Event::Progress {
                    job: JobId(101),
                    app: Some(key("a/one#portable")),
                    phase: molt_engine::job::Phase::Downloading,
                    bytes: 10,
                    total: Some(100),
                });
                let r = result("a/one#portable", Outcome::Updated, Some("1"), Some("2"));
                events.emit(Event::JobFinished {
                    job: JobId(101),
                    result: r.clone(),
                });
                events.emit(Event::BatchFinished {
                    batch: BatchId(1),
                    summary: molt_core::outcome::build_summary(&[r]),
                });
                Ok(Ack::Started {
                    batch: Some(BatchId(1)),
                    jobs: vec![JobId(101)],
                })
            }
            other => panic!("{other:?}"),
        }),
    );
    assert_eq!(ran.exit, Exit::Ok);
    assert_eq!(
        ran.stdout,
        "updated 1, current 0, failed 0\n  ✓ a/one  1 → 2\n"
    );
    assert_eq!(ran.stderr, "");
}
