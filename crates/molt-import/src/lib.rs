//! One-time, read-only import of a git-updater config and state.
//!
//! Finds git-updater's `config.json` and `state.json`, maps them to Molt's schema,
//! previews what will and won't be imported, and merges by `owner/repo#type` on a
//! re-run. Never writes to the source and never moves installed files.
//!
//! The mapping ([`map`]) is pure, over parsed JSON, so every skip reason has a fixture
//! test; only [`find_sources`] and [`read_source`] touch the filesystem, read-only.
//! The engine applies the result through `molt-store`; this crate never writes.
//!
//! See `docs/PLAN.md` §5.4 and WP-S21, and `docs/ARCHITECTURE.md` § Config schema v1
//! for the field mapping.
#![forbid(unsafe_code)]
// Signatures are the O1 contract; bodies are `todo!()` until WP-S21.
// Remove this allow with the last `todo!()` in this crate.
#![allow(unused_variables)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use molt_core::config::{AppDef, Category, Config};
use molt_core::state::{InstalledRecord, StateFile};
use molt_core::{AppKey, MoltError};
use serde::{Deserialize, Serialize};

/// A git-updater installation found on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSource {
    pub config_file: PathBuf,
    /// `state.json` beside it, if present.
    pub state_file: Option<PathBuf>,
}

/// git-updater's documented locations, honouring `GITUPDATER_CONFIG` and
/// `GITUPDATER_CONFIG_DIR` (from `env`, not the process, so this is testable).
/// Existing files only, most specific first.
pub fn find_sources(env: &BTreeMap<String, String>) -> Vec<ImportSource> {
    todo!("WP-S21: port git-updater paths.js resolution, read-only")
}

/// The raw JSON of a source, read without locking or writing anything.
#[derive(Debug, Clone)]
pub struct RawSource {
    pub source: ImportSource,
    pub config: serde_json::Value,
    /// `{}` when absent or unreadable (git-updater treats a corrupt state as empty).
    pub state: serde_json::Value,
}

pub fn read_source(source: &ImportSource) -> Result<RawSource, MoltError> {
    todo!("WP-S21")
}

/// What an import would do, shown before anything changes (PLAN §4.6, §5.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub source: ImportSource,
    /// `portableRoot`, with git-updater's `""` mapped to `None`.
    pub portable_root: Option<String>,
    pub categories: Vec<Category>,
    pub apps: Vec<ImportedApp>,
    pub skipped: Vec<Skipped>,
    pub check_on_open: bool,
    pub self_update_prerelease: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedApp {
    pub def: AppDef,
    /// Portable apps' installed version and tag from git-updater's `state.json`.
    pub installed: Option<InstalledRecord>,
    /// Already tracked in Molt: a re-run skips it rather than overwriting.
    pub already_present: bool,
}

/// An entry that can't be imported, with the reason shown in the preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
    /// `repos[3]` or `categories[1]`.
    pub at: String,
    /// `owner/repo` as written, if readable.
    pub label: Option<String>,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SkipReason {
    MissingOwnerOrRepo,
    BadType {
        found: String,
    },
    UnknownCategory {
        name: String,
    },
    BadAssetPattern {
        pattern: String,
        reason: String,
    },
    BadInstallerKind {
        found: String,
    },
    EmptyTagPrefix,
    /// Same `owner/repo#type` twice in the source (case-insensitive).
    Duplicate {
        key: AppKey,
    },
    /// A category without a name or folder, or defined twice.
    BadCategory {
        detail: String,
    },
}

/// The pure mapping from git-updater JSON to a preview. `existing` is Molt's current
/// config, for merge-by-key. Field mapping (ARCHITECTURE.md): `repos` → `apps`,
/// `install.dir` → `dir` (dropped when it equals the derived default), `install.kind/args`
/// → `installerKind/installerArgs`, `install.strip` → `strip`, `portableRoot: ""` → absent;
/// everything else by the same name. Unknown fields are carried into `extra`.
pub fn map(raw: &RawSource, existing: &Config) -> ImportPreview {
    todo!("WP-S21")
}

/// Merge a preview into Molt's config and state: categories by name (case-insensitive),
/// apps by key, skipping ones already present; `portableRoot` and the two preferences only
/// when Molt has none yet. Pure; the engine saves the result.
pub fn apply(preview: &ImportPreview, config: &mut Config, state: &mut StateFile) -> ImportReport {
    todo!("WP-S21")
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub apps_added: u32,
    pub apps_already_present: u32,
    pub categories_added: u32,
    pub skipped: u32,
}
