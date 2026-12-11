//! Choosing the asset to install, automatically or by hand.
//!
//! git-updater: `scoreAsset`, `pickAsset`, `assetChoices`, `resolveAsset`,
//! `assetPatternFor`, `compilePattern`, `matchAsset`, `guessKind`, `installerCmd` in
//! `src/core.js`, and the per-platform tables in `src/platform/assets.js` and
//! `src/platform/appfilter.js`. The host is always explicit (PLAN §8.2 rule 3): nothing in
//! here reads the OS, the architecture or `/etc/os-release` from the running process.
//!
//! Differences from git-updater, all listed in `docs/decisions/D8-parity-deviations.md`:
//! the host is a parameter (D8-F4), the chooser breaks ties by a fixed order instead of the
//! host's ICU collation (D8-F4), and `/regex/` patterns keep JavaScript meaning on the
//! `regex` crate (D8-K3, see [`pattern`]). Flavour stays a preference, not a filter (D8-K2).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::MoltError;
use crate::config::{AppDef, AssetPattern, ConfigError, ConfigProblem, InstallerKind};
use crate::error::ChooseAssetReason;
use crate::host::{Arch, Flavor, HostInfo, Os, OsRelease};
use crate::ids::AppType;
use crate::release::Asset;

pub mod appfilter;
pub mod pattern;
pub mod tables;

pub use pattern::PatternMatcher;
pub use tables::{linux_release_score, mac_companion_zips};

/// Compiles a glob (case-insensitive, anchored, `*` and `?`) or a `/regex/`.
/// `Err` carries a reason for `ConfigProblem::BadAssetPattern` and the chooser's live
/// validation. Regex patterns follow JavaScript semantics (D8-K3); one JavaScript accepts
/// and Molt cannot (a back-reference) is an error that says so, never a silent mismatch.
pub fn compile_pattern(pattern: &AssetPattern) -> Result<PatternMatcher, String> {
    pattern::compile(pattern.as_str())
}

fn bad_pattern(reason: String) -> MoltError {
    MoltError::Config(ConfigError {
        at: None,
        problem: ConfigProblem::BadAssetPattern { reason },
    })
}

fn choose(reason: ChooseAssetReason, available: Vec<String>) -> MoltError {
    MoltError::ChooseAsset {
        reason,
        from: None,
        to: None,
        available,
    }
}

fn names_of(assets: &[Asset]) -> Vec<String> {
    assets.iter().map(|a| a.name.clone()).collect()
}

/// The single asset a pattern matches. None or several is `MoltError::ChooseAsset`
/// (`PatternMatchesNothing` / `PatternAmbiguous`, with every asset name in `available`); a
/// pattern that does not compile is `MoltError::Config(BadAssetPattern)`.
pub fn match_asset<'a>(
    assets: &'a [Asset],
    pattern: &AssetPattern,
) -> Result<&'a Asset, MoltError> {
    let matcher = compile_pattern(pattern).map_err(bad_pattern)?;
    let hits: Vec<&Asset> = assets
        .iter()
        .filter(|a| matcher.is_match(&a.name))
        .collect();
    match hits.as_slice() {
        [one] => Ok(one),
        [] => Err(choose(
            ChooseAssetReason::PatternMatchesNothing {
                pattern: pattern.as_str().to_owned(),
            },
            names_of(assets),
        )),
        many => Err(choose(
            ChooseAssetReason::PatternAmbiguous {
                pattern: pattern.as_str().to_owned(),
                count: many.len(),
            },
            names_of(assets),
        )),
    }
}

/// `scoreAsset` with the table and architecture already chosen. `None` is `-Infinity`.
fn score_with(
    table: &tables::Table,
    name: &str,
    app_type: AppType,
    arch: Arch,
    flavor: Option<Flavor>,
    os_release: Option<&OsRelease>,
) -> Option<f64> {
    if table.rejects(name) {
        return None;
    }
    let ext_ok = match app_type {
        AppType::Installer => table.installer_ext(name),
        AppType::Portable => table.portable_ext(name),
    };
    if !ext_ok {
        return None;
    }
    // Reward naming this platform, then how well the architecture matches the machine,
    // then the format and flavour preferences, and finally the distro release. Summed in
    // git-updater's order; the integer parts are exact in an f64.
    let ints = table.os_bonus(name)
        + table.arch_score(table.arch_tokens(name), arch)
        + table.type_score(name, app_type, flavor);
    Some(f64::from(ints) + table.release_score(name, os_release))
}

