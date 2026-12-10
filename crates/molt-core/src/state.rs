//! Persisted per-app records other than the config: what Molt installed (`state.json`) and
//! what the last check found (`check-cache.json`). `molt-store` reads and writes them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{AppKey, Extra, Timestamp};

pub const STATE_SCHEMA_VERSION: u32 = 1;

/// `state.json`. git-updater's is a bare map keyed by `owner/repo#type`; Molt wraps it with
/// a version. Keys use [`AppKey`]'s case-insensitive equality.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateFile {
    pub version: u32,
    #[serde(default)]
    pub apps: BTreeMap<AppKey, InstalledRecord>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for StateFile {
    fn default() -> Self {
        StateFile {
            version: STATE_SCHEMA_VERSION,
            apps: BTreeMap::new(),
            extra: Extra::new(),
        }
    }
}

/// What Molt last installed for an app. For portable apps this is the ONLY source of the
/// installed version, which is why the importer brings it across (PLAN §5.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledRecord {
    /// The raw release tag.
    pub tag: String,
    /// `norm_tag(tag)`, as displayed.
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_at: Option<Timestamp>,
    /// Portable: the manifest of files Molt shipped (relative, `/`-separated). Separates
    /// stale shipped files (dropped on update) from user files (carried over).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `check-cache.json`: the last known release per app, so launch shows known state at once
/// with its age (PLAN §5.3, P7). Not authoritative; a check overwrites it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckCache {
    #[serde(default)]
    pub apps: BTreeMap<AppKey, CheckCacheEntry>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckCacheEntry {
    pub checked_at: Timestamp,
    pub latest: LatestRelease,
    /// The asset an update would install, if resolution succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
}

/// The parts of a release worth showing without asking GitHub again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LatestRelease {
    pub tag: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<Timestamp>,
    /// Markdown release notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_url: Option<String>,
}
