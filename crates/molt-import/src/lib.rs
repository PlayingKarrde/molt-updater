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
//!
//! # What is skipped, cleared and carried
//!
//! - **Skipped** ([`SkipReason`]): an entry Molt's typed schema can't hold, or that
//!   git-updater itself would have refused. The rest of the file still imports
//!   (D8-F1, F2, F11).
//! - **Cleared** ([`ClearedPattern`]): an asset pattern Molt can't compile. The app is
//!   imported on auto-pick, and the preview says what was dropped and why (D8-F12).
//! - **Not carried**: the GitHub token (Electron `safeStorage`, unreadable outside
//!   Chromium; [`ImportPreview::token_reentry_needed`]), window state, backups, logs.
//!
//! # Using it
//!
//! ```text
//! let sources = find_sources(&env);               // or source_from_file(picked)
//! let raw = read_source(&sources[0])?;            // Err: ReadError via read_source_typed
//! let preview = map(&raw, &molt_config);          // show it
//! let report = apply(&preview, &mut cfg, &mut state);  // then save through molt-store
//! ```
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use molt_core::config::{AppDef, Category, Config, effective_dir, find_category, norm_dir};
use molt_core::host::Os;
use molt_core::state::{InstalledRecord, StateFile};
use molt_core::{AppKey, MoltError};
use serde::{Deserialize, Serialize};

mod locate;
mod mapping;
mod read;
mod timefmt;

pub use locate::{default_config_dir, find_sources_for, source_from_file};
pub use read::{ReadError, check_config, parse_raw, read_source_typed};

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
///
/// The OS is the one this build runs on; `HOME` / `USERPROFILE` / `APPDATA` /
/// `XDG_CONFIG_HOME` come from `env` too. [`find_sources_for`] takes the OS explicitly.
pub fn find_sources(env: &BTreeMap<String, String>) -> Vec<ImportSource> {
    find_sources_for(locate::current_os(), env)
}

/// The raw JSON of a source, read without locking or writing anything.
#[derive(Debug, Clone)]
pub struct RawSource {
    pub source: ImportSource,
    pub config: serde_json::Value,
    /// `{}` when absent or unreadable (git-updater treats a corrupt state as empty).
    pub state: serde_json::Value,
    /// `github-token.bin` sits in git-updater's folder. Only its presence is looked at;
    /// the file is never opened.
    pub token_file_present: bool,
}

/// Reads and checks a source. A file that isn't a git-updater config at all (not a JSON
/// object, no `repos` list: D8-F11) is an error here, so [`map`] never has to refuse a
/// whole file. [`read_source_typed`] tells an unreadable file from a bad one.
pub fn read_source(source: &ImportSource) -> Result<RawSource, MoltError> {
    read_source_typed(source).map_err(MoltError::from)
}

/// What an import would do, shown before anything changes (PLAN §4.6, §5.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub source: ImportSource,
    /// `portableRoot`, with git-updater's `""` mapped to `None`.
    pub portable_root: Option<String>,
    /// Every usable category in the source, in its order. Which are new to Molt is
    /// `config::find_category` against Molt's own; [`apply`] adds only those.
    pub categories: Vec<Category>,
    pub apps: Vec<ImportedApp>,
    pub skipped: Vec<Skipped>,
    /// Asset patterns dropped from apps that are imported anyway (D8-F12).
    #[serde(default)]
    pub cleared_patterns: Vec<ClearedPattern>,
    /// Categories Molt already has under another folder: Molt's wins (`import.merge.category`).
    #[serde(default)]
    pub category_conflicts: Vec<CategoryConflict>,
    /// Molt already has a portable apps folder, and it differs (`import.merge.root`).
    #[serde(default)]
    pub portable_root_conflict: Option<PortableRootConflict>,
    pub check_on_open: bool,
    pub self_update_prerelease: bool,
    /// A saved token was found and can't be carried across: the user types it again
    /// (`import.token`).
    #[serde(default)]
    pub token_reentry_needed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedApp {
    pub def: AppDef,
    /// Portable apps' installed version and tag from git-updater's `state.json`.
    /// Installers have none: their version comes from the OS.
    pub installed: Option<InstalledRecord>,
    /// Portable apps: the folder the app lives in under git-updater's own config (its pin,
    /// else its root or category folder). [`apply`] pins the app there when Molt's root or
    /// category folder would resolve somewhere else, so the app keeps its folder and the
    /// user's files in it (`import.info.files`). `None` for installers, and for a
    /// portable app git-updater had no folder for.
    #[serde(default)]
    pub source_dir: Option<PathBuf>,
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
    /// The entry's type, when it had a valid one (the preview shows "owner/repo (portable)").
    #[serde(default)]
    pub app_type: Option<molt_core::AppType>,
    pub reason: SkipReason,
}

