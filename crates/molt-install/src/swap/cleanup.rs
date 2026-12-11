//! Bounded cleanup of leftovers, so they can't pile up (git-updater kept every config
//! `.bak` forever: 33 were found on one machine).
//!
//! [`prune`] is generic (molt-store can point it at config backups); [`cleanup_leftovers`]
//! applies it to what a swap can leave beside an app folder: stage folders whose removal
//! failed, and parked old versions renamed aside because they couldn't be deleted.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::journal::{self, Read, SwapRecord};
use crate::fs::FsOps;
use crate::{OLD_SUFFIX, STAGE_PREFIX};

/// An entry is removed when it is older than `max_age`, or when `keep_last` newer ones
/// exist. Whichever comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CleanupPolicy {
    pub max_age: Duration,
    pub keep_last: usize,
}

impl Default for CleanupPolicy {
    /// A day, and at most two kept.
    fn default() -> Self {
        CleanupPolicy {
            max_age: Duration::from_secs(24 * 60 * 60),
            keep_last: 2,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PruneReport {
    pub removed: Vec<PathBuf>,
    /// Entries that should have gone but couldn't be removed, with why.
    pub failed: Vec<(PathBuf, String)>,
}

/// Removes the entries of `dir` that `is_candidate(name)` accepts and `policy` expires,
/// newest kept first. Entries whose age can't be read are left alone. A missing `dir` is
/// nothing to do.
pub fn prune<F: FsOps>(
    fs: &F,
    dir: &Path,
    is_candidate: impl Fn(&str) -> bool,
    now: SystemTime,
    policy: CleanupPolicy,
) -> PruneReport {
    let mut report = PruneReport::default();
    let Ok(names) = fs.read_dir(dir) else {
        return report;
    };
    let mut aged: Vec<(SystemTime, String)> = names
        .into_iter()
        .filter(|n| is_candidate(n))
        .filter_map(|n| fs.modified(&dir.join(&n)).ok().map(|t| (t, n)))
        .collect();
    // Newest first; the name breaks ties so the order never depends on read_dir's.
    aged.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (i, (mtime, name)) in aged.into_iter().enumerate() {
        let age = now.duration_since(mtime).unwrap_or(Duration::ZERO);
        if i < policy.keep_last && age <= policy.max_age {
            continue;
        }
        let path = dir.join(&name);
        let r = if fs.is_dir(&path) {
            fs.remove_dir_all(&path)
        } else {
            fs.remove_file(&path)
        };
        match r {
            Ok(()) => report.removed.push(path),
            Err(e) => report.failed.push((path, e.to_string())),
        }
    }
    report
}

/// Every path a live swap journal in `journal_dir` refers to: never pruned.
fn live_paths<F: FsOps>(fs: &F, journal_dir: &Path) -> HashSet<PathBuf> {
    let mut live = HashSet::new();
    for name in fs.read_dir(journal_dir).unwrap_or_default() {
        if !name.starts_with(journal::SWAP_PREFIX) {
            continue;
        }
        if let Read::Found(r) = journal::read::<F, SwapRecord>(fs, &journal_dir.join(name)) {
            live.insert(r.stage);
            live.insert(r.parked);
            live.insert(r.target);
        }
    }
    live
}

/// Prunes swap leftovers in `parent` (a folder that holds portable apps): `.molt-stage-*`
/// folders and `<app>.molt-old-*` folders, except anything a live journal names. Run at
/// startup, after recovery. `<app>.molt-old` itself is recovery's, never pruned: without
/// `<app>` it is the only copy of the app.
pub fn cleanup_leftovers<F: FsOps>(
    fs: &F,
    journal_dir: &Path,
    parent: &Path,
    now: SystemTime,
    policy: CleanupPolicy,
) -> PruneReport {
    let live = live_paths(fs, journal_dir);
    let orphan_marker = format!("{OLD_SUFFIX}-");
    prune(
        fs,
        parent,
        |name| {
            (name.starts_with(STAGE_PREFIX) || name.contains(&orphan_marker))
                && !live.contains(&parent.join(name))
        },
        now,
        policy,
    )
}
