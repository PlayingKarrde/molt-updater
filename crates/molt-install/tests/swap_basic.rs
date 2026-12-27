//! Behaviour of the swap, recovery, relocations and cleanup, including the git-updater
//! tests of `installPortable`/`swapDir` (`hardening.test.js`, `extract.test.js`) and
//! `relocate()`.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use common::scenario::{
    Ending, NEW, OLD, PREV_MANIFEST, no_waits, run_swap, setup_relocation, setup_swap,
};
use common::{Fault, FaultFs, TempDir, files_of, names, snapshot, write_tree};
use molt_core::MoltError;
use molt_core::config::Relocation;
use molt_core::error::RelocationFailure;
use molt_install::fs::{FsOps, StdFs};
use molt_install::swap::{
    self, CleanupPolicy, RelocationRecovery, SwapOptions, parked_path, recover_relocation,
};
use molt_install::{Recovery, RelocationNote, relocate};

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// begin → write payload → swap_in → commit, with explicit options.
fn swap_with(
    target: &Path,
    journal: &Path,
    payload_spec: &[(&str, &str)],
    prev: &[&str],
    carry_over: bool,
) -> Vec<String> {
    let staged = swap::begin(&StdFs, journal, target).expect("begin");
    let payload = staged.stage().join("pkg");
    write_tree(&payload, payload_spec);
    let files = files_of(&payload);
    let prev: Vec<String> = prev.iter().map(|s| s.to_string()).collect();
    let retry = no_waits();
    let opts = SwapOptions {
        prev_manifest: &prev,
        carry_over,
        retry: &retry,
    };
    staged
        .swap_in(&StdFs, &payload, &files, &opts)
        .expect("swap_in")
        .commit(&StdFs)
        .expect("commit");
    files
}

#[test]
fn upgrade_drops_stale_files_keeps_user_files_and_leaves_nothing() {
    // hardening.test.js "dir-swap upgrade drops stale files, keeps user files, no leftovers"
    let tmp = TempDir::new("basic");
    let dest = tmp.path().join("app");
    write_tree(
        &dest,
        &[
            ("keep.dll", "old-version"),
            ("stale.dll", "gone in new version"),
            ("settings/user.cfg", "my settings"),
        ],
    );
    let manifest = swap_with(
        &dest,
        &tmp.path().join("j"),
        &[("keep.dll", "new-version"), ("extra.txt", "new")],
        &["keep.dll", "stale.dll"],
        true,
    );
    assert_eq!(manifest, ["extra.txt", "keep.dll"]);
    assert_eq!(read(&dest.join("keep.dll")), "new-version");
    assert!(
        !dest.join("stale.dll").exists(),
        "stale file gone with the old dir"
    );
    assert_eq!(read(&dest.join("settings/user.cfg")), "my settings");
    assert!(!parked_path(&dest).exists(), "old dir removed on commit");
    assert_eq!(names(tmp.path()), ["app", "j"]);
    assert_eq!(names(&tmp.path().join("j")), Vec::<String>::new());
}

#[test]
fn carry_over_never_writes_inside_a_bundle_even_with_no_previous_manifest() {
    // extract.test.js "swapDir: carry-over never writes inside a bundle"
    let tmp = TempDir::new("bundle");
    let dest = tmp.path().join("App");
    write_tree(
        &dest,
        &[
            ("Foo.app/Contents/Info.plist", "plist"),
            ("Foo.app/Contents/stale.dylib", "old"),
            ("settings.ini", "keep me"),
        ],
    );
    swap_with(
        &dest,
        &tmp.path().join("j"),
        &[("Foo.app/Contents/Info.plist", "plist")],
        &[],
        true,
    );
    assert_eq!(
        read(&dest.join("settings.ini")),
        "keep me",
        "sibling user file carried"
    );
    assert!(
        !dest.join("Foo.app/Contents/stale.dylib").exists(),
        "a foreign file inside the bundle would break its signature"
    );
}

#[test]
fn an_app_folder_that_is_itself_a_bundle_gets_no_carry_over() {
    let tmp = TempDir::new("isbundle");
    let dest = tmp.path().join("Foo.app");
    write_tree(
        &dest,
        &[("Contents/Info.plist", "v1"), ("Contents/user.txt", "x")],
    );
    swap_with(
        &dest,
        &tmp.path().join("j"),
        &[("Contents/Info.plist", "v2")],
        &[],
        true,
    );
    assert_eq!(files_of(&dest), ["Contents/Info.plist"]);
}

