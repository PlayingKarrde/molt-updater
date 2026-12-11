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

use std::collections::{HashMap, HashSet};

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
    /// A version below the one this build reads (`0` is not a schema version).
    #[error("config version {found} is not supported (this Molt reads version {supported})")]
    UnsupportedVersion { found: u32, supported: u32 },
    #[error("\"owner\" and \"repo\" are required")]
    MissingOwnerOrRepo,
    /// D8-F19. `owner/repo#type` is the key in `state.json` and in events, so a `/` or `#`
    /// inside either name would make that key impossible to read back.
    #[error("\"owner\" and \"repo\" can't contain \"/\" or \"#\"")]
    InvalidOwnerOrRepo,
    #[error("category \"{name}\" is not defined in \"categories\"")]
    UnknownCategory { name: String },
    #[error("category name is required")]
    CategoryNameMissing,
    #[error("category \"{name}\" needs a folder (\"dir\")")]
    CategoryDirMissing { name: String },
    #[error("category \"{name}\" is defined twice")]
    CategoryDuplicate { name: String },
    /// Empty, or only spaces (D8-F2: git-updater let a whitespace-only prefix through).
    #[error("\"tagPrefix\" must not be empty or only spaces")]
    EmptyTagPrefix,
    #[error("\"asset\" is not a valid pattern ({reason})")]
    BadAssetPattern { reason: String },
    #[error("portable requires \"dir\", a category, or a top-level \"portableRoot\"")]
    NoPortableFolder,
    #[error("{key} is listed twice")]
    DuplicateApp { key: String },
}

/// JavaScript's `String.prototype.trim` strips this set (WhiteSpace and LineTerminator).
/// It is not Rust's `char::is_whitespace`: that also strips U+0085 and misses U+FEFF.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\u{9}'..='\u{D}'
            | ' '
            | '\u{A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

fn located(at: String, problem: ConfigProblem) -> ConfigError {
    ConfigError {
        at: Some(at),
        problem,
    }
}

/// Validates a whole config, returning the first problem (git-updater throws the first).
/// Unlike git-updater it does not fill in derived folders and never changes `config`;
/// use [`effective_dir`] (D8-F7).
///
/// Order, as in git-updater: the schema version, then every category and every app's
/// category reference ([`validate_categories`]), then each app in list order (owner and
/// repo, duplicate, tag prefix, asset pattern, portable folder).
///
/// An app's `type`, an installer kind and the types of its other fields can't be wrong in
/// a [`Config`]: serde refuses them when the file is read, which is where git-updater's
/// "type must be portable or installer" and "install.kind must be one of" now live
/// (D8-F1).
pub fn validate(config: &Config) -> Result<(), ConfigError> {
    validate_with(config, |pattern| {
        crate::assets::compile_pattern(pattern).map(|_| ())
    })
}

