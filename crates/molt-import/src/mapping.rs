//! git-updater JSON -> Molt schema v1, entry by entry. Pure.
//!
//! The reading half of `validateConfig` (`src/core.js`), with each throw turned into "skip
//! this entry, say why" (D8-F1, F2, F11) or "clear this value, say why" (D8-F12), so one
//! odd entry never costs the user the other twenty-two.
//!
//! Field by field, per app (also on [`crate::map`]):
//!
//! | git-updater | Molt | Notes |
//! |---|---|---|
//! | `owner`, `repo`, `type` | same | exact `portable` / `installer` only |
//! | `category` | `category` | as written; must be defined in the source's `categories` |
//! | `prerelease` | `prerelease` | JavaScript truthiness |
//! | `tagPrefix`, `asset` | same | `asset` is cleared when Molt can't compile it |
//! | `detect`, `process` | same | an empty string is absent (`detect \|\| repo`) |
//! | `install.dir` | `dir` | dropped when it equals the derived default folder |
//! | `install.kind` / `args` / `strip` | `installerKind` / `installerArgs` / `strip` | |
//! | any other key | `extra` | other `install` keys under `extra.install` |
//!
//! Molt's own field names at the top of an entry (`dir`, `strip`, `installerKind`,
//! `installerArgs`, `skipVersion`, `paused`) are dropped rather than carried: carried in
//! `extra` they would be written twice next to the real field.

use std::collections::HashSet;
use std::path::PathBuf;

use molt_core::config::{
    AppDef, AssetPattern, Category, Config, InstallerKind, default_portable_dir, effective_dir,
    find_category, norm_dir,
};
use molt_core::host::Os;
use molt_core::state::InstalledRecord;
use molt_core::version::norm_tag;
use molt_core::{AppKey, AppType, Extra, RepoRef};
use serde_json::{Map, Value};

use crate::timefmt::parse_rfc3339;
use crate::{
    CategoryConflict, ClearedPattern, ImportPreview, ImportedApp, PortableRootConflict, RawSource,
    SkipReason, Skipped,
};

/// Keys of a git-updater entry the mapping handles itself, plus Molt's own field names
/// (see the module docs). Everything else goes to `extra`.
const HANDLED: [&str; 16] = [
    "owner",
    "repo",
    "type",
    "category",
    "prerelease",
    "tagPrefix",
    "asset",
    "detect",
    "process",
    "install",
    "dir",
    "strip",
    "installerKind",
    "installerArgs",
    "skipVersion",
    "paused",
];

/// JavaScript's `String.prototype.trim` set (also in `molt_core::config`, which keeps it
/// private).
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

/// JavaScript truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// A value as the preview shows it: a string as itself, anything else as JSON.
fn describe(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn wrong_type(field: &str) -> SkipReason {
    SkipReason::WrongFieldType {
        field: field.to_owned(),
    }
}

/// A string field that may be absent or `null`; any other type is the entry's problem.
fn opt_string(obj: &Map<String, Value>, field: &str) -> Result<Option<String>, SkipReason> {
    match obj.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(wrong_type(field)),
    }
}

// ---- categories --------------------------------------------------------------------------

fn map_categories(list: &[Value]) -> (Vec<Category>, Vec<Skipped>) {
    let mut categories = Vec::new();
    let mut skipped = Vec::new();
    let mut seen = HashSet::new();
    for (i, entry) in list.iter().enumerate() {
        let obj = entry.as_object();
        let name = obj.and_then(|o| o.get("name")).and_then(Value::as_str);
        let dir = obj.and_then(|o| o.get("dir")).and_then(Value::as_str);
        let bad = |detail: &str| Skipped {
            at: format!("categories[{i}]"),
            label: name.map(str::to_owned),
            app_type: None,
            reason: SkipReason::BadCategory {
                detail: detail.to_owned(),
            },
        };
        let (Some(obj), Some(name)) = (obj, name.filter(|n| !js_trim(n).is_empty())) else {
            skipped.push(bad("it has no name"));
            continue;
        };
        let Some(dir) = dir.filter(|d| !js_trim(d).is_empty()) else {
            skipped.push(bad("it has no folder"));
            continue;
        };
        if !seen.insert(js_trim(name).to_lowercase()) {
            skipped.push(bad("it is defined twice"));
            continue;
        }
        categories.push(Category {
            name: name.to_owned(),
            dir: dir.to_owned(),
            extra: obj
                .iter()
                .filter(|(k, _)| k.as_str() != "name" && k.as_str() != "dir")
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        });
    }
    (categories, skipped)
}