/// Score of one asset name for this host and type; `None` is git-updater's `-Infinity`.
///
/// The score is an `f64` because the distro-release preference is fractional: rounding it
/// to an integer would change which of two close packages wins.
pub fn score_asset(
    name: &str,
    app_type: AppType,
    host: &HostInfo,
    flavor: Option<Flavor>,
) -> Option<f64> {
    score_with(
        tables::table(host.os),
        name,
        app_type,
        host.arch,
        flavor,
        host.os_release.as_ref(),
    )
}

/// JavaScript's `String.length`: UTF-16 code units. `pickAsset` breaks equal scores by it.
fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Auto-pick. Errors: `OnlyShipsOtherType` when only the other type fits, else
/// `ChooseAsset { NothingForPlatform }` listing the assets that were considered.
///
/// Ties on score go to the shorter name (UTF-16 length), then to the one listed first.
pub fn pick_asset<'a>(
    assets: &'a [Asset],
    app_type: AppType,
    host: &HostInfo,
    flavor: Option<Flavor>,
) -> Result<&'a Asset, MoltError> {
    let table = tables::table(host.os);
    let os_release = host.os_release.as_ref();
    // Off macOS, drop a .zip that is the companion of a .dmg: it is the macOS bundle and
    // nothing in its name says so (see `mac_companion_zips`).
    let drop = if host.os == Os::Macos {
        HashSet::new()
    } else {
        let names: Vec<&str> = assets.iter().map(|a| a.name.as_str()).collect();
        mac_companion_zips(&names)
    };
    let list: Vec<&Asset> = assets
        .iter()
        .filter(|a| !drop.contains(a.name.as_str()))
        .collect();
    let mut best: Option<(&Asset, f64)> = None;
    for a in &list {
        let Some(sc) = score_with(table, &a.name, app_type, host.arch, flavor, os_release) else {
            continue;
        };
        let better = match best {
            None => true,
            Some((b, bs)) => sc > bs || (sc == bs && js_len(&a.name) < js_len(&b.name)),
        };
        if better {
            best = Some((a, sc));
        }
    }
    if let Some((a, _)) = best {
        return Ok(a);
    }
    // If the OTHER package type would match, the app just isn't shipped this way.
    let other = app_type.other();
    if list
        .iter()
        .any(|a| score_with(table, &a.name, other, host.arch, None, os_release).is_some())
    {
        return Err(MoltError::OnlyShipsOtherType { ships: other });
    }
    Err(choose(
        ChooseAssetReason::NothingForPlatform {
            platform: table.label().to_owned(),
            app_type,
        },
        list.iter().map(|a| a.name.clone()).collect(),
    ))
}

/// The asset an app would install: its saved pattern, else auto-pick. Failures a hand
/// choice would fix come back as `ChooseAsset` (git-updater `resolveAsset`); `from`/`to`
/// are left `None` for the caller to fill. An empty saved pattern counts as none, as in
/// git-updater (`repo.asset` is falsy).
///
/// Unlike git-updater this takes the architecture from `host` (D8-F4).
pub fn resolve_asset<'a>(
    app: &AppDef,
    assets: &'a [Asset],
    host: &HostInfo,
    flavor: Option<Flavor>,
) -> Result<&'a Asset, MoltError> {
    match app.asset.as_ref().filter(|p| !p.as_str().is_empty()) {
        Some(pattern) => match_asset(assets, pattern),
        None => pick_asset(assets, app.app_type, host, flavor),
    }
}

// ---------------------------------------------------------------------------------------
// Remembering a hand choice
// ---------------------------------------------------------------------------------------

/// The characters JavaScript's `\s` and `String.prototype.trim` treat as white space.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn has_digit_dot_digit(s: &str) -> bool {
    s.as_bytes()
        .windows(3)
        .any(|w| w[0].is_ascii_digit() && w[1] == b'.' && w[2].is_ascii_digit())
}