/// [`validate`] with the asset-pattern check passed in (`Err` carries the reason for
/// [`ConfigProblem::BadAssetPattern`]). Lets a caller that has already compiled the
/// patterns, or a test, supply its own.
pub fn validate_with(
    config: &Config,
    check_asset: impl Fn(&AssetPattern) -> Result<(), String>,
) -> Result<(), ConfigError> {
    if config.version != CONFIG_SCHEMA_VERSION {
        let (found, supported) = (config.version, CONFIG_SCHEMA_VERSION);
        return Err(ConfigError {
            at: None,
            problem: if found > supported {
                ConfigProblem::NewerVersion { found, supported }
            } else {
                ConfigProblem::UnsupportedVersion { found, supported }
            },
        });
    }
    validate_categories(config)?;
    let mut seen = HashSet::new();
    for (i, app) in config.apps.iter().enumerate() {
        let at = || format!("apps[{i}]");
        if app.owner.is_empty() || app.repo.is_empty() {
            return Err(located(at(), ConfigProblem::MissingOwnerOrRepo));
        }
        // D8-F19: the key `owner/repo#type` would not parse back.
        if [&app.owner, &app.repo]
            .iter()
            .any(|n| n.contains(['/', '#']))
        {
            return Err(located(at(), ConfigProblem::InvalidOwnerOrRepo));
        }
        // D8-F2. `AppKey` compares owner/repo case-insensitively.
        if !seen.insert(app.key()) {
            return Err(located(
                at(),
                ConfigProblem::DuplicateApp {
                    key: app.key().to_string(),
                },
            ));
        }
        // tagPrefix pins release lookup to one train of a multi-product repo.
        // D8-F2: whitespace-only is rejected too.
        if app
            .tag_prefix
            .as_deref()
            .is_some_and(|p| js_trim(p).is_empty())
        {
            return Err(located(at(), ConfigProblem::EmptyTagPrefix));
        }
        if let Some(pattern) = &app.asset {
            check_asset(pattern)
                .map_err(|reason| located(at(), ConfigProblem::BadAssetPattern { reason }))?;
        }
        if app.app_type == AppType::Portable && effective_dir(config, app).is_none() {
            return Err(located(at(), ConfigProblem::NoPortableFolder));
        }
    }
    Ok(())
}

/// Every category needs a name and a folder, names are unique (trimmed, case-folded), and
/// every app's `category` names one that exists (git-updater `validateCategories`).
pub fn validate_categories(config: &Config) -> Result<(), ConfigError> {
    let mut seen = HashSet::new();
    for (i, c) in config.categories.iter().enumerate() {
        let at = || format!("categories[{i}]");
        if js_trim(&c.name).is_empty() {
            return Err(located(at(), ConfigProblem::CategoryNameMissing));
        }
        if js_trim(&c.dir).is_empty() {
            return Err(located(
                at(),
                ConfigProblem::CategoryDirMissing {
                    name: c.name.clone(),
                },
            ));
        }
        if !seen.insert(js_trim(&c.name).to_lowercase()) {
            return Err(located(
                at(),
                ConfigProblem::CategoryDuplicate {
                    name: c.name.clone(),
                },
            ));
        }
    }
    for (i, app) in config.apps.iter().enumerate() {
        if let Some(name) = &app.category
            && find_category(config, name).is_none()
        {
            return Err(located(
                format!("apps[{i}]"),
                ConfigProblem::UnknownCategory { name: name.clone() },
            ));
        }
    }
    Ok(())
}

/// The category an app names, matched case-insensitively and ignoring surrounding spaces
/// (git-updater `findCategory`). The first of two equal names wins.
pub fn find_category<'a>(config: &'a Config, name: &str) -> Option<&'a Category> {
    if name.is_empty() {
        return None;
    }
    let wanted = js_trim(name).to_lowercase();
    config
        .categories
        .iter()
        .find(|c| js_trim(&c.name).to_lowercase() == wanted)
}

/// The folder a portable app's own folder goes in: its category's (verbatim, trailing
/// slash and all), else `portableRoot`. `None` when neither is set; an empty
/// `portableRoot` counts as unset (git-updater `portableRootFor`).
pub fn portable_root_for<'a>(config: &'a Config, app: &AppDef) -> Option<&'a str> {
    match app
        .category
        .as_deref()
        .and_then(|name| find_category(config, name))
    {
        Some(category) => Some(category.dir.as_str()),
        None => config.portable_root.as_deref().filter(|r| !r.is_empty()),
    }
}

/// `root` + `repo`, joined with the separator the user typed (git-updater
/// `resolvePortableDir`: a backslash if the root has one, else `/`). Trailing separators
/// on `root` are dropped. The root is not optional here (D8-F8): an app with no folder
/// never reaches this call.
pub fn resolve_portable_dir(root: &str, repo: &str) -> String {
    let sep = if root.contains('\\') { '\\' } else { '/' };
    format!("{}{sep}{repo}", root.trim_end_matches(['\\', '/']))
}