// ---- apps --------------------------------------------------------------------------------

/// One entry that made it through: the app, and the pattern that was cleared on the way.
struct Mapped {
    def: AppDef,
    cleared: Option<(String, String)>,
}

/// What the entry's `install` object holds.
#[derive(Default)]
struct Install {
    dir: Option<String>,
    kind: Option<InstallerKind>,
    args: Vec<String>,
    strip: Option<u32>,
    rest: Map<String, Value>,
}

fn read_install(obj: &Map<String, Value>, app_type: AppType) -> Result<Install, SkipReason> {
    let mut out = Install::default();
    let inst = match obj.get("install") {
        // `if (!r.install) r.install = {}`: null, false, 0 and "" all mean "nothing here".
        None => return Ok(out),
        Some(v) if !truthy(v) => return Ok(out),
        Some(Value::Object(inst)) => inst,
        Some(_) => return Err(wrong_type("install")),
    };
    match inst.get("dir") {
        None => {}
        // D8-F21: a falsy `install.dir` is no pin.
        Some(v) if !truthy(v) => {}
        Some(Value::String(s)) => out.dir = Some(s.clone()),
        Some(_) => return Err(wrong_type("install.dir")),
    }
    match inst.get("kind") {
        None => {}
        Some(v) if !truthy(v) => {}
        Some(v) => {
            // The closed set of six, matched as plain text: `toString` and `__proto__`
            // found a property on git-updater's lookup table and crashed it (D8-F1).
            let known = v.as_str().and_then(|k| {
                serde_json::from_value::<InstallerKind>(Value::String(k.into())).ok()
            });
            match known {
                Some(kind) => out.kind = Some(kind),
                // A portable entry never reads `kind`, and git-updater did not check it
                // there: the value is dropped (D8-F11).
                None if app_type == AppType::Portable => {}
                None => return Err(SkipReason::BadInstallerKind { found: describe(v) }),
            }
        }
    }
    // D8-F21: git-updater never checked `args`. Molt holds a list of strings, nothing less.
    if let Some(Value::Array(args)) = inst.get("args")
        && args.iter().all(Value::is_string)
    {
        out.args = args
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
    }
    // D8-F21: only a non-negative integer is a `strip`.
    out.strip = inst
        .get("strip")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok());
    out.rest = inst
        .iter()
        .filter(|(k, _)| !["dir", "kind", "args", "strip"].contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Ok(out)
}