/// A saved download pattern that Molt can't compile, dropped so the app can be imported
/// (D8-F12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearedPattern {
    pub at: String,
    pub label: Option<String>,
    /// The pattern as git-updater had it.
    pub pattern: String,
    /// Why Molt can't use it (`assets::compile_pattern`'s reason; `import.skip.pattern`'s `{error}`).
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryConflict {
    /// The name as Molt has it.
    pub name: String,
    pub molt_dir: String,
    pub git_updater_dir: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableRootConflict {
    pub molt: String,
    pub git_updater: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SkipReason {
    /// A `null` or non-object entry (D8-F1).
    NotAnObject,
    /// No `owner` or no `repo` (`import.skip.ownerRepo`).
    MissingOwnerOrRepo,
    /// `owner` or `repo` holds a `/` or a `#`, which `owner/repo#type` can't carry.
    InvalidOwnerOrRepo,
    /// `type` isn't exactly `portable` or `installer`. `found` is the value as written
    /// (JSON text if it wasn't a string, empty if it was missing).
    BadType { found: String },
    /// A value of the wrong JSON type: `owner`, `repo` (D8-F2), `category`, `tagPrefix`,
    /// `asset`, `install`, `install.dir` (D8-F11). `field` names it as git-updater does.
    WrongFieldType { field: String },
    /// The entry names a category the source doesn't define (`import.skip.category`).
    UnknownCategory { name: String },
    /// An installer's `install.kind` outside `msi nsis inno pkg deb rpm` (D8-F1, F11).
    BadInstallerKind { found: String },
    /// Empty or only spaces (D8-F2).
    EmptyTagPrefix,
    /// Same `owner/repo#type` twice in the source (case-insensitive). The first stays.
    Duplicate { key: AppKey },
    /// A category without a name or folder, or defined twice (`at` is `categories[i]`).
    BadCategory { detail: String },
}

/// The pure mapping from git-updater JSON to a preview. `existing` is Molt's current
/// config, for merge-by-key. Field mapping (ARCHITECTURE.md): `repos` → `apps`,
/// `install.dir` → `dir` (dropped when it equals the derived default), `install.kind/args`
/// → `installerKind/installerArgs`, `install.strip` → `strip`, `portableRoot: ""` → absent;
/// everything else by the same name. Unknown fields are carried into `extra`.
///
/// Per app:
///
/// | git-updater | Molt | Notes |
/// |---|---|---|
/// | `owner`, `repo`, `type` | same | `type` is exactly `portable` or `installer` |
/// | `category` | `category` | as written; must be defined in the source's `categories` |
/// | `prerelease` | `prerelease` | JavaScript truthiness |
/// | `tagPrefix`, `asset` | same | an `asset` Molt can't compile is cleared (D8-F12) |
/// | `detect`, `process` | same | an empty string is absent (`detect \|\| repo`) |
/// | `install.dir` | `dir` | dropped when it equals the derived default folder |
/// | `install.kind`, `args`, `strip` | `installerKind`, `installerArgs`, `strip` | an invalid `kind` on a portable entry, and `args` that aren't a list of strings, are dropped |
/// | any other key | `extra` | other `install` keys under `extra.install`; Molt's own field names at the top of an entry (`paused`, `skipVersion`, ...) are not carried |
///
/// Entries Molt can't hold are in [`ImportPreview::skipped`] with a [`SkipReason`]; the
/// first of two entries with the same key (ignoring case) stays. A portable app whose
/// folder can't be derived is still imported (D8-F20: git-updater only needed one at check
/// time, and Molt's "folder unset" banner covers it). Only portable apps bring an install
/// record from `state.json`, matched by key ignoring case (D8-F9).
pub fn map(raw: &RawSource, existing: &Config) -> ImportPreview {
    mapping::map(raw, existing)
}

/// Merge a preview into Molt's config and state: categories by name (case-insensitive),
/// apps by key, skipping ones already present; `portableRoot` and the two preferences only
/// when Molt has none yet. Pure; the engine saves the result.
///
/// "None yet": `portableRoot` when Molt has no folder set. `checkOnOpen` and
/// `selfUpdatePrerelease` are plain booleans, so they are switched **on** (never off) and
/// only while Molt tracks no apps, which is the first import (the wizard doesn't change
/// them on later runs).
///
/// A category Molt already has keeps Molt's folder, and so does a root it has already set,
/// but an app that would then resolve to a different folder than the one it has under
/// git-updater is pinned there (`dir` = [`ImportedApp::source_dir`]). Apps already in Molt (checked here,
/// against `config`, not trusted from the preview) are left exactly as they are, and so is
/// their state; a new app's install record is stored only if Molt has none for it.
pub fn apply(preview: &ImportPreview, config: &mut Config, state: &mut StateFile) -> ImportReport {
    let mut report = ImportReport {
        skipped: preview.skipped.len() as u32,
        ..ImportReport::default()
    };

    for category in &preview.categories {
        if find_category(config, &category.name).is_none() {
            config.categories.push(category.clone());
            report.categories_added += 1;
        }
    }

    if config.portable_root.as_deref().is_none_or(str::is_empty)
        && let Some(root) = &preview.portable_root
    {
        config.portable_root = Some(root.clone());
    }
    if config.apps.is_empty() {
        config.check_on_open |= preview.check_on_open;
        config.self_update_prerelease |= preview.self_update_prerelease;
    }

    for app in &preview.apps {
        let key = app.def.key();
        if config.apps.iter().any(|a| a.key() == key) {
            report.apps_already_present += 1;
            continue;
        }
        let mut def = app.def.clone();
        // Molt keeps its own root and category folders (above), which can resolve this app
        // somewhere else than git-updater did. Its install record is imported, so the next
        // update would install into the new folder and orphan the old one with the user's
        // settings in it. Pin the folder the app really has.
        if let Some(source) = &app.source_dir {
            let source = source.to_string_lossy();
            let same = effective_dir(config, &def)
                .is_some_and(|d| norm_dir(&d, Os::Linux) == norm_dir(&source, Os::Linux));
            if !same {
                def.dir = Some(source.into_owned());
            }
        }
        config.apps.push(def);
        report.apps_added += 1;
        if let Some(record) = &app.installed {
            state.apps.entry(key).or_insert_with(|| record.clone());
        }
    }
    report
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub apps_added: u32,
    pub apps_already_present: u32,
    pub categories_added: u32,
    pub skipped: u32,
}
