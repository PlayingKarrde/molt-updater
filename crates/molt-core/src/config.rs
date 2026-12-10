//! Molt config schema v1 (`config.json` in Molt's config folder).
//!
//! Same concepts as git-updater's `config.json` (PLAN §2), Molt's own shape (PLAN §5.4).
//! Every departure and its reason is listed in `docs/ARCHITECTURE.md` § "Config schema v1".
//! In short:
//!
//! - `version: 1` at the top, for migrations.
//! - `repos` is now `apps`: one entry is one app (`owner/repo#type`), and the same repo
//!   can appear twice.
//! - git-updater's nested `install` object (`dir`, `kind`, `args`, `strip`) is flattened
//!   to `dir`, `strip`, `installerKind`, `installerArgs`. `dir` is ONLY an explicit pin:
//!   the derived folder is computed ([`effective_dir`]) and never written back.
//! - `portableRoot: ""` (unset) is now an absent field.
//! - New per-app `skipVersion` and `paused`.
//! - Unknown fields are kept at every level (`extra`).
//!
//! Paths are kept as the strings the user typed, not `PathBuf`: git-updater joins with the
//! separator the user used (`resolvePortableDir`), compares folders case-insensitively on
//! Windows (`normDir`), and needs to do so for any platform from any host.

// Signatures are the O1 contract; bodies are `todo!()` until their work package lands.
// Remove this allow with the last `todo!()` in this module.
#![allow(unused_variables)]

use serde::{Deserialize, Serialize};

use crate::host::Os;
use crate::ids::{AppKey, AppType, RepoRef};
use crate::{Extra, is_false};

/// The schema version this build reads and writes.
pub const CONFIG_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Schema version. A config newer than [`CONFIG_SCHEMA_VERSION`] is refused rather
    /// than half-understood and overwritten.
    pub version: u32,
    /// Where portable apps go when neither a category nor `dir` says otherwise:
    /// `<portableRoot>/<repo>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portable_root: Option<String>,
    /// Display order is list order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<Category>,
    /// Display order is list order.
    #[serde(default)]
    pub apps: Vec<AppDef>,
    /// Run Check all once after launch (checks only, never installs). Off by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub check_on_open: bool,
    /// Offer Molt's own prereleases as self-updates. Off by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub self_update_prerelease: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            version: CONFIG_SCHEMA_VERSION,
            portable_root: None,
            categories: Vec::new(),
            apps: Vec::new(),
            check_on_open: false,
            self_update_prerelease: false,
            extra: Extra::new(),
        }
    }
}

