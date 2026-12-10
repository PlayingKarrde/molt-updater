//! What the OS says is installed and running, and how names are matched against it.
//!
//! The records are produced by `molt-platform`'s pure parsers; the matching is pure and
//! lives here so `molt-catalog` and the engine share it. git-updater: `nameMatches`,
//! `tokenRuns`, `procMatches`, `installedVersion`, `installedFlavor` in `src/detect.js`.
//! Bodies land in WP-S4.

// Signatures are the O1 contract; bodies are `todo!()` until their work package lands.
// Remove this allow with the last `todo!()` in this module.
#![allow(unused_variables)]

use serde::{Deserialize, Serialize};

use crate::host::{Flavor, Os};

/// One installed app from the inventory (uninstall registry, `.app` bundles, dpkg/rpm/
/// flatpak/snap). Records without a name and version are dropped by the parsers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InventoryRecord {
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flavor: Option<Flavor>,
    /// A launchable program (Windows DisplayIcon exe, macOS `.app`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Install directory (Windows InstallLocation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessRecord {
    pub name: String,
    pub pid: u32,
}

/// Where to launch an installed app from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchTarget {
    pub path: Option<String>,
    pub location: Option<String>,
}

/// Every contiguous run of a name's tokens, joined: `obs-studio` → obs, obsstudio, studio.
pub fn token_runs(name: &str) -> Vec<String> {
    todo!("WP-S4: port detect.tokenRuns")
}

/// Do an inventory name and a needle (repo name or `detect`) refer to the same app?
/// Token-boundary matching; on Linux only the needle may be the shorter side.
pub fn name_matches(name: &str, needle: &str, os: Os) -> bool {
    todo!("WP-S4: port detect.nameMatches")
}

/// Process-name match: [`name_matches`] plus Linux's 15-character `comm` truncation.
pub fn proc_matches(proc_name: &str, needle: &str, os: Os) -> bool {
    todo!("WP-S4: port detect.procMatches")
}

/// The matching records for a needle.
pub fn matching<'a>(
    records: &'a [InventoryRecord],
    needle: &str,
    os: Os,
) -> Vec<&'a InventoryRecord> {
    records
        .iter()
        .filter(|r| name_matches(&r.name, needle, os))
        .collect()
}

/// The highest-versioned match: its version is "Current", its flavour drives installer
/// asset choice (git-updater `installedVersion` / `installedFlavor`).
pub fn best_match<'a>(
    records: &'a [InventoryRecord],
    needle: &str,
    os: Os,
) -> Option<&'a InventoryRecord> {
    matching(records, needle, os)
        .into_iter()
        .max_by(|a, b| crate::version::cmp_version(&a.version, &b.version))
}

/// Which file to launch for a portable app from its install manifest (git-updater
/// `pickLaunchFile`). `is_exec` answers "has the execute bit" on Unix; the caller stats.
pub fn pick_launch_file(
    files: &[String],
    repo_name: &str,
    os: Os,
    is_exec: Option<&dyn Fn(&str) -> bool>,
) -> Option<String> {
    todo!("WP-S4: port core.pickLaunchFile")
}
