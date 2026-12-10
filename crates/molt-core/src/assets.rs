//! Choosing the asset to install, automatically or by hand.
//!
//! git-updater: `scoreAsset`, `pickAsset`, `assetChoices`, `resolveAsset`,
//! `assetPatternFor`, `compilePattern`, `matchAsset`, `guessKind`, `installerCmd` in
//! `src/core.js`, and the per-platform tables in `src/platform/assets.js` and
//! `src/platform/appfilter.js`. Bodies land in WP-S2; the host is always explicit.

// Signatures are the O1 contract; bodies are `todo!()` until their work package lands.
// Remove this allow with the last `todo!()` in this module.
#![allow(unused_variables)]

use serde::{Deserialize, Serialize};

use crate::MoltError;
use crate::config::{AppDef, AssetPattern, InstallerKind};
use crate::host::{Flavor, HostInfo};
use crate::ids::AppType;
use crate::release::Asset;

/// A compiled [`AssetPattern`]. Opaque so WP-S2 can choose the matcher (`regex`,
/// `globset`) without changing the API.
#[derive(Debug, Clone)]
pub struct PatternMatcher {
    _private: (),
}

impl PatternMatcher {
    pub fn is_match(&self, asset_name: &str) -> bool {
        todo!("WP-S2")
    }
}

/// Compiles a glob (case-insensitive, anchored, `*` and `?`) or a `/regex/`.
/// `Err` carries a reason for `ConfigProblem::BadAssetPattern` and the chooser's live
/// validation.
pub fn compile_pattern(pattern: &AssetPattern) -> Result<PatternMatcher, String> {
    todo!("WP-S2: port core.compilePattern")
}

/// The single asset a pattern matches; none or several is `MoltError::ChooseAsset`.
pub fn match_asset<'a>(
    assets: &'a [Asset],
    pattern: &AssetPattern,
) -> Result<&'a Asset, MoltError> {
    todo!("WP-S2: port core.matchAsset")
}

/// Score of one asset name for this host and type; `None` is git-updater's `-Infinity`.
pub fn score_asset(
    name: &str,
    app_type: AppType,
    host: &HostInfo,
    flavor: Option<Flavor>,
) -> Option<i32> {
    todo!("WP-S2: port core.scoreAsset + platform/assets.js tables")
}

/// Auto-pick. Errors: `OnlyShipsOtherType` when only the other type fits, else
/// `ChooseAsset { NothingForPlatform }`.
pub fn pick_asset<'a>(
    assets: &'a [Asset],
    app_type: AppType,
    host: &HostInfo,
    flavor: Option<Flavor>,
) -> Result<&'a Asset, MoltError> {
    todo!("WP-S2: port core.pickAsset")
}

/// The asset an app would install: its saved pattern, else auto-pick. Failures a hand
/// choice would fix come back as `ChooseAsset` (git-updater `resolveAsset`); `from`/`to`
/// are left `None` for the caller to fill.
pub fn resolve_asset<'a>(
    app: &AppDef,
    assets: &'a [Asset],
    host: &HostInfo,
    flavor: Option<Flavor>,
) -> Result<&'a Asset, MoltError> {
    todo!("WP-S2: port core.resolveAsset")
}

/// The pattern a chosen file is remembered as: the release's version replaced by `*`,
/// or the exact name when that would be ambiguous (git-updater `assetPatternFor`).
pub fn asset_pattern_for(name: &str, tag: &str, all_names: &[&str]) -> AssetPattern {
    todo!("WP-S2: port core.assetPatternFor")
}

/// How the chooser classifies one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChoiceStatus {
    /// Accepted for this platform and type; `score` ranks it.
    Ok,
    /// Fits the other type.
    OtherType,
    /// Nothing marks it as a build for this platform. Selectable, with a warning.
    Unknown,
    /// Named for another platform, or source/debug. Selectable, warned harder.
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetChoice {
    pub name: String,
    pub size: u64,
    pub score: Option<i32>,
    pub status: ChoiceStatus,
    /// What auto-pick would choose.
    pub auto: bool,
    /// What choosing this file would save as the app's `asset`.
    pub pattern: AssetPattern,
}

/// Everything the chooser shows for one app and release (git-updater `asset:choices`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetChoices {
    pub tag: String,
    pub app_type: AppType,
    /// Platform label for copy ("Windows").
    pub platform: String,
    /// Sorted: ok by score, unknown, rejected, other-type. Metadata files are hidden.
    pub choices: Vec<AssetChoice>,
    /// Name auto-pick would choose, if any.
    pub auto: Option<String>,
    /// Another ok asset scores within a point of the auto pick: close to a coin flip.
    pub close: bool,
    /// The app's saved pattern, and what it matches in this release.
    pub pattern: Option<AssetPattern>,
    pub current: Option<String>,
}

pub fn asset_choices(
    app: &AppDef,
    tag: &str,
    assets: &[Asset],
    host: &HostInfo,
    flavor: Option<Flavor>,
) -> AssetChoices {
    todo!("WP-S2: port core.assetChoices + per-choice assetPatternFor")
}

/// Fallback installer kind from the file name when its bytes can't tell
/// (git-updater `guessKind`). Byte sniffing itself is `molt-install`'s.
pub fn guess_kind(asset_name: &str) -> InstallerKind {
    todo!("WP-S2: port core.guessKind")
}

/// What to spawn for a silent install: an argv, never a shell string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallerCommand {
    pub program: String,
    pub args: Vec<String>,
}

/// git-updater `installerCmd` / `INSTALLER_SWITCHES`. Non-empty `override_args` replace the
/// default switches; kinds that hand the file to a system tool keep the file argument.
pub fn installer_command(
    kind: InstallerKind,
    file: &str,
    override_args: &[String],
) -> InstallerCommand {
    todo!("WP-S2: port core.installerCmd")
}