/// The pattern a chosen file is remembered as (shared by [`asset_pattern_for`] and
/// [`asset_pattern_unchecked`]); `names` is `None` for git-updater's call without a list.
fn pattern_for(n: &str, tag: &str, names: Option<&[&str]>) -> AssetPattern {
    let looks_like_pattern =
        n.contains(['*', '?']) || (n.chars().count() > 1 && n.starts_with('/') && n.ends_with('/'));
    if looks_like_pattern {
        // Would be read as a glob or a regex; pin it with an escaped, anchored regex.
        let mut out = String::from("/^");
        for c in n.chars() {
            if ".*+?^${}()|[]\\/".contains(c) {
                out.push('\\');
            }
            out.push(c);
        }
        out.push_str("$/");
        return AssetPattern(out);
    }
    let raw = tag.trim_matches(is_js_space);
    let ver = crate::version::norm_tag(raw);
    // Longest form first: "v1.2.3" before "1.2.3", so the "v" is not left stranded.
    let mut forms: Vec<&str> = Vec::new();
    for v in [raw, ver] {
        let usable = !v.is_empty()
            && v.bytes().any(|b| b.is_ascii_digit())
            && (js_len(v) >= 3 || has_digit_dot_digit(v));
        if usable && !forms.contains(&v) {
            forms.push(v);
        }
    }
    forms.sort_by_key(|v| std::cmp::Reverse(js_len(v)));
    for v in forms {
        if !n.to_lowercase().contains(&v.to_lowercase()) {
            continue;
        }
        let pattern = pattern::replace_all_ci(n, v, "*");
        // The wildcard must not swallow a sibling: if it matches more than the chosen file
        // in THIS release, it would be ambiguous next release too.
        if let Some(names) = names {
            let hits = pattern::compile(&pattern)
                .map(|m| names.iter().filter(|x| m.is_match(x)).count())
                .unwrap_or(0);
            if hits != 1 {
                return AssetPattern(n.to_owned());
            }
        }
        return AssetPattern(pattern);
    }
    AssetPattern(n.to_owned())
}

/// The pattern a chosen file is remembered as: the release's version replaced by `*`,
/// or the exact name when that would be ambiguous (git-updater `assetPatternFor`).
///
/// A name that contains `*` or `?`, or is itself written `/.../`, is pinned as an escaped,
/// anchored `/^...$/`. The exact name is used when the version does not appear in it, is
/// too short to replace safely, or the wildcard would match any other name in `all_names`.
pub fn asset_pattern_for(name: &str, tag: &str, all_names: &[&str]) -> AssetPattern {
    pattern_for(name, tag, Some(all_names))
}

/// [`asset_pattern_for`] without the sibling check: git-updater's call with no name list.
/// Not what the chooser saves; it exists so the fixture for that call shape can run.
pub fn asset_pattern_unchecked(name: &str, tag: &str) -> AssetPattern {
    pattern_for(name, tag, None)
}

// ---------------------------------------------------------------------------------------
// The chooser
// ---------------------------------------------------------------------------------------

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

impl ChoiceStatus {
    /// The chooser's sort order: ok, unknown, rejected, other-type.
    const fn rank(self) -> u8 {
        match self {
            ChoiceStatus::Ok => 0,
            ChoiceStatus::Unknown => 1,
            ChoiceStatus::Rejected => 2,
            ChoiceStatus::OtherType => 3,
        }
    }
}

/// One file in the chooser. `score` is an `f64` (see [`score_asset`]), so this is
/// `PartialEq` only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetChoice {
    pub name: String,
    pub size: u64,
    pub score: Option<f64>,
    pub status: ChoiceStatus,
    /// What auto-pick would choose.
    pub auto: bool,
    /// What choosing this file would save as the app's `asset`.
    pub pattern: AssetPattern,
}

/// Everything the chooser shows for one app and release (git-updater `asset:choices`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

/// Files that are never the build itself: checksums, signatures, update feeds, SBOMs.
/// Hidden from the chooser (`METADATA_ASSET`).
fn is_metadata_asset(name: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i-u)\.(sha\d*|sha\d*sum|md5|sig|asc|minisig|pem|crt|cert|blockmap|ya?ml|json|txt|sbom|spdx|intoto\.jsonl|sigstore)$|^(sha\d*sums|checksums|md5sums)\b",
        )
        .expect("metadata regex")
    });
    RE.is_match(name)
}

