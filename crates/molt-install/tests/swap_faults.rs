//! The done criterion for O3: a failure or a crash injected at every filesystem operation
//! of a swap and of a relocation, then recovery, leaves every app folder byte-identical to
//! its old tree or its new tree (never a mix, never missing) and no journal behind.

mod common;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use common::scenario::{
    CARRIED, Ending, RelocCase, SwapCase, config_saved, run_relocation, run_swap, setup_relocation,
    setup_swap,
};
use common::{Fault, FaultFs, Op, TempDir, names, run_until_crash, snapshot};
use molt_install::fs::StdFs;
use molt_install::swap::{self, CleanupPolicy, RelocationRecovery};

fn faults_for(i: usize, op: &Op) -> Vec<Fault> {
    let mut f = vec![Fault::CrashAt(i), Fault::TornAt(i)];
    if !op.infallible {
        f.push(Fault::ErrorAt(i));
    }
    f
}

#[derive(Debug, Default)]
struct Tally {
    runs: usize,
    old: usize,
    new: usize,
}

/// A carry-over copy that fails is skipped, as in git-updater: the new version without
/// that one user file (and its folder) is then the expected result.
fn carried_file_hit(c: &SwapCase, fault: Fault, ops: &[Op]) -> Option<(&'static str, bool)> {
    let Fault::ErrorAt(i) = fault else {
        return None;
    };
    let op = &ops[i];
    if !matches!(op.name, "copy_file" | "create_dir_all") {
        return None;
    }
    let rel = op.path.to_string_lossy().replace('\\', "/");
    CARRIED
        .iter()
        .copied()
        .find(|f| {
            let top = f.split('/').next().expect("top");
            rel.contains(&format!("/{top}")) && !rel.starts_with(&*c.target.to_string_lossy())
        })
        .map(|f| (f, op.name == "copy_file"))
}

fn check_swap(c: &SwapCase, label: &str, fault: Fault, ops: &[Op], ending: Ending, t: &mut Tally) {
    let got = snapshot(&c.target);
    let is_old = got == c.old;
    let is_new = got.as_ref() == Some(&c.new);
    let is_new_minus = carried_file_hit(c, fault, ops).is_some_and(|(f, copy)| {
        let mut want = c.new.clone();
        if copy {
            // The folder was made; the copy into it failed.
            want.remove(f);
        } else {
            let top = f.split('/').next().expect("top");
            want.retain(|k, _| k != top && !k.starts_with(&format!("{top}/")));
        }
        got.as_ref() == Some(&want)
    });
    assert!(
        is_old || is_new || is_new_minus,
        "{label}: the target is neither the old nor the new version: {got:#?}"
    );
    if ending == Ending::Rollback {
        assert!(
            is_old,
            "{label}: a rolled-back swap must end on the old version"
        );
    }
    if is_old {
        t.old += 1;
    } else {
        t.new += 1;
    }
    t.runs += 1;

    // Nothing left beside the app once the bounded cleanup has run (an error while
    // removing the stage or the parked copy leaves an orphan for it, by design).
    let apps = c.target.parent().expect("apps");
    let report = swap::cleanup_leftovers(
        &StdFs,
        &c.journal,
        apps,
        SystemTime::now(),
        CleanupPolicy {
            keep_last: 0,
            ..CleanupPolicy::default()
        },
    );
    assert!(report.failed.is_empty(), "{label}: {report:?}");
    if !matches!(fault, Fault::ErrorAt(_)) {
        assert!(
            report.removed.is_empty(),
            "{label}: a crash left orphans: {report:?}"
        );
    }
    let want: Vec<String> = if got.is_some() {
        vec!["App".into()]
    } else {
        vec![]
    };
    assert_eq!(names(apps), want, "{label}: leftovers beside the app");
    assert_eq!(
        names(&c.journal),
        Vec::<String>::new(),
        "{label}: journal not cleared"
    );
}

/// Recovery as the next start runs it: every journal, then the target itself.
fn recover_swap(c: &SwapCase, label: &str) {
    for (target, r) in swap::recover_all(&StdFs, &c.journal) {
        assert!(r.is_ok(), "{label}: recovering {}: {r:?}", target.display());
    }
    let again = swap::recover(&StdFs, &c.journal, &c.target);
    assert_eq!(
        again.ok(),
        Some(molt_install::Recovery::Clean),
        "{label}: recovery is idempotent"
    );
}

