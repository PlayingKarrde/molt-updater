//! The pure half of git-updater's `src/detect.js`: what an inventory and a process list
//! say about one tracked app.
//!
//! The matching rules themselves (`name_matches`, `proc_matches`, `token_runs`,
//! `best_match`) live in `molt_core::inventory` so `molt-catalog` and the engine share them.
//! These functions are the thin layer above them that `installedVersion`, `installedFlavor`,
//! `launchTarget` and `isRunning` were in JavaScript. Fetching the inventory or the process
//! list is IO, so it stays with the [`Platform`](crate::Platform) implementations; the
//! `os` is always the host's, passed in (D8-F4).

use molt_core::host::{Flavor, Os};
use molt_core::inventory::{
    InventoryRecord, LaunchTarget, ProcessRecord, best_match, proc_matches, token_runs,
};

/// The highest-versioned match's version: what the app reports as "Current". `None` when
/// nothing matches.
pub fn installed_version<'a>(
    records: &'a [InventoryRecord],
    needle: &str,
    os: Os,
) -> Option<&'a str> {
    best_match(records, needle, os).map(|r| r.version.as_str())
}

/// How the highest-versioned match is installed, so an update picks the same package
/// format. `None` when nothing matches, or the match has no flavour.
pub fn installed_flavor(records: &[InventoryRecord], needle: &str, os: Os) -> Option<Flavor> {
    best_match(records, needle, os).and_then(|r| r.flavor)
}

/// What "Open App" can do with an installed app, from its inventory row alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchLookup<'a> {
    /// Nothing in the inventory matches.
    NotInstalled,
    /// The row itself says where to launch from (a Windows `DisplayIcon` exe, a macOS
    /// `.app`, an `InstallLocation`).
    Known(LaunchTarget),
    /// The row has neither: Linux package managers list packages, not programs. The caller
    /// asks `Platform::launch_target_for` about this record, and treats "nothing found" as
    /// a target with no path and no location.
    NeedsLookup(&'a InventoryRecord),
}

/// Where to launch the highest-versioned match from. An empty `path` or `location` counts
/// as missing.
pub fn launch_lookup<'a>(records: &'a [InventoryRecord], needle: &str, os: Os) -> LaunchLookup<'a> {
    let Some(best) = best_match(records, needle, os) else {
        return LaunchLookup::NotInstalled;
    };
    let non_empty = |s: &Option<String>| s.clone().filter(|s| !s.is_empty());
    let (path, location) = (non_empty(&best.path), non_empty(&best.location));
    if path.is_some() || location.is_some() {
        LaunchLookup::Known(LaunchTarget { path, location })
    } else {
        LaunchLookup::NeedsLookup(best)
    }
}

/// The running processes whose name looks like `needle`.
///
/// A needle that normalises to fewer than three characters matches nothing: a process list
/// is full of two-letter names.
pub fn matching_processes<'a>(
    processes: &'a [ProcessRecord],
    needle: &str,
    os: Os,
) -> Vec<&'a ProcessRecord> {
    // The longest token run is the whole normalised name.
    let normalised_len = token_runs(needle)
        .iter()
        .map(String::len)
        .max()
        .unwrap_or(0);
    if normalised_len < 3 {
        return Vec::new();
    }
    processes
        .iter()
        .filter(|p| proc_matches(&p.name, needle, os))
        .collect()
}

/// Is a process whose name looks like `needle` running? (git-updater `isRunning`.)
pub fn is_running(processes: &[ProcessRecord], needle: &str, os: Os) -> bool {
    !matching_processes(processes, needle, os).is_empty()
}