/// The tie order for equal status and score (D8-F4): the lower-cased name compared
/// byte-wise, then the original name byte-wise. git-updater used the host's ICU
/// `localeCompare`, which depends on the machine's locale.
pub fn tie_order(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// Everything the chooser shows for this app and release.
pub fn asset_choices(
    app: &AppDef,
    tag: &str,
    assets: &[Asset],
    host: &HostInfo,
    flavor: Option<Flavor>,
) -> AssetChoices {
    let table = tables::table(host.os);
    let os_release = host.os_release.as_ref();
    let app_type = app.app_type;
    let other = app_type.other();
    let visible: Vec<&Asset> = assets
        .iter()
        .filter(|a| !a.name.is_empty() && !is_metadata_asset(&a.name))
        .collect();
    let drop = if host.os == Os::Macos {
        HashSet::new()
    } else {
        let names: Vec<&str> = visible.iter().map(|a| a.name.as_str()).collect();
        mac_companion_zips(&names)
    };
    let mut choices: Vec<AssetChoice> = visible
        .iter()
        .map(|a| {
            let dropped = drop.contains(a.name.as_str());
            let score = if dropped {
                None
            } else {
                score_with(table, &a.name, app_type, host.arch, flavor, os_release)
            };
            let status = if score.is_some() {
                ChoiceStatus::Ok
            } else if dropped || table.rejects(&a.name) {
                ChoiceStatus::Rejected
            } else if score_with(table, &a.name, other, host.arch, None, os_release).is_some() {
                ChoiceStatus::OtherType
            } else {
                ChoiceStatus::Unknown
            };
            AssetChoice {
                name: a.name.clone(),
                size: a.size,
                score,
                status,
                auto: false,
                pattern: AssetPattern(String::new()),
            }
        })
        .collect();
    let auto = pick_asset(assets, app_type, host, flavor)
        .ok()
        .map(|a| a.name.clone());
    // `(null || 0)`: a file with no score sorts as 0 within its status.
    choices.sort_by(|x, y| {
        let (xs, ys) = (x.score.unwrap_or(0.0), y.score.unwrap_or(0.0));
        x.status
            .rank()
            .cmp(&y.status.rank())
            .then_with(|| ys.total_cmp(&xs))
            .then_with(|| tie_order(&x.name, &y.name))
    });
    let all_names: Vec<&str> = assets.iter().map(|a| a.name.as_str()).collect();
    for c in &mut choices {
        c.auto = auto.as_deref() == Some(c.name.as_str());
        c.pattern = asset_pattern_for(&c.name, tag, &all_names);
    }
    let oks: Vec<f64> = choices
        .iter()
        .filter(|c| c.status == ChoiceStatus::Ok)
        .filter_map(|c| c.score)
        .collect();
    let close = oks.len() > 1 && oks[0] - oks[1] <= 1.0;
    let saved = app.asset.as_ref().filter(|p| !p.as_str().is_empty());
    let current = saved.and_then(|p| match_asset(assets, p).ok().map(|a| a.name.clone()));
    AssetChoices {
        tag: tag.to_owned(),
        app_type,
        platform: table.label().to_owned(),
        choices,
        auto,
        close,
        pattern: saved.cloned(),
        current,
    }
}

// ---------------------------------------------------------------------------------------
// Installer kinds and commands (fixtures/installer: a later work package)
// ---------------------------------------------------------------------------------------

/// Fallback installer kind from the file name when its bytes can't tell
/// (git-updater `guessKind`). Byte sniffing itself is `molt-install`'s.
///
/// `.msi`, `.pkg`, `.deb` and `.rpm` by extension (ASCII case-insensitive, like the JS `/i`
/// flag, which never folds a non-ASCII letter onto an ASCII one); anything else is `nsis`.
pub fn guess_kind(asset_name: &str) -> InstallerKind {
    let ends = |ext: &str| {
        let (name, ext) = (asset_name.as_bytes(), ext.as_bytes());
        name.len() >= ext.len() && name[name.len() - ext.len()..].eq_ignore_ascii_case(ext)
    };
    if ends(".msi") {
        InstallerKind::Msi
    } else if ends(".pkg") {
        InstallerKind::Pkg
    } else if ends(".deb") {
        InstallerKind::Deb
    } else if ends(".rpm") {
        InstallerKind::Rpm
    } else {
        InstallerKind::Nsis
    }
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
///
/// Kinds that run the downloaded file itself (`nsis`, `inno`) take the override as the whole
/// switch list; `msi` and `pkg` keep the file argument in front of it; `deb` and `rpm` append
/// the file after it. The result is an argv, never a shell string.
pub fn installer_command(
    kind: InstallerKind,
    file: &str,
    override_args: &[String],
) -> InstallerCommand {
    let owned = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let with_file_first = |lead: &[&str]| {
        let mut args = owned(lead);
        args.extend(override_args.iter().cloned());
        args
    };
    let with_file_last = || {
        let mut args = override_args.to_vec();
        args.push(file.to_owned());
        args
    };
    let overridden = !override_args.is_empty();
    let (program, args) = match kind {
        InstallerKind::Msi => (
            "msiexec".to_owned(),
            if overridden {
                with_file_first(&["/i", file])
            } else {
                owned(&["/i", file, "/qn", "/norestart"])
            },
        ),
        InstallerKind::Nsis => (
            file.to_owned(),
            if overridden {
                override_args.to_vec()
            } else {
                owned(&["/S"])
            },
        ),
        InstallerKind::Inno => (
            file.to_owned(),
            if overridden {
                override_args.to_vec()
            } else {
                owned(&["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            },
        ),
        InstallerKind::Pkg => (
            "installer".to_owned(),
            if overridden {
                with_file_first(&["-pkg", file])
            } else {
                owned(&["-pkg", file, "-target", "/"])
            },
        ),
        InstallerKind::Deb => (
            "dpkg".to_owned(),
            if overridden {
                with_file_last()
            } else {
                owned(&["-i", file])
            },
        ),
        InstallerKind::Rpm => (
            "rpm".to_owned(),
            if overridden {
                with_file_last()
            } else {
                owned(&["-U", "--quiet", file])
            },
        ),
    };
    InstallerCommand { program, args }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RepoRef;
    use crate::host::OsRelease;

    fn asset(name: &str) -> Asset {
        Asset {
            name: name.to_owned(),
            size: 7,
            download_url: format!("https://example.invalid/{name}"),
            digest: None,
        }
    }

    fn host(os: Os, arch: Arch) -> HostInfo {
        HostInfo {
            os,
            arch,
            os_release: None,
        }
    }

    fn app(t: AppType, pattern: Option<&str>) -> AppDef {
        let mut a = AppDef::new(RepoRef::new("o", "tool"), t);
        a.asset = pattern.map(|p| AssetPattern(p.to_owned()));
        a
    }

    #[test]
    fn tie_order_is_lowercase_bytes_then_original_bytes() {
        use std::cmp::Ordering::{Greater, Less};
        // `-` (0x2d) sorts before `_` (0x5f) and before digits and letters.
        assert_eq!(tie_order("a-b", "a_b"), Less);
        // Case is ignored first...
        assert_eq!(tie_order("B", "a"), Greater);
        // ...and only then breaks the tie, upper case first (byte order).
        assert_eq!(tie_order("A", "a"), Less);
        assert_eq!(tie_order("a", "a"), std::cmp::Ordering::Equal);
    }

    #[test]
    fn release_score_is_fractional_and_decides_between_close_packages() {
        let h = HostInfo {
            os: Os::Linux,
            arch: Arch::X64,
            os_release: Some(OsRelease {
                id: "ubuntu".to_owned(),
                version_id: "26.04".to_owned(),
            }),
        };
        let exact = score_asset(
            "App-1-Ubuntu-26.04-x86_64.deb",
            AppType::Installer,
            &h,
            None,
        );
        let older = score_asset(
            "App-1-Ubuntu-24.04-x86_64.deb",
            AppType::Installer,
            &h,
            None,
        );
        let a = [
            asset("App-1-Ubuntu-24.04-x86_64.deb"),
            asset("App-1-Ubuntu-26.04-x86_64.deb"),
        ];
        assert_eq!(exact, Some(4.0 + 3.0 + 1.0 + 6.0));
        assert_eq!(older, Some(4.0 + 3.0 + 1.0 + 2.0));
        let picked = pick_asset(&a, AppType::Installer, &h, None).unwrap();
        assert_eq!(picked.name, "App-1-Ubuntu-26.04-x86_64.deb");
        // A host with no release information falls back to the name length tie-break.
        assert_eq!(
            pick_asset(&a, AppType::Installer, &host(Os::Linux, Arch::X64), None)
                .unwrap()
                .name,
            "App-1-Ubuntu-24.04-x86_64.deb"
        );
    }

    #[test]
    fn flavour_is_a_preference_not_a_filter() {
        // D8-K2.
        let h = host(Os::Linux, Arch::X64);
        let only_deb = [asset("app_1.2.3_amd64.deb")];
        let rpm = pick_asset(&only_deb, AppType::Installer, &h, Some(Flavor::Rpm)).unwrap();
        assert_eq!(rpm.name, "app_1.2.3_amd64.deb");
        let only_rpm = [asset("app-1.2.3.x86_64.rpm")];
        let deb = pick_asset(&only_rpm, AppType::Installer, &h, Some(Flavor::Deb)).unwrap();
        assert_eq!(deb.name, "app-1.2.3.x86_64.rpm");
    }

    #[test]
    fn errors_have_the_o1_shapes() {
        let h = host(Os::Windows, Arch::X64);
        let only_installer = [asset("tool-x64.msi")];
        assert_eq!(
            pick_asset(&only_installer, AppType::Portable, &h, None).unwrap_err(),
            MoltError::OnlyShipsOtherType {
                ships: AppType::Installer
            }
        );
        let nothing = [asset("notes.txt")];
        assert_eq!(
            pick_asset(&nothing, AppType::Portable, &h, None).unwrap_err(),
            MoltError::ChooseAsset {
                reason: ChooseAssetReason::NothingForPlatform {
                    platform: "Windows".to_owned(),
                    app_type: AppType::Portable
                },
                from: None,
                to: None,
                available: vec!["notes.txt".to_owned()],
            }
        );
        let two = [asset("a.zip"), asset("b.zip")];
        assert!(matches!(
            match_asset(&two, &AssetPattern("*.zip".to_owned())),
            Err(MoltError::ChooseAsset {
                reason: ChooseAssetReason::PatternAmbiguous { count: 2, .. },
                ..
            })
        ));
        assert!(matches!(
            match_asset(&two, &AssetPattern("/(/".to_owned())),
            Err(MoltError::Config(_))
        ));
        // An empty saved pattern is falsy in git-updater: auto-pick applies.
        let r = resolve_asset(&app(AppType::Portable, Some("")), &two, &h, None);
        assert_eq!(r.unwrap().name, "a.zip");
    }

    #[test]
    fn chooser_reports_patterns_current_and_hides_metadata() {
        let h = host(Os::Linux, Arch::X64);
        let list = [
            asset("tool-1.2.3-linux-x86_64.tar.gz"),
            asset("tool-1.2.3-linux-x86_64.tar.gz.sha256"),
            asset("tool-1.2.3-linux-arm64.tar.gz"),
            asset("latest-linux.yml"),
            asset("tool-1.2.3.dmg"),
        ];
        let a = app(AppType::Portable, Some("tool-*-linux-arm64.tar.gz"));
        let c = asset_choices(&a, "v1.2.3", &list, &h, None);
        let names: Vec<&str> = c.choices.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "tool-1.2.3-linux-x86_64.tar.gz",
                "tool-1.2.3-linux-arm64.tar.gz",
                "tool-1.2.3.dmg"
            ]
        );
        assert_eq!(c.platform, "Linux");
        assert_eq!(c.auto.as_deref(), Some("tool-1.2.3-linux-x86_64.tar.gz"));
        assert_eq!(c.choices[0].pattern.as_str(), "tool-*-linux-x86_64.tar.gz");
        assert!(c.choices[0].auto && !c.choices[1].auto);
        assert_eq!(c.choices[2].status, ChoiceStatus::Rejected);
        assert_eq!(
            c.pattern.as_ref().map(AssetPattern::as_str),
            Some("tool-*-linux-arm64.tar.gz")
        );
        assert_eq!(c.current.as_deref(), Some("tool-1.2.3-linux-arm64.tar.gz"));
        assert_eq!(c.tag, "v1.2.3");
    }

    #[test]
    fn pattern_for_pins_names_that_look_like_patterns() {
        assert_eq!(
            asset_pattern_for("a*b.zip", "1.0.0", &["a*b.zip"]).as_str(),
            "/^a\\*b\\.zip$/"
        );
        assert_eq!(asset_pattern_for("/x/", "", &[]).as_str(), "/^\\/x\\/$/");
        // A tag that is too short to replace safely leaves the exact name.
        assert_eq!(
            asset_pattern_for("t-1.zip", "1", &["t-1.zip"]).as_str(),
            "t-1.zip"
        );
    }
}