#[test]
fn carry_over_false_does_not_leak_old_files() {
    // hardening.test.js "swapDir: carryOver false does not leak old files into the new dest"
    let tmp = TempDir::new("nocarry");
    let dest = tmp.path().join("app");
    write_tree(&dest, &[("settings.cfg", "user settings")]);
    let files = swap_with(
        &dest,
        &tmp.path().join("j"),
        &[("app.exe", "v2")],
        &[],
        false,
    );
    assert_eq!(files, ["app.exe"]);
    assert_eq!(read(&dest.join("app.exe")), "v2");
    assert!(
        !dest.join("settings.cfg").exists(),
        "old file must NOT carry over"
    );
    assert!(!parked_path(&dest).exists());
}

#[test]
fn fresh_install_just_moves_the_payload_into_place() {
    // hardening.test.js "swapDir: no previous dest (fresh install)"
    let tmp = TempDir::new("fresh");
    let dest = tmp.path().join("apps").join("app");
    let files = swap_with(
        &dest,
        &tmp.path().join("j"),
        &[("app.exe", "v1")],
        &[],
        true,
    );
    assert_eq!(files, ["app.exe"]);
    assert_eq!(read(&dest.join("app.exe")), "v1");
    assert_eq!(names(&tmp.path().join("apps")), ["app"]);
}

#[test]
fn the_full_scenario_matches_the_expected_tree() {
    let tmp = TempDir::new("full");
    let c = setup_swap(tmp.path(), false);
    run_swap(&StdFs, &c, Ending::Commit).expect("swap");
    assert_eq!(snapshot(&c.target), Some(c.new.clone()));
    // Sanity on the scenario itself, so an empty expectation can't pass.
    assert!(c.new.len() >= NEW.len() && OLD.len() > PREV_MANIFEST.len());
}

#[test]
fn a_locked_old_folder_is_files_in_use_and_nothing_changes() {
    let tmp = TempDir::new("locked");
    let c = setup_swap(tmp.path(), false);
    let fs = FaultFs::new(Fault::None).with_locked(&c.target);
    let err = run_swap(&fs, &c, Ending::Commit).expect_err("locked");
    assert!(matches!(err, MoltError::FilesInUse), "{err:?}");
    assert_eq!(snapshot(&c.target), c.old);
    assert_eq!(names(c.target.parent().expect("apps")), ["App"]);
    assert_eq!(names(&c.journal), Vec::<String>::new());
}

#[test]
fn a_payload_outside_the_stage_is_refused() {
    let tmp = TempDir::new("outside");
    let c = setup_swap(tmp.path(), false);
    let staged = swap::begin(&StdFs, &c.journal, &c.target).expect("begin");
    let elsewhere = tmp.path().join("elsewhere");
    write_tree(&elsewhere, &[("x", "y")]);
    let retry = no_waits();
    let opts = SwapOptions {
        prev_manifest: &[],
        carry_over: true,
        retry: &retry,
    };
    let err = staged
        .swap_in(&StdFs, &elsewhere, &["x".into()], &opts)
        .expect_err("refused");
    assert!(matches!(err, MoltError::Internal { .. }));
    assert_eq!(snapshot(&c.target), c.old);
    assert_eq!(names(c.target.parent().expect("apps")), ["App"]);
}

// ---- recovery ---------------------------------------------------------------------------

#[test]
fn a_parked_folder_without_the_app_is_put_back() {
    // hardening.test.js "recovers a crashed swap (parked old dir, missing dest)"
    let tmp = TempDir::new("legacy1");
    let dest = tmp.path().join("app");
    write_tree(&parked_path(&dest), &[("app.exe", "v1")]);
    let r = molt_install::recover(&StdFs, &tmp.path().join("j"), &dest).expect("recover");
    assert_eq!(r, Recovery::RestoredPrevious);
    assert_eq!(read(&dest.join("app.exe")), "v1");
    assert!(!parked_path(&dest).exists());
    // ...and the next update then installs over it.
    swap_with(
        &dest,
        &tmp.path().join("j"),
        &[("app.exe", "v2")],
        &[],
        true,
    );
    assert_eq!(read(&dest.join("app.exe")), "v2");
}

#[test]
fn a_parked_folder_beside_the_app_is_removed() {
    let tmp = TempDir::new("legacy2");
    let dest = tmp.path().join("app");
    write_tree(&dest, &[("app.exe", "v2")]);
    write_tree(&parked_path(&dest), &[("app.exe", "v1")]);
    let r = molt_install::recover(&StdFs, &tmp.path().join("j"), &dest).expect("recover");
    assert_eq!(r, Recovery::RemovedLeftovers);
    assert_eq!(names(tmp.path()), ["app"]);
    assert_eq!(
        molt_install::recover(&StdFs, &tmp.path().join("j"), &dest).ok(),
        Some(Recovery::Clean)
    );
}