/// A category groups apps and gives portable ones their own folder. Matched by name,
/// case-insensitively; an app naming an undefined category is a config error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub name: String,
    /// Portable apps in this category go in `<dir>/<repo>`.
    pub dir: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One tracked app. Field names are JSON names (camelCase).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppDef {
    pub owner: String,
    pub repo: String,
    #[serde(rename = "type")]
    pub app_type: AppType,
    /// Category name (case-insensitive match against `categories`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Follow prereleases (the "Beta" toggle).
    #[serde(default, skip_serializing_if = "is_false")]
    pub prerelease: bool,
    /// Only releases whose tag starts with this (monorepos such as bitwarden/clients).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag_prefix: Option<String>,
    /// A chosen download: glob (`*-win-x64.zip`) or `/regex/`. Absent means auto-pick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<AssetPattern>,
    /// Portable: an explicit folder for this app. Wins over category and `portableRoot`.
    /// Kept while the app is an installer, so switching back does not lose it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// Portable: strip exactly this many leading wrapper folders instead of auto-flatten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strip: Option<u32>,
    /// Installer: the silent-install technology when byte sniffing can't tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installer_kind: Option<InstallerKind>,
    /// Installer: replaces the kind's default silent switches.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub installer_args: Vec<String>,
    /// Inventory name to match when it differs from the repo name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detect: Option<String>,
    /// Process name to match when it differs from the repo name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    /// New in Molt. A release tag the user chose to skip. Releases up to and including it
    /// are not offered; a newer one is (PLAN §4.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_version: Option<String>,
    /// New in Molt. Excluded from Update N; still checked.
    #[serde(default, skip_serializing_if = "is_false")]
    pub paused: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl AppDef {
    pub fn new(repo: RepoRef, app_type: AppType) -> Self {
        AppDef {
            owner: repo.owner,
            repo: repo.repo,
            app_type,
            category: None,
            prerelease: false,
            tag_prefix: None,
            asset: None,
            dir: None,
            strip: None,
            installer_kind: None,
            installer_args: Vec::new(),
            detect: None,
            process: None,
            skip_version: None,
            paused: false,
            extra: Extra::new(),
        }
    }

    pub fn repo_ref(&self) -> RepoRef {
        RepoRef::new(self.owner.clone(), self.repo.clone())
    }

    pub fn key(&self) -> AppKey {
        AppKey::new(self.repo_ref(), self.app_type)
    }

    /// Name matched against the OS inventory (`detect || repo`).
    pub fn detect_name(&self) -> &str {
        self.detect.as_deref().unwrap_or(&self.repo)
    }

    /// Name matched against running processes (`process || repo`).
    pub fn process_name(&self) -> &str {
        self.process.as_deref().unwrap_or(&self.repo)
    }

    /// Applies an edit. Changing `app_type` changes the key; the caller re-keys state.
    pub fn apply(&mut self, patch: &AppPatch) {
        fn set<T: Clone>(slot: &mut T, v: &Option<T>) {
            if let Some(v) = v {
                *slot = v.clone();
            }
        }
        set(&mut self.app_type, &patch.app_type);
        set(&mut self.category, &patch.category);
        set(&mut self.prerelease, &patch.prerelease);
        set(&mut self.tag_prefix, &patch.tag_prefix);
        set(&mut self.asset, &patch.asset);
        set(&mut self.dir, &patch.dir);
        set(&mut self.strip, &patch.strip);
        set(&mut self.installer_kind, &patch.installer_kind);
        set(&mut self.installer_args, &patch.installer_args);
        set(&mut self.detect, &patch.detect);
        set(&mut self.process, &patch.process);
        set(&mut self.skip_version, &patch.skip_version);
        set(&mut self.paused, &patch.paused);
    }
}

/// A partial edit of an [`AppDef`] (details pane, saves as you go). `None` leaves a field
/// alone; `Some(None)` clears an optional one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AppPatch {
    pub app_type: Option<AppType>,
    pub category: Option<Option<String>>,
    pub prerelease: Option<bool>,
    pub tag_prefix: Option<Option<String>>,
    pub asset: Option<Option<AssetPattern>>,
    pub dir: Option<Option<String>>,
    pub strip: Option<Option<u32>>,
    pub installer_kind: Option<Option<InstallerKind>>,
    pub installer_args: Option<Vec<String>>,
    pub detect: Option<Option<String>>,
    pub process: Option<Option<String>>,
    pub skip_version: Option<Option<String>>,
    pub paused: Option<bool>,
}

impl AppPatch {
    /// Folder, type or category: the fields refused while the app's update job runs,
    /// because they move its files (PLAN §5.3, per-app locking).
    pub fn touches_install_fields(&self) -> bool {
        self.dir.is_some() || self.app_type.is_some() || self.category.is_some()
    }
}

/// Silent-install technology. git-updater: `INSTALLER_SWITCHES` keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallerKind {
    Msi,
    Nsis,
    Inno,
    Pkg,
    Deb,
    Rpm,
}

/// An asset pattern as the user (or the chooser) wrote it: a case-insensitive glob with
/// `*` and `?`, or `/regex/`. Validity is checked by [`crate::assets::compile_pattern`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AssetPattern(pub String);