fn dry_run_swap(fresh: bool, ending: Ending) -> Vec<Op> {
    let dir = TempDir::new("dry");
    let c = setup_swap(dir.path(), fresh);
    let fs = FaultFs::new(Fault::None);
    run_swap(&fs, &c, ending).expect("a swap with no faults succeeds");
    let want = match ending {
        Ending::Commit => Some(c.new.clone()),
        Ending::Rollback => c.old.clone(),
    };
    assert_eq!(snapshot(&c.target), want, "dry run");
    let ops = fs.ops();
    if std::env::var_os("MOLT_O3_SHOW_OPS").is_some() {
        for (i, o) in ops.iter().enumerate() {
            eprintln!("{i:3} {:<15} {}", o.name, o.path.display());
        }
    }
    assert!(ops.len() >= 15, "suspiciously few operations: {ops:#?}");
    ops
}

fn every_swap_fault(fresh: bool, ending: Ending) -> Tally {
    let ops = dry_run_swap(fresh, ending);
    let mut t = Tally::default();
    for (i, op) in ops.iter().enumerate() {
        for fault in faults_for(i, op) {
            let label = format!("{fault:?} ({} {})", op.name, op.path.display());
            let dir = TempDir::new("swap");
            let c = setup_swap(dir.path(), fresh);
            let fs = FaultFs::new(fault);
            let r = run_until_crash(|| run_swap(&fs, &c, ending));
            match fault {
                Fault::CrashAt(_) | Fault::TornAt(_) => {
                    assert!(r.is_none(), "{label}: the crash didn't fire");
                }
                _ => assert!(fs.ops().len() > i, "{label}: never reached"),
            }
            // The faulted operation as this run saw it (directory listing order, and so
            // the order of carry-over copies, can differ between runs).
            let run_ops = fs.ops();
            let label = format!(
                "{fault:?} ({} {})",
                run_ops[i].name,
                run_ops[i].path.display()
            );
            recover_swap(&c, &label);
            check_swap(&c, &label, fault, &run_ops, ending, &mut t);
        }
    }
    t
}

#[test]
fn update_survives_a_fault_at_every_operation() {
    let t = every_swap_fault(false, Ending::Commit);
    eprintln!("update: {t:?}");
    assert!(t.runs > 40, "{t:?}");
    assert!(t.old > 0 && t.new > 0, "both outcomes must occur: {t:?}");
}

#[test]
fn fresh_install_survives_a_fault_at_every_operation() {
    let t = every_swap_fault(true, Ending::Commit);
    eprintln!("fresh install: {t:?}");
    assert!(t.old > 0 && t.new > 0, "both outcomes must occur: {t:?}");
}

#[test]
fn rollback_survives_a_fault_at_every_operation() {
    let t = every_swap_fault(false, Ending::Rollback);
    eprintln!("rollback: {t:?}");
    assert_eq!(t.new, 0, "{t:?}");
}

/// A crash during recovery is recovered by the next start.
#[test]
fn recovery_survives_a_crash_at_every_operation() {
    let ops = dry_run_swap(false, Ending::Commit);
    let mut runs = 0;
    for i in 0..ops.len() {
        // Measure this crash point's recovery.
        let rec_ops = {
            let dir = TempDir::new("rec-dry");
            let c = setup_swap(dir.path(), false);
            let fs = FaultFs::new(Fault::CrashAt(i));
            run_until_crash(|| run_swap(&fs, &c, Ending::Commit));
            let rfs = FaultFs::new(Fault::None);
            for (_, r) in swap::recover_all(&rfs, &c.journal) {
                r.expect("recovery");
            }
            rfs.ops()
        };
        for j in 0..rec_ops.len() {
            for rfault in [Fault::CrashAt(j), Fault::TornAt(j)] {
                let label = format!("crash at {i}, then {rfault:?} in recovery");
                let dir = TempDir::new("rec");
                let c = setup_swap(dir.path(), false);
                let fs = FaultFs::new(Fault::CrashAt(i));
                run_until_crash(|| run_swap(&fs, &c, Ending::Commit));
                let rfs = FaultFs::new(rfault);
                run_until_crash(|| swap::recover_all(&rfs, &c.journal));
                recover_swap(&c, &label);
                check_swap(
                    &c,
                    &label,
                    Fault::CrashAt(i),
                    &ops,
                    Ending::Commit,
                    &mut Tally::default(),
                );
                runs += 1;
            }
        }
    }
    eprintln!("recovery crash points: {runs}");
    assert!(runs > 20, "only {runs} recovery crash points");
}