/// The journal format is part of the contract between Molt versions: a journal written by
/// hand in the documented format recovers.
#[test]
fn a_documented_swap_journal_recovers() {
    let tmp = TempDir::new("format");
    let apps = tmp.path().join("apps");
    let target = apps.join("App");
    let stage = apps.join(".molt-stage-App-1");
    write_tree(&parked_path(&target), &[("app.exe", "v1")]);
    write_tree(&target, &[("app.exe", "v2, half moved")]);
    write_tree(&stage, &[]);
    let journal_dir = tmp.path().join("journal");
    std::fs::create_dir_all(&journal_dir).expect("j");
    let record = serde_json::json!({
        "version": 1,
        "phase": "swap",
        "target": target,
        "parked": parked_path(&target),
        "stage": stage,
        "payload": stage.join("pkg"),
        "hadOld": true,
    });
    let jp = swap::journal::swap_journal_path(&journal_dir, &target);
    std::fs::write(&jp, record.to_string()).expect("journal");
    let all = swap::recover_all(&StdFs, &journal_dir);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].0, target);
    assert_eq!(all[0].1.as_ref().ok(), Some(&Recovery::RestoredPrevious));
    assert_eq!(read(&target.join("app.exe")), "v1");
    assert_eq!(names(&apps), ["App"]);
    assert_eq!(names(&journal_dir), Vec::<String>::new());
}