impl AssetPattern {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An invalid config, located. git-updater's `validateConfig` / `validateCategories`
/// messages are the spec for the wording (fixtures), with Molt's field names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[error("{}{problem}", .at.as_ref().map(|a| format!("{a}: ")).unwrap_or_default())]
pub struct ConfigError {
    /// `apps[3]`, `categories[1]`, or `None` for the whole file.
    pub at: Option<String>,
    pub problem: ConfigProblem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ConfigProblem {
    /// The file isn't valid JSON (or a field has the wrong type). D8 shows this at launch.
    #[error("line {line}, column {column}: {detail}")]
    Syntax {
        line: usize,
        column: usize,
        detail: String,
    },
    #[error("config version {found} is newer than this Molt understands ({supported})")]
    NewerVersion { found: u32, supported: u32 },
    #[error("\"owner\" and \"repo\" are required")]
    MissingOwnerOrRepo,
    #[error("category \"{name}\" is not defined in \"categories\"")]
    UnknownCategory { name: String },
    #[error("category name is required")]
    CategoryNameMissing,
    #[error("category \"{name}\" needs a folder (\"dir\")")]
    CategoryDirMissing { name: String },
    #[error("category \"{name}\" is defined twice")]
    CategoryDuplicate { name: String },
    #[error("\"tagPrefix\" must be a non-empty string")]
    EmptyTagPrefix,
    #[error("\"asset\" is not a valid pattern ({reason})")]
    BadAssetPattern { reason: String },
    #[error("portable requires \"dir\", a category, or a top-level \"portableRoot\"")]
    NoPortableFolder,
    #[error("{key} is listed twice")]
    DuplicateApp { key: String },
}

/// Validates a whole config, returning the first problem (git-updater throws the first).
/// Unlike git-updater it does not fill in derived folders; use [`effective_dir`].
pub fn validate(config: &Config) -> Result<(), ConfigError> {
    todo!("WP-S3: port core.validateConfig + validateCategories")
}

/// The category an app names, matched case-insensitively (git-updater `findCategory`).
pub fn find_category<'a>(config: &'a Config, name: &str) -> Option<&'a Category> {
    todo!("WP-S3: port core.findCategory")
}

/// The folder a portable app's own folder goes in: its category's, else `portableRoot`.
pub fn portable_root_for<'a>(config: &'a Config, app: &AppDef) -> Option<&'a str> {
    todo!("WP-S3: port core.portableRootFor")
}

/// `root` + `repo`, joined with the separator the user typed (git-updater
/// `resolvePortableDir`: a backslash if the root has one, else `/`).
pub fn resolve_portable_dir(root: &str, repo: &str) -> String {
    todo!("WP-S3: port core.resolvePortableDir")
}

/// Where a portable app lives when `dir` does not pin it (git-updater `defaultPortableDir`).
pub fn default_portable_dir(config: &Config, app: &AppDef) -> Option<String> {
    todo!("WP-S3: port core.defaultPortableDir")
}

/// Where a portable app actually lives: `dir`, else [`default_portable_dir`].
pub fn effective_dir(config: &Config, app: &AppDef) -> Option<String> {
    app.dir
        .clone()
        .or_else(|| default_portable_dir(config, app))
}

/// Folder comparison key: one separator, no trailing slash, case-folded on Windows
/// (git-updater `normDir`). `os` is explicit so the rule is testable from any host.
pub fn norm_dir(dir: &str, os: Os) -> String {
    todo!("WP-S3: port core.normDir")
}

/// A folder that has to move because a config edit changed where an app lives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Relocation {
    pub key: AppKey,
    pub from: String,
    pub to: String,
}