fn map_app(entry: &Value, source_config: &Config) -> Result<Mapped, SkipReason> {
    let obj = entry.as_object().ok_or(SkipReason::NotAnObject)?;

    // `!r.owner || !r.repo` first, so a missing repo beats a numeric owner.
    let present = |k: &str| obj.get(k).is_some_and(truthy);
    if !present("owner") || !present("repo") {
        return Err(SkipReason::MissingOwnerOrRepo);
    }
    let name = |k: &str| match &obj[k] {
        Value::String(s) => Ok(s.clone()),
        _ => Err(wrong_type(k)),
    };
    let (owner, repo) = (name("owner")?, name("repo")?);
    // D8-F19: `owner/repo#type` is the key everywhere, including state.json's map.
    if [&owner, &repo].iter().any(|n| n.contains(['/', '#'])) {
        return Err(SkipReason::InvalidOwnerOrRepo);
    }

    let app_type = match obj.get("type") {
        Some(Value::String(t)) if t == "portable" => AppType::Portable,
        Some(Value::String(t)) if t == "installer" => AppType::Installer,
        other => {
            return Err(SkipReason::BadType {
                found: other.map(describe).unwrap_or_default(),
            });
        }
    };

    let category = opt_string(obj, "category")?;
    if let Some(name) = &category
        && find_category(source_config, name).is_none()
    {
        return Err(SkipReason::UnknownCategory { name: name.clone() });
    }

    // D8-F2: an empty or whitespace-only prefix would match nothing useful.
    let tag_prefix = opt_string(obj, "tagPrefix")?;
    if tag_prefix.as_deref().is_some_and(|p| js_trim(p).is_empty()) {
        return Err(SkipReason::EmptyTagPrefix);
    }

    let asset = opt_string(obj, "asset")?;
    let install = read_install(obj, app_type)?;

    let mut def = AppDef::new(RepoRef::new(owner, repo), app_type);
    def.category = category;
    def.prerelease = obj.get("prerelease").is_some_and(truthy);
    def.tag_prefix = tag_prefix;

    // D8-F12: a pattern Molt can't compile is cleared; the app stays on auto-pick.
    let mut cleared = None;
    if let Some(pattern) = asset {
        match molt_core::assets::compile_pattern(&AssetPattern(pattern.clone())) {
            Ok(_) => def.asset = Some(AssetPattern(pattern)),
            Err(reason) => cleared = Some((pattern, reason)),
        }
    }

    let text = |k: &str| {
        obj.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    // D8-F21: an empty or non-string `detect`/`process` is dropped (the default applies).
    def.detect = text("detect");
    def.process = text("process");

    def.dir = install.dir;
    def.strip = install.strip;
    def.installer_kind = install.kind;
    def.installer_args = install.args;
    // A pin that only repeats the derived folder isn't a choice anyone made (git-updater
    // wrote it that way, `planRelocations`), and would stop the app following its
    // category. Case-sensitive on purpose: a pin that differs only by case may be a real
    // one on Windows, and keeping it is harmless.
    if let Some(pin) = &def.dir {
        let repeats_default = default_portable_dir(source_config, &def)
            .is_some_and(|d| norm_dir(&d, Os::Linux) == norm_dir(pin, Os::Linux));
        if repeats_default {
            def.dir = None;
        }
    }

    let mut extra: Extra = obj
        .iter()
        .filter(|(k, _)| !HANDLED.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if !install.rest.is_empty() {
        extra.insert("install".to_owned(), Value::Object(install.rest));
    }
    def.extra = extra;

    Ok(Mapped { def, cleared })
}

// ---- state -------------------------------------------------------------------------------

/// The portable app's install record from git-updater's `state.json` (`{ "<key>": {tag,
/// version, assetName, installedAt, files} }`). The key is matched ignoring case (D8-F9);
/// the redundant `repo` and `type` are dropped, `installedAt` becomes Unix ms.
///
/// `runner.js` reads `version` and `tag` separately, so either alone is enough: the other
/// is derived from it.
fn installed_record(state: &Value, key: &AppKey) -> Option<InstalledRecord> {
    let map = state.as_object()?;
    let wanted = key.to_string();
    let record = map.get(&wanted).or_else(|| {
        map.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&wanted))
            .map(|(_, v)| v)
    })?;
    let rec = record.as_object()?;
    let text = |k: &str| {
        rec.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let (tag, version) = match (text("tag"), text("version")) {
        (Some(tag), Some(version)) => (tag, version),
        (Some(tag), None) => {
            let version = norm_tag(&tag).to_owned();
            (tag, version)
        }
        (None, Some(version)) => (version.clone(), version),
        (None, None) => return None,
    };
    Some(InstalledRecord {
        tag,
        version,
        asset_name: text("assetName"),
        installed_at: rec
            .get("installedAt")
            .and_then(Value::as_str)
            .and_then(parse_rfc3339),
        files: match rec.get("files") {
            Some(Value::Array(files)) => files
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        },
        extra: rec
            .iter()
            .filter(|(k, _)| {
                ![
                    "repo",
                    "type",
                    "tag",
                    "version",
                    "assetName",
                    "installedAt",
                    "files",
                ]
                .contains(&k.as_str())
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    })
}

// ---- the preview -------------------------------------------------------------------------

pub fn map(raw: &RawSource, existing: &Config) -> ImportPreview {
    let empty = Map::new();
    let root = raw.config.as_object().unwrap_or(&empty);
    let list = |k: &str| match root.get(k) {
        Some(Value::Array(a)) => a.as_slice(),
        _ => &[],
    };

    let portable_root = root
        .get("portableRoot")
        .and_then(Value::as_str)
        .filter(|r| !r.is_empty())
        .map(str::to_owned);
    let (categories, mut skipped) = map_categories(list("categories"));

    // What git-updater itself would resolve folders against: its root and its categories.
    let source_config = Config {
        portable_root: portable_root.clone(),
        categories: categories.clone(),
        ..Config::default()
    };

    let mut apps = Vec::new();
    let mut cleared_patterns = Vec::new();
    let mut seen: HashSet<AppKey> = HashSet::new();
    for (i, entry) in list("repos").iter().enumerate() {
        let at = format!("repos[{i}]");
        let obj = entry.as_object();
        let written = |k: &str| obj.and_then(|o| o.get(k)).and_then(Value::as_str);
        let label = match (written("owner"), written("repo")) {
            (Some(o), Some(r)) if !o.is_empty() && !r.is_empty() => Some(format!("{o}/{r}")),
            _ => None,
        };
        let app_type = written("type").and_then(|t| t.parse::<AppType>().ok());
        let skip = |reason| Skipped {
            at: at.clone(),
            label: label.clone(),
            app_type,
            reason,
        };

        let mapped = match map_app(entry, &source_config) {
            Ok(m) => m,
            Err(reason) => {
                skipped.push(skip(reason));
                continue;
            }
        };
        let key = mapped.def.key();
        // D8-F2 and F9: the same owner/repo#type twice, ignoring case. The first stays.
        if !seen.insert(key.clone()) {
            skipped.push(skip(SkipReason::Duplicate { key }));
            continue;
        }
        if let Some((pattern, reason)) = mapped.cleared {
            cleared_patterns.push(ClearedPattern {
                at,
                label,
                pattern,
                reason,
            });
        }
        let installed = (key.app_type == AppType::Portable)
            .then(|| installed_record(&raw.state, &key))
            .flatten();
        let source_dir = (key.app_type == AppType::Portable)
            .then(|| effective_dir(&source_config, &mapped.def))
            .flatten()
            .map(PathBuf::from);
        apps.push(ImportedApp {
            source_dir,
            already_present: existing.apps.iter().any(|a| a.key() == key),
            installed,
            def: mapped.def,
        });
    }

    let same_dir = |a: &str, b: &str| norm_dir(a, Os::Linux) == norm_dir(b, Os::Linux);
    let category_conflicts = categories
        .iter()
        .filter_map(|c| {
            let molt = find_category(existing, &c.name)?;
            (!same_dir(&molt.dir, &c.dir)).then(|| CategoryConflict {
                name: molt.name.clone(),
                molt_dir: molt.dir.clone(),
                git_updater_dir: c.dir.clone(),
            })
        })
        .collect();
    let portable_root_conflict = match (&existing.portable_root, &portable_root) {
        (Some(molt), Some(gu)) if !molt.is_empty() && !same_dir(molt, gu) => {
            Some(PortableRootConflict {
                molt: molt.clone(),
                git_updater: gu.clone(),
            })
        }
        _ => None,
    };

    let flag = |k: &str| root.get(k).is_some_and(truthy);
    ImportPreview {
        source: raw.source.clone(),
        portable_root,
        categories,
        apps,
        skipped,
        cleared_patterns,
        category_conflicts,
        portable_root_conflict,
        check_on_open: flag("checkOnOpen"),
        self_update_prerelease: flag("selfUpdatePrerelease"),
        token_reentry_needed: raw.token_file_present,
    }
}
