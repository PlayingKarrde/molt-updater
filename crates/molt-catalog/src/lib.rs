//! Known-apps catalog for Scan this PC and Browse all.
//!
//! The entries live in an embedded data file (WP-S5 converts `catalog.js`), so adding an
//! app is data-only. Matching is pure: the inventory comes in as records, the OS as a
//! parameter.
//!
//! Reference: git-updater `src/catalog.js` at `e91c02d`. See `docs/PLAN.md` WP-S5.
#![forbid(unsafe_code)]
// Signatures are the O1 contract; bodies are `todo!()` until WP-S5.
// Remove this allow with the last `todo!()` in this crate.
#![allow(unused_variables)]

use std::collections::BTreeSet;

use molt_core::host::{Flavor, Os};
use molt_core::inventory::InventoryRecord;
use molt_core::{AppType, RepoRef};
use serde::{Deserialize, Serialize};

/// One known app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    pub name: String,
    pub repo: RepoRef,
    /// Regex over the human-facing installed name (Windows, macOS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#match: Option<String>,
    /// Exact Linux package identifiers; an entry without any is not offered on Linux.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linux: Vec<String>,
    /// OSes the upstream ships for; empty means all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<Os>,
}

/// Every entry, parsed once from the embedded data file.
pub fn entries() -> &'static [CatalogEntry] {
    todo!("WP-S5: embed and parse the catalog data file")
}

/// Whether an entry applies to `os` (git-updater `onPlatform`).
pub fn on_platform(entry: &CatalogEntry, os: Os) -> bool {
    entry.platforms.is_empty() || entry.platforms.contains(&os)
}

/// A catalog entry found installed on this machine (Scan this PC).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMatch {
    pub name: String,
    pub repo: RepoRef,
    pub installed_version: String,
    pub flavor: Option<Flavor>,
    /// What Add would track it as (Scan adds installed apps as installers).
    pub suggested_type: AppType,
    /// Already tracked (as either type).
    pub tracked: bool,
}

/// Installed catalog apps on `os` (git-updater `matchInstalled`). Scan is offered on
/// Windows and macOS only; on Linux this returns nothing by design (a package manager owns
/// those apps, so adding them would install a second copy).
pub fn match_installed(
    installed: &[InventoryRecord],
    tracked: &BTreeSet<RepoRef>,
    os: Os,
) -> Vec<CatalogMatch> {
    todo!("WP-S5: port catalog.matchInstalled/findInstalled")
}

/// Whether Scan this PC exists on this OS.
pub const fn can_scan(os: Os) -> bool {
    matches!(os, Os::Windows | Os::Macos)
}