#[test]
fn a_journal_from_a_newer_molt_is_not_guessed_at() {
    let tmp = TempDir::new("newer");
    let journal_dir = tmp.path().join("journal");
    std::fs::create_dir_all(&journal_dir).expect("j");
    let jp = journal_dir.join("swap-0000000000000000.json");
    std::fs::write(&jp, r#"{"version":2,"phase":"swap"}"#).expect("w");
    let all = swap::recover_all(&StdFs, &journal_dir);
    assert_eq!(all.len(), 1);
    assert!(all[0].1.is_err(), "{all:?}");
    assert!(jp.exists(), "left for a Molt that understands it");
}

/// R2 F4: `recover` (which `begin` runs before every install) used to treat a newer
/// Molt's journal as damage and delete it, while `recover_all` left it alone (D9).
#[test]
fn a_newer_molts_journal_survives_recover_begin_and_the_relocation_recovery() {
    let tmp = TempDir::new("newer-kept");
    let apps = tmp.path().join("apps");
    let journal_dir = tmp.path().join("journal");
    let target = apps.join("App");
    write_tree(&target, &[("app.exe", "v1")]);
    std::fs::create_dir_all(&journal_dir).expect("j");
    // Fields this Molt has never heard of, and a phase it doesn't know.
    let newer = r#"{"version":2,"phase":"verify","target":"/elsewhere","extra":{"x":[1]}}"#;
    let jp = swap::journal::swap_journal_path(&journal_dir, &target);
    std::fs::write(&jp, newer).expect("w");
    let still_there = |what: &str| {
        assert_eq!(
            read(&jp),
            newer,
            "{what}: the journal is left byte for byte"
        );
        assert_eq!(read(&target.join("app.exe")), "v1", "{what}");
    };

    let err = swap::recover(&StdFs, &journal_dir, &target).expect_err("not ours to recover");
    assert!(matches!(err, MoltError::Io { .. }), "{err:?}");
    still_there("recover");
    // `begin` recovers first, so a swap can't start beside a journal it can't read.
    assert!(swap::begin(&StdFs, &journal_dir, &target).is_err());
    still_there("begin");
    assert_eq!(names(&apps), ["App"], "no stage was created");
    let all = swap::recover_all(&StdFs, &journal_dir);
    assert_eq!((all.len(), all[0].1.is_err()), (1, true));
    still_there("recover_all");

    // A journal that isn't one at all is still cleared (the parked-folder rule decides).
    std::fs::write(&jp, "not json at all").expect("w");
    assert!(swap::recover(&StdFs, &journal_dir, &target).is_ok());
    assert!(!jp.exists());

    // The relocation journal is held to the same rule.
    let rp = journal_dir.join("relocate.json");
    std::fs::write(&rp, newer).expect("w");
    let err = recover_relocation(&StdFs, &journal_dir, |_| None).expect_err("newer");
    assert!(matches!(err, MoltError::Io { .. }), "{err:?}");
    assert_eq!(read(&rp), newer);
}

/// R2 F4: while a journal can't be read it may name any stage, so no `.molt-stage-*` is
/// pruned. Orphaned `.molt-old-*` folders still go, and once the journal is gone so do stages.
#[test]
fn cleanup_keeps_stages_while_a_journal_cannot_be_read() {
    let tmp = TempDir::new("cleanup-unreadable");
    let apps = tmp.path().join("apps");
    let journal = tmp.path().join("journal");
    std::fs::create_dir_all(&journal).expect("j");
    let later = SystemTime::now() + Duration::from_secs(7 * 24 * 3600);
    for (what, content) in [
        ("newer", r#"{"version":2,"anything":true}"#),
        ("damaged", r#"{"version":1,"phase":"#),
    ] {
        touch_dirs(&apps, &[".molt-stage-App-1-2-3", "App.molt-old-1-2-3"]);
        let jp = journal.join("swap-0000000000000000.json");
        std::fs::write(&jp, content).expect("w");
        let r = swap::cleanup_leftovers(&StdFs, &journal, &apps, later, CleanupPolicy::default());
        assert!(r.failed.is_empty(), "{what}: {r:?}");
        assert_eq!(names(&apps), [".molt-stage-App-1-2-3"], "{what}");
        std::fs::remove_file(&jp).expect("rm");
        let r = swap::cleanup_leftovers(&StdFs, &journal, &apps, later, CleanupPolicy::default());
        assert_eq!(r.removed.len(), 1, "{what}: {r:?}");
        assert!(names(&apps).is_empty(), "{what}");
    }
}

// ---- relocations ------------------------------------------------------------------------

fn reloc(key: &str, from: &Path, to: &Path) -> Relocation {
    Relocation {
        key: format!("owner/{key}#portable").parse().expect("key"),
        from: from.to_string_lossy().into_owned(),
        to: to.to_string_lossy().into_owned(),
    }
}

#[test]
fn relocation_moves_skips_and_notes_like_git_updater() {
    let tmp = TempDir::new("reloc");
    let c = setup_relocation(tmp.path());
    let fs = FaultFs::new(Fault::None).with_other_volume(&c.other_volume);
    let txn = relocate(&fs, &c.journal, &c.moves).expect("relocate");
    let moved: Vec<String> = txn.moved.iter().map(|m| m.key.to_string()).collect();
    assert_eq!(moved, ["owner/a#portable", "owner/b#portable"]);
    assert_eq!(
        txn.notes,
        [RelocationNote::TargetHadFiles {
            app: c.moves[2].key.clone(),
            old_copy: c.moves[2].from.clone(),
        }]
    );
    let (b_from, b_to, b_content) = &c.moving[1];
    assert!(
        b_from.exists(),
        "a cross-volume original stays until commit"
    );
    assert_eq!(snapshot(b_to).as_ref(), Some(b_content));
    let notes = txn.commit(&fs);
    assert!(notes.is_empty(), "{notes:?}");
    assert!(!b_from.exists(), "commit deletes the original");
    for (from, to, content) in &c.moving {
        assert!(!from.exists());
        assert_eq!(snapshot(to).as_ref(), Some(content));
    }
    assert_eq!(names(&c.journal), Vec::<String>::new());
}

#[test]
fn relocation_undo_puts_every_folder_back() {
    let tmp = TempDir::new("undo");
    let c = setup_relocation(tmp.path());
    let fs = FaultFs::new(Fault::None).with_other_volume(&c.other_volume);
    relocate(&fs, &c.journal, &c.moves)
        .expect("relocate")
        .undo(&fs);
    for (from, to, content) in &c.moving {
        assert_eq!(snapshot(from).as_ref(), Some(content));
        assert!(!to.exists(), "{}", to.display());
    }
    assert_eq!(names(&c.journal), Vec::<String>::new());
}

#[test]
fn a_folder_that_cannot_move_puts_back_the_ones_already_moved() {
    let tmp = TempDir::new("allornothing");
    let a = tmp.path().join("apps/a");
    let b = tmp.path().join("apps/b");
    write_tree(&a, &[("a.exe", "A")]);
    write_tree(&b, &[("b.exe", "B")]);
    let fs = FaultFs::new(Fault::None).with_locked(&b);
    let moves = [
        reloc("a", &a, &tmp.path().join("cat/a")),
        reloc("b", &b, &tmp.path().join("cat/b")),
    ];
    let err = relocate(&fs, &tmp.path().join("j"), &moves).expect_err("b is locked");
    match err {
        MoltError::RelocationFailed { app, why, .. } => {
            assert_eq!(app.to_string(), "owner/b#portable");
            assert_eq!(why, RelocationFailure::InUse);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(read(&a.join("a.exe")), "A", "a was put back");
    assert!(!tmp.path().join("cat/a").exists());
}

/// Windows would replace the file with the folder; elsewhere the rename fails by itself.
#[test]
fn a_file_where_the_folder_would_go_is_never_renamed_over() {
    let tmp = TempDir::new("occupied");
    let a = tmp.path().join("apps/a");
    let to = tmp.path().join("cat/a");
    write_tree(&a, &[("a.exe", "A")]);
    write_tree(&tmp.path().join("cat"), &[("a", "someone else's")]);
    let fs = FaultFs::new(Fault::None);
    let err = relocate(&fs, &tmp.path().join("j"), &[reloc("a", &a, &to)]).expect_err("occupied");
    assert!(
        matches!(&err, MoltError::RelocationFailed { why: RelocationFailure::Io { detail }, .. }
            if detail.contains("isn't a folder")),
        "{err:?}"
    );
    assert!(fs.ops().iter().all(|op| op.name != "rename"));
    assert_eq!(read(&to), "someone else's");
    assert_eq!(read(&a.join("a.exe")), "A");
}

#[test]
fn a_new_folder_inside_the_old_one_is_refused() {
    let tmp = TempDir::new("inside");
    let a = tmp.path().join("apps/a");
    write_tree(&a, &[("a.exe", "A")]);
    let err = relocate(
        &StdFs,
        &tmp.path().join("j"),
        &[reloc("a", &a, &a.join("sub"))],
    )
    .expect_err("inside");
    assert!(matches!(
        err,
        MoltError::RelocationFailed {
            why: RelocationFailure::InsideOld,
            ..
        }
    ));
    assert_eq!(files_of(&a), ["a.exe"]);
}

/// A crash after the moves, with the config save unknown: the saved config decides.
#[test]
fn recovery_after_the_moves_follows_the_saved_config() {
    for saved in [false, true] {
        let tmp = TempDir::new("applied");
        let c = setup_relocation(tmp.path());
        let fs = FaultFs::new(Fault::None).with_other_volume(&c.other_volume);
        let txn = relocate(&fs, &c.journal, &c.moves).expect("relocate");
        std::mem::forget(txn); // the process died here
        let r = recover_relocation(&StdFs, &c.journal, |key| {
            let m = c.moves.iter().find(|m| &m.key == key)?;
            Some(PathBuf::from(if saved { &m.to } else { &m.from }))
        })
        .expect("recover");
        for (from, to, content) in &c.moving {
            let (here, gone) = if saved { (to, from) } else { (from, to) };
            assert_eq!(snapshot(here).as_ref(), Some(content), "saved={saved}");
            assert!(!gone.exists(), "saved={saved}: {}", gone.display());
        }
        let want = if saved {
            RelocationRecovery::Completed { notes: vec![] }
        } else {
            RelocationRecovery::RolledBack
        };
        assert_eq!(r, want);
        assert!(
            relocate(&StdFs, &c.journal, &[]).is_ok(),
            "the journal is gone"
        );
    }
}

#[test]
fn a_new_relocation_waits_for_recovery_of_the_last() {
    let tmp = TempDir::new("pending");
    let c = setup_relocation(tmp.path());
    let fs = FaultFs::new(Fault::None).with_other_volume(&c.other_volume);
    std::mem::forget(relocate(&fs, &c.journal, &c.moves).expect("relocate"));
    assert!(matches!(
        relocate(&StdFs, &c.journal, &[]),
        Err(MoltError::Internal { .. })
    ));
}

// ---- cleanup ----------------------------------------------------------------------------

fn touch_dirs(dir: &Path, names: &[&str]) {
    for n in names {
        std::fs::create_dir_all(dir.join(n).join("inner")).expect("dir");
    }
}

#[test]
fn prune_keeps_the_newest_k_within_the_age_limit() {
    let tmp = TempDir::new("prune");
    let dir = tmp.path();
    for i in 0..5 {
        std::fs::write(dir.join(format!("config.json.{i}.bak")), "x").expect("bak");
    }
    std::fs::write(dir.join("config.json"), "{}").expect("cfg");
    // Ages come from mtime: the clock is pinned relative to it, not read from the host.
    let newest = (0..5)
        .map(|i| {
            StdFs
                .modified(&dir.join(format!("config.json.{i}.bak")))
                .expect("m")
        })
        .max()
        .expect("max");
    let policy = CleanupPolicy {
        max_age: Duration::from_secs(3600),
        keep_last: 2,
    };
    let r = swap::prune(&StdFs, dir, |n| n.ends_with(".bak"), newest, policy);
    assert_eq!(r.removed.len(), 3, "{r:?}");
    assert!(r.failed.is_empty());
    let left = names(dir);
    assert_eq!(left.len(), 3, "{left:?}");
    assert!(left.contains(&"config.json".to_string()));

    // A day later every one of them is past the age limit.
    let later = newest + Duration::from_secs(2 * 3600);
    let r = swap::prune(&StdFs, dir, |n| n.ends_with(".bak"), later, policy);
    assert_eq!(r.removed.len(), 2);
    assert_eq!(names(dir), ["config.json"]);
}

#[test]
fn cleanup_spares_live_journals_and_the_parked_copy_recovery_needs() {
    let tmp = TempDir::new("cleanup");
    let apps = tmp.path().join("apps");
    let journal = tmp.path().join("journal");
    touch_dirs(
        &apps,
        &[
            "App",
            "App.molt-old-1-2-3",     // an orphan from a failed delete
            ".molt-stage-Gone-1-2-3", // a stage whose removal failed
            "Other.molt-old",         // recovery's (no "Other"): never pruned
            ".git-updater-stage-x",   // not Molt's
        ],
    );
    // A swap in flight: its stage is live.
    let staged = swap::begin(&StdFs, &journal, &apps.join("Busy")).expect("begin");
    let live_stage = staged.stage().to_path_buf();
    let r = swap::cleanup_leftovers(
        &StdFs,
        &journal,
        &apps,
        SystemTime::now() + Duration::from_secs(7 * 24 * 3600),
        CleanupPolicy::default(),
    );
    assert!(r.failed.is_empty(), "{r:?}");
    assert_eq!(r.removed.len(), 2, "{r:?}");
    assert!(live_stage.exists(), "a live stage is never pruned");
    let mut want = vec![
        ".git-updater-stage-x".to_string(),
        live_stage
            .file_name()
            .expect("n")
            .to_string_lossy()
            .into_owned(),
        "App".into(),
        "Other.molt-old".into(),
    ];
    want.sort();
    assert_eq!(names(&apps), want);
    staged.abort(&StdFs).expect("abort");
}

// ---- D8-F17: failures that git-updater skipped silently ------------------------------------

/// A user file that can't be carried over aborts the update before the swap, with the
/// old version live and the file named (git-updater skipped it; once the parked copy is
/// pruned it would be lost).
#[test]
fn a_carry_over_copy_failure_aborts_the_update_and_names_the_file() {
    for op in ["copy_tree", "create_dir_all"] {
        let tmp = TempDir::new("carryfail");
        let c = setup_swap(tmp.path(), false);
        let fs = CarryFail { op, collide: false };
        let err = run_swap(&fs, &c, Ending::Commit).expect_err("aborted");
        match &err {
            MoltError::Io { path, .. } => assert!(
                path.ends_with("user.cfg"),
                "{op}: the error names the file: {err:?}"
            ),
            other => panic!("{op}: {other:?}"),
        }
        assert_eq!(snapshot(&c.target), c.old, "{op}: the old version is live");
        assert_eq!(names(c.target.parent().expect("apps")), ["App"], "{op}");
        assert_eq!(names(&c.journal), Vec::<String>::new(), "{op}");
    }
}

/// Fails `op` when it targets the stage copy of `settings/user.cfg` (the stage's name is
/// unique, so the path is matched by shape).
struct CarryFail {
    op: &'static str,
    /// Before the copy, put a shipped file at the destination: what a case-insensitive file
    /// system does when the user's `user.cfg` folds onto a shipped `User.cfg`.
    collide: bool,
}

impl CarryFail {
    fn hit(&self, op: &str, path: &Path) -> std::io::Result<()> {
        let rel_file = "settings/user.cfg";
        let p = path.to_string_lossy().replace('\\', "/");
        let is_stage = p.contains("/.molt-stage-");
        let hit = match op {
            "copy_tree" => is_stage && p.ends_with(rel_file),
            "create_dir_all" => is_stage && p.ends_with("/settings"),
            _ => false,
        };
        if op == self.op && hit {
            Err(std::io::Error::from(std::io::ErrorKind::StorageFull))
        } else {
            Ok(())
        }
    }
}

impl FsOps for CarryFail {
    fn exists(&self, p: &Path) -> bool {
        StdFs.exists(p)
    }
    fn is_dir(&self, p: &Path) -> bool {
        StdFs.is_dir(p)
    }
    fn read_dir(&self, p: &Path) -> std::io::Result<Vec<String>> {
        StdFs.read_dir(p)
    }
    fn create_dir_all(&self, p: &Path) -> std::io::Result<()> {
        self.hit("create_dir_all", p)?;
        StdFs.create_dir_all(p)
    }
    fn rename(&self, a: &Path, b: &Path) -> std::io::Result<()> {
        StdFs.rename(a, b)
    }
    fn remove_dir_all(&self, p: &Path) -> std::io::Result<()> {
        StdFs.remove_dir_all(p)
    }
    fn remove_dir(&self, p: &Path) -> std::io::Result<()> {
        StdFs.remove_dir(p)
    }
    fn copy_file(&self, a: &Path, b: &Path) -> std::io::Result<()> {
        StdFs.copy_file(a, b)
    }
    fn copy_tree(&self, a: &Path, b: &Path) -> std::io::Result<()> {
        self.hit("copy_tree", b)?;
        if self.collide
            && b.to_string_lossy()
                .replace('\\', "/")
                .ends_with("settings/user.cfg")
        {
            std::fs::write(b, "shipped").expect("shipped file");
        }
        StdFs.copy_tree(a, b)
    }
    fn walk(&self, p: &Path) -> std::io::Result<Vec<String>> {
        StdFs.walk(p)
    }
    fn make_temp_dir(&self, p: &Path, prefix: &str) -> std::io::Result<PathBuf> {
        StdFs.make_temp_dir(p, prefix)
    }
    fn create_dir(&self, p: &Path) -> std::io::Result<()> {
        StdFs.create_dir(p)
    }
    fn remove_file(&self, p: &Path) -> std::io::Result<()> {
        StdFs.remove_file(p)
    }
    fn read_file(&self, p: &Path) -> std::io::Result<Vec<u8>> {
        StdFs.read_file(p)
    }
    fn write_atomic(&self, p: &Path, b: &[u8]) -> std::io::Result<()> {
        StdFs.write_atomic(p, b)
    }
    fn modified(&self, p: &Path) -> std::io::Result<SystemTime> {
        StdFs.modified(p)
    }
    fn sync_file(&self, p: &Path) -> std::io::Result<()> {
        StdFs.sync_file(p)
    }
}

/// A source folder that is there but can't be listed fails the whole relocation; folders
/// already moved go back (git-updater treated it as "not installed" and saved a config
/// pointing at an empty folder).
#[test]
fn an_unreadable_relocation_source_fails_the_whole_relocation() {
    let tmp = TempDir::new("unreadable");
    let c = setup_relocation(tmp.path());
    let (b_from, _, _) = &c.moving[1];
    let fs = FaultFs::new(Fault::None)
        .with_other_volume(&c.other_volume)
        .with_error_on("read_dir", b_from);
    let err = relocate(&fs, &c.journal, &c.moves).expect_err("unreadable source");
    match err {
        MoltError::RelocationFailed { app, why, .. } => {
            assert_eq!(app, c.moves[1].key);
            assert_eq!(
                why,
                RelocationFailure::InUse,
                "PermissionDenied reads as in use"
            );
        }
        other => panic!("{other:?}"),
    }
    for (from, to, content) in &c.moving {
        assert_eq!(
            snapshot(from).as_ref(),
            Some(content),
            "{} put back",
            from.display()
        );
        assert!(
            snapshot(to).is_none_or(|s| s.is_empty()),
            "{}",
            to.display()
        );
    }
    assert_eq!(names(&c.journal), Vec::<String>::new());
}

// ---- R2 additions --------------------------------------------------------------------------

/// D8-F17 (R2 F3): a user symlink is carried over as a link. A dangling one, or one to a
/// folder, used to fail the copy and abort the update on every retry.
#[cfg(unix)]
#[test]
fn user_symlinks_are_carried_over_as_links_and_never_block_the_update() {
    let tmp = TempDir::new("carrylinks");
    let dest = tmp.path().join("app");
    write_tree(
        &dest,
        &[
            ("app.exe", "v1"),
            ("notes.txt", "mine"),
            ("docs/readme.md", "in a folder"),
        ],
    );
    for (name, target) in [
        ("dangling", "/nowhere/at/all"),
        ("to-folder", "docs"),
        ("to-file", "notes.txt"),
    ] {
        std::os::unix::fs::symlink(target, dest.join(name)).expect("symlink");
    }
    swap_with(
        &dest,
        &tmp.path().join("journal"),
        &[("app.exe", "v2")],
        &["app.exe"],
        true,
    );
    assert_eq!(read(&dest.join("app.exe")), "v2");
    assert_eq!(read(&dest.join("notes.txt")), "mine");
    for (name, target) in [
        ("dangling", "/nowhere/at/all"),
        ("to-folder", "docs"),
        ("to-file", "notes.txt"),
    ] {
        let link = dest.join(name);
        assert!(
            std::fs::symlink_metadata(&link)
                .expect("carried")
                .file_type()
                .is_symlink(),
            "{name} is still a link"
        );
        assert_eq!(
            std::fs::read_link(&link).expect("target"),
            Path::new(target)
        );
    }
    // The folder the link points at came across as a folder, not twice.
    assert_eq!(read(&dest.join("docs/readme.md")), "in a folder");
    assert_eq!(read(&dest.join("to-folder/readme.md")), "in a folder");
}

/// A user file whose name a case-insensitive file system folds onto a shipped file: the
/// user's copy still wins, as before the carry-over used `copy_tree` (which won't overwrite).
#[test]
fn a_carried_file_that_lands_on_a_shipped_name_replaces_it() {
    let tmp = TempDir::new("carrycollide");
    let c = setup_swap(tmp.path(), false);
    let fs = CarryFail {
        op: "",
        collide: true,
    };
    run_swap(&fs, &c, Ending::Commit).expect("the update succeeds");
    assert_eq!(read(&c.target.join("settings/user.cfg")), "my settings");
    assert_eq!(read(&c.target.join("app.exe")), "v2");
}

/// D8-F17 (R2 F11): every carried-over file is flushed to disk before the swap is
/// journaled, so deleting the old copy at commit can't lose it to a power cut.
#[test]
fn carried_files_are_synced_before_the_swap_is_journaled() {
    let tmp = TempDir::new("carrysync");
    let c = setup_swap(tmp.path(), false);
    let fs = FaultFs::new(Fault::None);
    run_swap(&fs, &c, Ending::Commit).expect("swap");
    let ops = fs.ops();
    let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let first_copy = ops
        .iter()
        .position(|o| o.name == "copy_tree")
        .expect("carry-over copies");
    let swap_journal = first_copy
        + ops[first_copy..]
            .iter()
            .position(|o| o.name == "write_atomic")
            .expect("the swap is journaled");
    for rel in common::scenario::CARRIED {
        let at = ops
            .iter()
            .position(|o| o.name == "sync_file" && slash(&o.path).ends_with(rel))
            .unwrap_or_else(|| panic!("{rel} was never synced: {ops:?}"));
        assert!(
            (first_copy..swap_journal).contains(&at),
            "{rel} is synced after its copy and before the journal write"
        );
    }
}

/// `copy_tree` (cross-volume moves) never overwrites: a file or folder already at the
/// destination is an error and is left as it was.
#[test]
fn copy_tree_refuses_to_overwrite_a_file_or_a_folder() {
    let tmp = TempDir::new("copytree");
    let from = tmp.path().join("from");
    write_tree(&from, &[("a.txt", "new"), ("sub/b.txt", "new")]);

    let file_there = tmp.path().join("file-there.txt");
    std::fs::write(&file_there, "mine").expect("w");
    let e = StdFs
        .copy_tree(&from.join("a.txt"), &file_there)
        .expect_err("a file is in the way");
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(read(&file_there), "mine");

    let dir_there = tmp.path().join("dir-there");
    write_tree(&dir_there, &[("a.txt", "mine")]);
    let e = StdFs
        .copy_tree(&from, &dir_there)
        .expect_err("a folder is in the way");
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(read(&dir_there.join("a.txt")), "mine");

    let fresh = tmp.path().join("fresh");
    StdFs.copy_tree(&from, &fresh).expect("copy");
    assert_eq!(read(&fresh.join("sub/b.txt")), "new");
}

/// A committing relocation whose last state write failed (still `moving`) with both folders
/// present was a finished cross-volume copy: its original is deleted, the copy kept.
#[test]
fn a_committing_move_still_marked_moving_with_both_folders_is_a_copy() {
    let tmp = TempDir::new("commitmoving");
    let from = tmp.path().join("a").join("App");
    let to = tmp.path().join("b").join("App");
    write_tree(&from, &[("app.exe", "v1")]);
    write_tree(&to, &[("app.exe", "v1")]);
    let journal_dir = tmp.path().join("journal");
    std::fs::create_dir_all(&journal_dir).expect("j");
    let record = serde_json::json!({
        "version": 1,
        "phase": "committing",
        "moves": [{
            "key": "owner/app#portable",
            "from": from,
            "to": to,
            "toExisted": false,
            "state": "moving",
        }],
    });
    std::fs::write(
        swap::journal::relocate_journal_path(&journal_dir),
        record.to_string(),
    )
    .expect("journal");
    let r = recover_relocation(&StdFs, &journal_dir, |_| None).expect("recover");
    assert_eq!(r, RelocationRecovery::Completed { notes: vec![] });
    assert!(!from.exists(), "the original of the copy is deleted");
    assert_eq!(read(&to.join("app.exe")), "v1");
    assert_eq!(names(&journal_dir), Vec::<String>::new());
}

/// A swap journal that doesn't parse (outside damage: every write is atomic) is dropped,
/// and git-updater's parked-folder rule still puts the old version back.
#[test]
fn a_garbled_swap_journal_falls_back_to_the_parked_folder_rule() {
    let tmp = TempDir::new("garbled");
    let apps = tmp.path().join("apps");
    let target = apps.join("App");
    write_tree(&parked_path(&target), &[("app.exe", "v1")]);
    let journal_dir = tmp.path().join("journal");
    std::fs::create_dir_all(&journal_dir).expect("j");
    let jp = swap::journal::swap_journal_path(&journal_dir, &target);
    std::fs::write(&jp, "{ not json").expect("w");
    let r = swap::recover(&StdFs, &journal_dir, &target).expect("recover");
    assert_eq!(r, Recovery::RestoredPrevious);
    assert_eq!(read(&target.join("app.exe")), "v1");
    assert_eq!(names(&apps), ["App"]);
    assert!(!jp.exists());
}