/// Where a portable app lives when `dir` does not pin it (git-updater `defaultPortableDir`).
pub fn default_portable_dir(config: &Config, app: &AppDef) -> Option<String> {
    portable_root_for(config, app)
        .filter(|root| !root.is_empty())
        .map(|root| resolve_portable_dir(root, &app.repo))
}

/// Where a portable app actually lives: `dir`, else [`default_portable_dir`]. An empty
/// `dir` is no pin (git-updater treated `install.dir: ""` the same way).
pub fn effective_dir(config: &Config, app: &AppDef) -> Option<String> {
    app.dir
        .clone()
        .filter(|d| !d.is_empty())
        .or_else(|| default_portable_dir(config, app))
}

/// Folder comparison key: one separator, no trailing slash, case-folded on Windows
/// (git-updater `normDir`). `os` is explicit so the rule is testable from any host.
pub fn norm_dir(dir: &str, os: Os) -> String {
    let s = dir.replace('\\', "/");
    let s = s.trim_end_matches('/');
    if os == Os::Windows {
        s.to_lowercase()
    } else {
        s.to_owned()
    }
}

/// A folder that has to move because a config edit changed where an app lives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Relocation {
    pub key: AppKey,
    pub from: String,
    pub to: String,
}

/// What [`plan_relocations`] decided: the moves, and the config to save.
#[derive(Debug, Clone, PartialEq)]
pub struct RelocationPlan {
    /// In the new config's app order.
    pub moves: Vec<Relocation>,
    /// The new config with any redundant `dir` pin dropped (see [`plan_relocations`]).
    /// Equal to the input when nothing was dropped.
    pub config: Config,
}