// ---- relocation -------------------------------------------------------------------------

fn recover_reloc(c: &RelocCase, label: &str) -> RelocationRecovery {
    let saved = config_saved(c);
    let r = swap::recover_relocation(&StdFs, &c.journal, |key| {
        let m = c.moves.iter().find(|m| &m.key == key)?;
        Some(PathBuf::from(if saved { &m.to } else { &m.from }))
    });
    let r = r.unwrap_or_else(|e| panic!("{label}: recovery failed: {e}"));
    let again = swap::recover_relocation(&StdFs, &c.journal, |_| None);
    assert_eq!(
        again.ok(),
        Some(RelocationRecovery::Clean),
        "{label}: idempotent"
    );
    r
}

fn empty_or_missing(p: &Path) -> bool {
    snapshot(p).is_none_or(|s| s.is_empty())
}

/// Every app is where the saved config says, whole.
fn check_reloc(c: &RelocCase, label: &str, fault: Fault, ops: &[Op]) -> bool {
    let saved = config_saved(c);
    for (from, to, content) in &c.moving {
        // git-updater's `dirHasFiles` treats an unreadable folder as "not installed yet":
        // the move is skipped and the folder stays where it was (reproduced, reported).
        let unreadable = matches!(fault, Fault::ErrorAt(i)
            if ops[i].name == "read_dir" && ops[i].path == *from);
        if unreadable {
            assert_eq!(
                snapshot(from).as_ref(),
                Some(content),
                "{label}: {} changed",
                from.display()
            );
            assert!(empty_or_missing(to), "{label}: {} touched", to.display());
            continue;
        }
        if saved {
            assert_eq!(
                snapshot(to).as_ref(),
                Some(content),
                "{label}: {} incomplete",
                to.display()
            );
            // Deleting a copy's original can fail; that is a note, and the original whole.
            let delete_failed = matches!(fault, Fault::ErrorAt(i)
                if ops[i].name == "remove_dir_all" && ops[i].path == *from);
            if delete_failed {
                assert_eq!(snapshot(from).as_ref(), Some(content), "{label}");
            } else {
                assert!(!from.exists(), "{label}: {} still there", from.display());
            }
        } else {
            assert_eq!(
                snapshot(from).as_ref(),
                Some(content),
                "{label}: {} not restored",
                from.display()
            );
            assert!(
                empty_or_missing(to),
                "{label}: {} left behind",
                to.display()
            );
        }
    }
    for (dir, content) in &c.untouched {
        assert_eq!(
            snapshot(dir).as_ref(),
            Some(content),
            "{label}: {} changed",
            dir.display()
        );
    }
    assert_eq!(
        names(&c.journal),
        Vec::<String>::new(),
        "{label}: journal not cleared"
    );
    saved
}

#[test]
fn relocation_survives_a_fault_at_every_operation() {
    let ops = {
        let dir = TempDir::new("rdry");
        let c = setup_relocation(dir.path());
        let fs = FaultFs::new(Fault::None).with_other_volume(&c.other_volume);
        run_relocation(&fs, &c).expect("no faults");
        assert!(check_reloc(&c, "dry run", Fault::None, &[]));
        fs.ops()
    };
    assert!(
        ops.iter().any(|o| o.name == "copy_tree"),
        "the cross-volume copy must be exercised"
    );
    let (mut old, mut new) = (0, 0);
    for (i, op) in ops.iter().enumerate() {
        for fault in faults_for(i, op) {
            let label = format!("{fault:?} ({} {})", op.name, op.path.display());
            let dir = TempDir::new("reloc");
            let c = setup_relocation(dir.path());
            let fs = FaultFs::new(fault).with_other_volume(&c.other_volume);
            let r = run_until_crash(|| run_relocation(&fs, &c));
            if matches!(fault, Fault::CrashAt(_) | Fault::TornAt(_)) {
                assert!(r.is_none(), "{label}: the crash didn't fire");
            }
            let run_ops = fs.ops();
            let label = format!(
                "{fault:?} ({} {})",
                run_ops[i].name,
                run_ops[i].path.display()
            );
            recover_reloc(&c, &label);
            if check_reloc(&c, &label, fault, &run_ops) {
                new += 1;
            } else {
                old += 1;
            }
        }
    }
    eprintln!("relocation: {} ops, old {old}, new {new}", ops.len());
    assert!(
        old > 0 && new > 0,
        "both outcomes must occur: old {old}, new {new}"
    );
}
