//! Version comparison without semver.
//!
//! Release tags are not semver: `v1.2.3`, `Audacity-3.7.8`, `release/v2.6.2`,
//! `1.2.3-rc10`, `7.1.5 (84650)`, `release-2026-08`. git-updater's rules (`normTag`,
//! `splitVer`, `cmpVersion`, `naturalCmp`, `alignInstalledVersion` in `src/core.js`) are
//! the spec, pinned by F1's fixtures. Bodies land in WP-S1.

// Signatures are the O1 contract; bodies are `todo!()` until their work package lands.
// Remove this allow with the last `todo!()` in this module.
#![allow(unused_variables)]

use std::cmp::Ordering;

/// Strips a leading `v` and any word prefix before the first digit
/// (`release/v2.6.2` → `2.6.2`). A tag with no digits is returned unchanged.
pub fn norm_tag(tag: &str) -> &str {
    todo!("WP-S1: port core.normTag")
}

/// A parsed version: numeric parts plus an optional prerelease label. Build metadata
/// (`+abc`) and Apple's trailing ` (build)` are dropped. Unparseable input becomes its
/// leading numeric run, or `[0]` (git-updater `splitVer`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub nums: Vec<u64>,
    /// Empty for a release.
    pub pre: String,
}

impl Version {
    pub fn parse(tag: &str) -> Version {
        todo!("WP-S1: port core.splitVer")
    }
}

/// `Greater` if `a` is newer than `b`. `1.2` == `1.2.0`; a prerelease sorts before its
/// release; prerelease labels compare naturally (`rc10` > `rc2`).
pub fn cmp_version(a: &str, b: &str) -> Ordering {
    todo!("WP-S1: port core.cmpVersion")
}

/// When the installed version has more numeric parts than the tag scheme (Brave
/// `152.1.94.117` vs tag `1.94.117`; Tesseract `5.5.3.20260724` vs `5.5.3`), the leading or
/// trailing parts in the tag's scheme that best match it. `None` if not applicable.
pub fn align_installed_version(installed: &str, latest: &str) -> Option<String> {
    todo!("WP-S1: port core.alignInstalledVersion")
}

/// Whether a tag is numeric after `norm_tag`. Non-numeric tags (`release-2026-08`) fall
/// back to tag identity when deciding whether a release is new (runner.js `handleRepo`).
pub fn is_numeric_tag(tag: &str) -> bool {
    norm_tag(tag).starts_with(|c: char| c.is_ascii_digit())
}