/// Which portable folders move when the config goes from `old` to `new`: an app put in or
/// taken out of a category, a category whose `dir` changed, or an app whose `dir` was set,
/// changed or cleared. A plain `portableRoot` change moves nothing. Installer apps and
/// apps new in `new` never move.
///
/// A `dir` that was already there, unchanged, and merely equals the old default while a
/// category is involved is not a choice anyone made (an automatic type correction wrote
/// it); it is dropped from the returned config and the app follows its category like any
/// other. One just set is a choice, even when it names the default folder, and is kept.
///
/// Pure (D8-F7): git-updater's `planRelocations` edited the new config in place; this
/// returns the edited copy in [`RelocationPlan::config`]. Executed all-or-nothing by
/// `molt-install`.
pub fn plan_relocations(old: &Config, new: &Config, os: Os) -> RelocationPlan {
    let same = |a: &str, b: &str| norm_dir(a, os) == norm_dir(b, os);
    let pin_of = |app: &AppDef| app.dir.clone().filter(|d| !d.is_empty());
    let in_a_category = |app: &AppDef| app.category.as_deref().is_some_and(|c| !c.is_empty());
    // A later duplicate replaces an earlier one, as git-updater's Map does.
    let old_by_key: HashMap<AppKey, &AppDef> = old.apps.iter().map(|a| (a.key(), a)).collect();

    let mut config = new.clone();
    let mut moves = Vec::new();
    for app in &mut config.apps {
        if app.app_type != AppType::Portable {
            continue;
        }
        let Some(prev) = old_by_key.get(&app.key()) else {
            continue;
        };
        let old_default = default_portable_dir(old, prev);
        let old_pin = pin_of(prev);
        let mut pin = pin_of(app);
        let in_category = in_a_category(prev) || in_a_category(app);
        let repeats_old_default = match (&pin, &old_pin, &old_default) {
            (Some(p), Some(op), Some(od)) => same(p, op) && same(p, od),
            _ => false,
        };
        if in_category && repeats_old_default {
            app.dir = None;
            pin = None;
        }
        // Neither end pinned and no category: only portableRoot can differ, which moves nothing.
        if pin.is_none() && old_pin.is_none() && !in_category {
            continue;
        }
        let from = old_pin.or(old_default);
        let to = pin.or_else(|| default_portable_dir(new, app));
        let (Some(from), Some(to)) = (from, to) else {
            continue;
        };
        if same(&from, &to) {
            continue;
        }
        moves.push(Relocation {
            key: app.key(),
            from,
            to,
        });
    }
    RelocationPlan { moves, config }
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

    fn category(name: &str, dir: &str) -> Category {
        Category {
            name: name.into(),
            dir: dir.into(),
            extra: Extra::new(),
        }
    }

    fn ok_pattern(_: &AssetPattern) -> Result<(), String> {
        Ok(())
    }

    #[test]
    fn category_lookup_trims_like_javascript() {
        let config = Config {
            categories: vec![category("\u{FEFF}Games\u{A0}", "C:/G")],
            ..Config::default()
        };
        // U+FEFF and U+00A0 are trimmed by JavaScript's `trim`, so these match.
        assert!(find_category(&config, " games\t").is_some());
        // U+0085 is white space to Rust but not to JavaScript: it stays part of the name.
        let config = Config {
            categories: vec![category("Games\u{85}", "C:/G")],
            ..Config::default()
        };
        assert!(find_category(&config, "games").is_none());
        assert!(find_category(&config, "").is_none());
    }

    #[test]
    fn norm_dir_folds_case_only_on_windows() {
        assert_eq!(norm_dir("C:\\Games\\", Os::Windows), "c:/games");
        assert_eq!(norm_dir("C:\\Games\\", Os::Linux), "C:/Games");
        assert_eq!(norm_dir("/g///", Os::Macos), "/g");
        assert_eq!(norm_dir("", Os::Linux), "");
    }

    #[test]
    fn a_newer_schema_is_refused_before_anything_else() {
        let mut config = Config {
            version: CONFIG_SCHEMA_VERSION + 1,
            ..Config::default()
        };
        // Also invalid in other ways; the version wins.
        config.categories.push(category("", ""));
        let err = validate_with(&config, ok_pattern).unwrap_err();
        assert_eq!(err.at, None);
        assert_eq!(
            err.problem,
            ConfigProblem::NewerVersion {
                found: 2,
                supported: 1
            }
        );
        assert_eq!(
            err.to_string(),
            "config version 2 is newer than this Molt understands (1)"
        );
    }

    #[test]
    fn a_version_other_than_the_current_one_is_refused() {
        // 0 is below the first schema version: not "newer", but still not understood.
        let config = Config {
            version: 0,
            ..Config::default()
        };
        let err = validate_with(&config, ok_pattern).unwrap_err();
        assert_eq!(err.at, None);
        assert_eq!(
            err.problem,
            ConfigProblem::UnsupportedVersion {
                found: 0,
                supported: 1
            }
        );
        assert_eq!(
            err.to_string(),
            "config version 0 is not supported (this Molt reads version 1)"
        );
        // The current version is accepted.
        let current = Config::default();
        assert_eq!(current.version, 1);
        assert_eq!(validate_with(&current, ok_pattern), Ok(()));
    }

    #[test]
    fn problems_are_found_in_git_updaters_order() {
        // categories, then app categories, then each app in turn.
        let mut config = Config {
            categories: vec![category("Games", "C:/G")],
            ..Config::default()
        };
        let mut bad_category = AppDef::new(RepoRef::new("o", "a"), AppType::Installer);
        bad_category.category = Some("Nope".into());
        let mut no_owner = AppDef::new(RepoRef::new("", "b"), AppType::Installer);
        no_owner.tag_prefix = Some(" ".into());
        config.apps = vec![no_owner.clone(), bad_category];
        let err = validate_with(&config, ok_pattern).unwrap_err();
        assert_eq!(
            err.to_string(),
            "apps[1]: category \"Nope\" is not defined in \"categories\""
        );
        config.apps.pop();
        let err = validate_with(&config, ok_pattern).unwrap_err();
        assert_eq!(
            err.to_string(),
            "apps[0]: \"owner\" and \"repo\" are required"
        );
        config.apps[0].owner = "o".into();
        let err = validate_with(&config, ok_pattern).unwrap_err();
        assert_eq!(
            err.to_string(),
            "apps[0]: \"tagPrefix\" must not be empty or only spaces"
        );
        config.apps[0].tag_prefix = Some("desktop-v".into());
        assert_eq!(validate_with(&config, ok_pattern), Ok(()));
    }

    #[test]
    fn an_asset_pattern_problem_carries_the_reason() {
        let mut app = AppDef::new(RepoRef::new("o", "r"), AppType::Installer);
        app.asset = Some(AssetPattern("/(/".into()));
        let config = Config {
            apps: vec![app],
            ..Config::default()
        };
        let err = validate_with(&config, |_| Err("Unterminated group".into())).unwrap_err();
        assert_eq!(
            err.to_string(),
            "apps[0]: \"asset\" is not a valid pattern (Unterminated group)"
        );
    }

    #[test]
    fn a_slash_or_hash_in_owner_or_repo_is_refused() {
        // D8-F19: `a/b/c#portable` could never be read back from state.json.
        for (owner, repo) in [
            ("a/b", "c"),
            ("a", "b/c"),
            ("a#b", "c"),
            ("a", "c#portable"),
        ] {
            let config = Config {
                apps: vec![AppDef::new(RepoRef::new(owner, repo), AppType::Portable)],
                portable_root: Some("/apps".into()),
                ..Config::default()
            };
            let err = validate_with(&config, ok_pattern).unwrap_err();
            assert_eq!(
                err.problem,
                ConfigProblem::InvalidOwnerOrRepo,
                "{owner}/{repo}"
            );
            assert_eq!(
                err.to_string(),
                "apps[0]: \"owner\" and \"repo\" can't contain \"/\" or \"#\""
            );
        }
        // A missing name is still reported as missing, and ordinary names pass.
        let config = Config {
            apps: vec![AppDef::new(
                RepoRef::new("a-b", "c.d_e"),
                AppType::Installer,
            )],
            ..Config::default()
        };
        assert_eq!(validate_with(&config, ok_pattern), Ok(()));
    }

    #[test]
    fn an_empty_dir_is_no_pin() {
        let config = Config {
            portable_root: Some("/a///".into()),
            ..Config::default()
        };
        let mut app = AppDef::new(RepoRef::new("o", "r"), AppType::Portable);
        app.dir = Some(String::new());
        assert_eq!(effective_dir(&config, &app).as_deref(), Some("/a/r"));
    }

    #[test]
    fn an_empty_portable_root_is_unset() {
        let mut config = Config {
            portable_root: Some(String::new()),
            ..Config::default()
        };
        let app = AppDef::new(RepoRef::new("o", "r"), AppType::Portable);
        assert_eq!(portable_root_for(&config, &app), None);
        config.portable_root = Some("D:\\Apps\\".into());
        assert_eq!(portable_root_for(&config, &app), Some("D:\\Apps\\"));
        assert_eq!(
            default_portable_dir(&config, &app).as_deref(),
            Some("D:\\Apps\\r")
        );
    }

    #[test]
    fn plan_relocations_returns_a_copy_and_leaves_its_inputs_alone() {
        let old = Config {
            portable_root: Some("/a".into()),
            categories: vec![category("G", "/g")],
            apps: vec![{
                let mut app = AppDef::new(RepoRef::new("o", "r"), AppType::Portable);
                app.dir = Some("/a/r".into());
                app
            }],
            ..Config::default()
        };
        let mut new = old.clone();
        new.apps[0].category = Some("G".into());
        let (old_copy, new_copy) = (old.clone(), new.clone());
        let plan = plan_relocations(&old, &new, Os::Linux);
        assert_eq!((old, new.clone()), (old_copy, new_copy));
        assert_eq!(plan.moves.len(), 1);
        assert_eq!(plan.config.apps[0].dir, None);
        assert_eq!(new.apps[0].dir.as_deref(), Some("/a/r"));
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