/// Which portable folders move when the config goes from `old` to `new`: an app put in or
/// taken out of a category, a category whose `dir` changed, or an app whose `dir` was set,
/// changed or cleared. A plain `portableRoot` change moves nothing. May drop from `new` a
/// `dir` pin that only restates the old default while a category is involved (git-updater
/// `planRelocations`; such pins come from imported retypes). Executed all-or-nothing by
/// `molt-install`.
pub fn plan_relocations(old: &Config, new: &mut Config, os: Os) -> Vec<Relocation> {
    todo!("WP-S3: port core.planRelocations")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A realistic config: categories, every per-app option, Molt's new fields, and
    /// unknown fields at the top level, in a category and in an app. Loading and saving
    /// must give back the same JSON, unknown fields included.
    const REALISTIC: &str = r#"{
      "version": 1,
      "portableRoot": "C:/PortableApps",
      "categories": [
        { "name": "Games", "dir": "D:\\Games", "colour": "teal" },
        { "name": "Tools", "dir": "C:/Tools" }
      ],
      "apps": [
        { "owner": "ShareX", "repo": "ShareX", "type": "portable", "category": "Tools",
          "asset": "ShareX-*-portable.zip", "skipVersion": "v17.0.0" },
        { "owner": "TeeJS", "repo": "open-quake", "type": "portable", "category": "games",
          "dir": "E:/quake", "strip": 1, "process": "openquake", "paused": true },
        { "owner": "bitwarden", "repo": "clients", "type": "installer", "tagPrefix": "desktop-v",
          "detect": "Bitwarden", "installerKind": "nsis", "installerArgs": ["/S", "/allusers"],
          "prerelease": true },
        { "owner": "ShareX", "repo": "ShareX", "type": "installer", "asset": "/^ShareX-.*-setup\\.exe$/",
          "notes": "kept by hand", "pinnedBy": { "who": "me" } }
      ],
      "checkOnOpen": true,
      "selfUpdatePrerelease": true,
      "futureSetting": [1, 2, 3]
    }"#;

    #[test]
    fn realistic_config_round_trips_with_unknown_fields() {
        let input: serde_json::Value = serde_json::from_str(REALISTIC).unwrap();
        let config: Config = serde_json::from_str(REALISTIC).unwrap();

        // Parsed into the right fields, not swallowed by `extra`.
        assert_eq!(config.version, 1);
        assert_eq!(config.apps.len(), 4);
        let bw = &config.apps[2];
        assert_eq!(bw.key().to_string(), "bitwarden/clients#installer");
        assert_eq!(bw.installer_kind, Some(InstallerKind::Nsis));
        assert_eq!(bw.installer_args, ["/S", "/allusers"]);
        assert_eq!(bw.tag_prefix.as_deref(), Some("desktop-v"));
        assert!(bw.prerelease && bw.extra.is_empty());
        assert_eq!(config.apps[1].strip, Some(1));
        assert!(config.apps[1].paused);
        assert_eq!(config.apps[0].skip_version.as_deref(), Some("v17.0.0"));
        // Same repo tracked both ways is two distinct apps.
        assert_ne!(config.apps[0].key(), config.apps[3].key());

        // Unknown fields kept at every level.
        assert_eq!(config.extra["futureSetting"], serde_json::json!([1, 2, 3]));
        assert_eq!(config.categories[0].extra["colour"], "teal");
        assert_eq!(config.apps[3].extra["notes"], "kept by hand");
        assert_eq!(config.apps[3].extra["pinnedBy"]["who"], "me");

        // Save gives back the same document, and loads to the same value again.
        let saved = serde_json::to_value(&config).unwrap();
        assert_eq!(saved, input);
        let reloaded: Config = serde_json::from_value(saved).unwrap();
        assert_eq!(reloaded, config);
    }

    #[test]
    fn defaults_are_omitted_on_save() {
        let mut config = Config::default();
        config
            .apps
            .push(AppDef::new(RepoRef::new("a", "b"), AppType::Portable));
        let saved = serde_json::to_value(&config).unwrap();
        assert_eq!(
            saved,
            serde_json::json!({
                "version": 1,
                "apps": [{ "owner": "a", "repo": "b", "type": "portable" }]
            })
        );
    }

    #[test]
    fn patch_reports_install_affecting_fields() {
        let beta = AppPatch {
            prerelease: Some(true),
            skip_version: Some(Some("1.0".into())),
            ..AppPatch::default()
        };
        assert!(!beta.touches_install_fields());
        let move_it = AppPatch {
            category: Some(None),
            ..AppPatch::default()
        };
        assert!(move_it.touches_install_fields());

        let mut app = AppDef::new(RepoRef::new("a", "b"), AppType::Portable);
        app.category = Some("Games".into());
        app.apply(&move_it);
        app.apply(&beta);
        assert_eq!(app.category, None);
        assert!(app.prerelease);
        assert_eq!(app.skip_version.as_deref(), Some("1.0"));
    }
}
