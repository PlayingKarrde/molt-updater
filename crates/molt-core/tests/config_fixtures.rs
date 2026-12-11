//! Golden-fixture tests for WP-S3: `fixtures/config/*.json` against `molt_core::config` and
//! `molt_core::outcome::build_summary`.
//!
//! # The fixtures are git-updater's JavaScript shape, Molt's schema is v1
//!
//! Every fixture input is mapped to a v1 [`Config`] the way the importer would map it
//! (`map_config` / `map_app` below), and the fixture's expected result is compared **by
//! meaning**: which entry is wrong, and why. The mapping:
//!
//! | git-updater | Molt v1 |
//! |---|---|
//! | `repos` | `apps` (`version: 1` added) |
//! | `install.dir`, `install.kind`, `install.args`, `install.strip` | `dir`, `installerKind`, `installerArgs`, `strip` |
//! | `portableRoot: ""`, `install.dir: ""` or `null` | absent |
//! | `categories: null` | no categories |
//! | `tagPrefix`/`asset`/`category: null` | absent |
//! | a missing or blank `owner`/`repo` | `""` (so `validate` reports `MissingOwnerOrRepo`) |
//! | a category with no/non-string `name` or `dir`, or a `null` category | `""` there |
//! | a numeric `category` (`5`) | `"5"` (git-updater reports it as `category "5"`) |
//! | every other key | kept in `extra` (unknown fields survive) |
//!
//! Some JS-shape values cannot exist in a typed v1 `Config`: serde refuses them when the
//! file is read. The adapter then **skips** the entry, as the importer (S21) does for
//! `import.skip.*` in `docs/ux/copy.md`, and the test compares the fixture's error with
//! the skip reason (same entry, same reason) instead of with a `ConfigProblem`. For every
//! skip the test also proves the refusal is real: the entry written out in v1 form fails
//! `serde_json::from_value::<AppDef>`. The skip reasons are `NotAnObject` (a `null` entry),
//! `BadType`, `OwnerOrRepoNotString`, `BadInstallerKind` (outside the closed set of six),
//! and `WrongFieldType` (`tagPrefix`, `asset`).
//!
//! Where the fixture's JS expectation and Molt's behaviour differ on purpose, the case is
//! overridden here with a comment citing its D8 ID (grep `D8-`). `D8-F7` (purity) is handled
//! for every case at once: `validate`/`plan_relocations` never edit their input, so the
//! fixture's `inputAfter`/`newConfigAfter` are compared against `effective_dir` and the
//! plan's returned config instead.
//!
//! Mapping decisions that are *not* D8 rows (listed in the PR):
//! - `validateConfig` accepted a portable entry with an unknown `install.kind`, and a
//!   non-array `install.args`, because it only checks what it uses. A typed v1 entry can't
//!   hold either, so the adapter drops the value (it has no effect on a portable app).
//!   The importer has to do the same, or skip the entry.
//! - `"repos" array is required`: Molt's `apps` defaults to empty, so a missing list is
//!   valid there (`missing_apps_list_is_valid_in_molt`). A list of the wrong type is still
//!   refused by serde. The importer rejects a file with no `repos` (`import.badFile`).
//! - `find_category` takes a `&str`; a non-string category (`5`) can't be passed, and the
//!   adapter answers `None` itself, which is also git-updater's answer.
//! - `asset` pattern validity is `assets::compile_pattern`'s: the `validateConfig` cases run
//!   through the real `validate`, which calls it.

use std::path::PathBuf;

use molt_core::MoltError;
use molt_core::config::{
    AppDef, Category, Config, ConfigError, ConfigProblem, Relocation, default_portable_dir,
    effective_dir, find_category, plan_relocations, portable_root_for, resolve_portable_dir,
    validate, validate_categories,
};
use molt_core::error::{ChooseAssetReason, RunningCheck, WindowReason};
use molt_core::host::Os;
use molt_core::ids::{AppKey, AppType, RepoRef};
use molt_core::outcome::{AppResult, Outcome, RetypeNotice, build_summary};
use molt_core::release::Verification;
use serde_json::{Map, Value, json};

// ---------------------------------------------------------------------------------------
// Fixture loading and the "every case ran" count
// ---------------------------------------------------------------------------------------

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn read_json(rel: &str) -> Value {
    let path = fixtures_dir().join(rel);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("can't read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{} isn't JSON: {e}", path.display()))
}

/// The case list of `fixtures/config/<name>.json`, after checking that the file, the
/// index and the count this test was written against all agree.
fn cases(name: &str, expected: usize) -> Vec<Value> {
    let rel = format!("config/{name}.json");
    let index = read_json("index.json");
    let entry = index["fixtures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == rel.as_str())
        .unwrap_or_else(|| panic!("{rel} is not in fixtures/index.json"));
    let in_index = entry["cases"].as_u64().unwrap() as usize;
    let file = read_json(&rel);
    let in_file = file["cases"].as_array().unwrap().clone();
    assert_eq!(in_file.len(), in_index, "{rel}: file vs index.json");
    assert_eq!(in_index, expected, "{rel}: index.json vs this test");
    in_file
}

fn ctx(name: &str, case: &Value) -> String {
    format!("{name}: {}", case["name"].as_str().unwrap_or("?"))
}

// ---------------------------------------------------------------------------------------
// The importer's analogue: git-updater JSON -> Molt v1
// ---------------------------------------------------------------------------------------

const INSTALLER_KINDS: [&str; 6] = ["msi", "nsis", "inno", "pkg", "deb", "rpm"];

/// Why an entry can't be carried into a typed v1 config (the importer skips it).
#[derive(Debug, Clone, PartialEq)]
enum Skip {
    /// A `null` (or non-object) entry. D8-F1.
    NotAnObject,
    /// `type` is missing, or not `portable`/`installer`.
    BadType,
    /// A JSON number (or other non-string) as `owner` or `repo`. D8-F2.
    OwnerOrRepoNotString,
    /// An installer kind outside `msi nsis inno pkg deb rpm`.
    BadInstallerKind,
    /// A field of the wrong JSON type that git-updater's validation also rejects.
    WrongFieldType(&'static str),
}

/// Why a whole file can't become a v1 config.
#[derive(Debug, Clone, PartialEq)]
enum Reject {
    NotAnObject,
    AppListMissing,
    AppListNotArray,
    CategoriesNotArray,
}

struct Mapped {
    config: Config,
    /// For each `config.apps[i]`, the index of its entry in the JS `repos`.
    js_index: Vec<usize>,
    skipped: Vec<(usize, Skip)>,
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn map_app(js: &Value) -> Result<AppDef, Skip> {
    let obj = js.as_object().ok_or(Skip::NotAnObject)?;
    let mut out = Map::new();

    for key in ["owner", "repo"] {
        match obj.get(key) {
            None => {
                out.insert(key.into(), json!(""));
            }
            Some(v) if !truthy(v) => {
                out.insert(key.into(), json!(""));
            }
            Some(Value::String(s)) => {
                out.insert(key.into(), json!(s));
            }
            Some(_) => return Err(Skip::OwnerOrRepoNotString),
        }
    }
    let app_type = match obj.get("type").and_then(Value::as_str) {
        Some(t @ ("portable" | "installer")) => t,
        _ => return Err(Skip::BadType),
    };
    out.insert("type".into(), json!(app_type));

    match obj.get("category") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) => {
            out.insert("category".into(), json!(s));
        }
        Some(Value::Number(n)) => {
            out.insert("category".into(), json!(n.to_string()));
        }
        Some(_) => return Err(Skip::WrongFieldType("category")),
    }
    if obj.get("prerelease").is_some_and(truthy) {
        out.insert("prerelease".into(), json!(true));
    }
    for (key, label) in [("tagPrefix", "tagPrefix"), ("asset", "asset")] {
        match obj.get(key) {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) => {
                out.insert(key.into(), json!(s));
            }
            Some(_) => return Err(Skip::WrongFieldType(label)),
        }
    }
    for key in ["detect", "process"] {
        if let Some(Value::String(s)) = obj.get(key) {
            out.insert(key.into(), json!(s));
        }
    }

    match obj.get("install") {
        None | Some(Value::Null) => {}
        Some(Value::Object(install)) => {
            match install.get("dir") {
                None => {}
                Some(v) if !truthy(v) => {}
                Some(Value::String(s)) => {
                    out.insert("dir".into(), json!(s));
                }
                Some(_) => return Err(Skip::WrongFieldType("install.dir")),
            }
            match install.get("kind") {
                None => {}
                Some(v) if !truthy(v) => {}
                Some(Value::String(k)) if INSTALLER_KINDS.contains(&k.as_str()) => {
                    out.insert("installerKind".into(), json!(k));
                }
                Some(_) if app_type == "installer" => return Err(Skip::BadInstallerKind),
                // A portable entry never reads `kind`, and git-updater did not check it.
                Some(_) => {}
            }
            // git-updater never validated `args`; a typed v1 entry holds only a list of
            // strings, so anything else is dropped.
            if let Some(Value::Array(args)) = install.get("args") {
                if args.iter().all(Value::is_string) {
                    out.insert("installerArgs".into(), Value::Array(args.clone()));
                }
            }
            if let Some(n) = install.get("strip").and_then(Value::as_u64) {
                out.insert("strip".into(), json!(n));
            }
            let rest: Map<String, Value> = install
                .iter()
                .filter(|(k, _)| !["dir", "kind", "args", "strip"].contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if !rest.is_empty() {
                out.insert("install".into(), Value::Object(rest));
            }
        }
        Some(_) => return Err(Skip::WrongFieldType("install")),
    }

    for (k, v) in obj {
        let known = [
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
        ];
        if !known.contains(&k.as_str()) {
            out.insert(k.clone(), v.clone());
        }
    }
    Ok(serde_json::from_value(Value::Object(out.clone()))
        .unwrap_or_else(|e| panic!("adapter produced an invalid v1 app {out:?}: {e}")))
}

/// What the entry would look like in a v1 file with nothing coerced or dropped: just the
/// renames and the flattening. Used to show serde refuses what the adapter skipped.
fn literal_v1_entry(js: &Value) -> Value {
    let Some(obj) = js.as_object() else {
        return js.clone();
    };
    let mut out = obj.clone();
    if let Some(Value::Object(install)) = out.remove("install") {
        for (from, to) in [
            ("dir", "dir"),
            ("kind", "installerKind"),
            ("args", "installerArgs"),
            ("strip", "strip"),
        ] {
            if let Some(v) = install.get(from) {
                out.insert(to.into(), v.clone());
            }
        }
    }
    Value::Object(out)
}

fn map_categories(js: &Value) -> Result<Vec<Value>, Reject> {
    match js.get("categories") {
        None | Some(Value::Null) => Ok(vec![]),
        Some(Value::Array(list)) => Ok(list
            .iter()
            .map(|c| {
                let mut out = Map::new();
                let obj = c.as_object();
                for key in ["name", "dir"] {
                    let s = obj
                        .and_then(|o| o.get(key))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    out.insert(key.into(), json!(s));
                }
                if let Some(o) = obj {
                    for (k, v) in o {
                        if k != "name" && k != "dir" {
                            out.insert(k.clone(), v.clone());
                        }
                    }
                }
                Value::Object(out)
            })
            .collect()),
        Some(_) => Err(Reject::CategoriesNotArray),
    }
}

/// `apps_required`: git-updater's `validateConfig` refuses a config with no `repos`
/// array; `planRelocations` and the folder helpers read a missing one as empty.
fn map_config(js: &Value, apps_required: bool) -> Result<Mapped, Reject> {
    let obj = js.as_object().ok_or(Reject::NotAnObject)?;
    let list: Vec<Value> = match obj.get("repos") {
        Some(Value::Array(list)) => list.clone(),
        None | Some(Value::Null) if !apps_required => vec![],
        None => return Err(Reject::AppListMissing),
        Some(_) => return Err(Reject::AppListNotArray),
    };
    let categories = map_categories(js)?;

    let mut apps = vec![];
    let mut js_index = vec![];
    let mut skipped = vec![];
    for (i, entry) in list.iter().enumerate() {
        match map_app(entry) {
            Ok(app) => {
                apps.push(serde_json::to_value(&app).unwrap());
                js_index.push(i);
            }
            Err(skip) => {
                // Molt's types refuse the entry as written. Prove it.
                let literal = literal_v1_entry(entry);
                assert!(
                    serde_json::from_value::<AppDef>(literal.clone()).is_err(),
                    "{skip:?}: serde accepted {literal}"
                );
                skipped.push((i, skip));
            }
        }
    }

    let mut doc = Map::new();
    doc.insert("version".into(), json!(1));
    if let Some(root) = obj.get("portableRoot").and_then(Value::as_str) {
        if !root.is_empty() {
            doc.insert("portableRoot".into(), json!(root));
        }
    }
    if !categories.is_empty() {
        doc.insert("categories".into(), Value::Array(categories));
    }
    doc.insert("apps".into(), Value::Array(apps));
    for (k, v) in obj {
        if !["repos", "categories", "portableRoot"].contains(&k.as_str()) {
            doc.insert(k.clone(), v.clone());
        }
    }
    let config = serde_json::from_value(Value::Object(doc.clone()))
        .unwrap_or_else(|e| panic!("adapter produced an invalid v1 config {doc:?}: {e}"));
    Ok(Mapped {
        config,
        js_index,
        skipped,
    })
}

/// Config for the folder helpers: only `portableRoot` and `categories` matter, and git-updater
/// accepted a `null` config there (D8-F8 concerns only the root).
fn paths_config(js: &Value) -> Config {
    if js.is_null() {
        return Config::default();
    }
    map_config(js, false).unwrap().config
}

/// The app a folder-helper fixture passes: often just `{ category?, repo }`.
fn paths_app(js: &Value) -> AppDef {
    let mut app = AppDef::new(
        RepoRef::new(
            js.get("owner").and_then(Value::as_str).unwrap_or("o"),
            js["repo"].as_str().unwrap(),
        ),
        AppType::Portable,
    );
    app.category = js
        .get("category")
        .and_then(Value::as_str)
        .map(str::to_owned);
    app
}

// ---------------------------------------------------------------------------------------
// Reading git-updater's error message as (where, why)
// ---------------------------------------------------------------------------------------

/// What a git-updater error message means, in Molt's terms.
#[derive(Debug, PartialEq)]
enum Meaning {
    /// `validate` returns this exact error.
    Problem(ConfigError),
    /// `repos[js_index]` can't be carried over into v1; the importer's skip reason is this.
    Skipped(usize, Skip),
    /// An asset pattern that doesn't compile (the reason's wording is the engine's).
    BadAsset(usize),
    Rejected,
}

fn index_in(s: &str, open: &str) -> (usize, String) {
    let rest = s.strip_prefix(open).unwrap();
    let (n, rest) = rest.split_once("]: ").unwrap();
    (n.parse().unwrap(), rest.to_owned())
}

fn at_apps(m: &Mapped, js_i: usize) -> String {
    let rust_i = m
        .js_index
        .iter()
        .position(|&j| j == js_i)
        .unwrap_or_else(|| panic!("repos[{js_i}] was skipped by the adapter"));
    format!("apps[{rust_i}]")
}

fn problem(at: String, problem: ConfigProblem) -> Meaning {
    Meaning::Problem(ConfigError {
        at: Some(at),
        problem,
    })
}

fn meaning(msg: &str, js: &Value, m: Option<&Mapped>) -> Meaning {
    if msg == "config: \"repos\" array is required"
        || msg == "config: \"categories\" must be an array"
    {
        return Meaning::Rejected;
    }
    if msg.starts_with("Cannot read properties of null") {
        let i = js["repos"]
            .as_array()
            .unwrap()
            .iter()
            .position(Value::is_null)
            .unwrap();
        return Meaning::Skipped(i, Skip::NotAnObject);
    }
    let m = m.expect("a located error needs a mapped config");
    if msg.starts_with("categories[") {
        let (i, rest) = index_in(msg, "categories[");
        assert_eq!(rest, "\"name\" is required");
        return problem(
            format!("categories[{i}]"),
            ConfigProblem::CategoryNameMissing,
        );
    }
    if let Some(rest) = msg.strip_prefix("category \"") {
        let cats = &m.config.categories;
        if let Some(name) = rest.strip_suffix("\" needs a folder (\"dir\")") {
            let i = cats.iter().position(|c| c.name == name).unwrap();
            return problem(
                format!("categories[{i}]"),
                ConfigProblem::CategoryDirMissing { name: name.into() },
            );
        }
        let name = rest.strip_suffix("\" is defined twice").unwrap();
        let i = cats.iter().rposition(|c| c.name == name).unwrap();
        return problem(
            format!("categories[{i}]"),
            ConfigProblem::CategoryDuplicate { name: name.into() },
        );
    }
    let (js_i, rest) = index_in(msg, "repos[");
    let skipped_as = |skip: Skip| {
        m.skipped
            .iter()
            .any(|(i, s)| *i == js_i && *s == skip)
            .then_some(Meaning::Skipped(js_i, skip))
    };
    if let Some(name) = rest
        .strip_prefix("category \"")
        .and_then(|r| r.strip_suffix("\" is not defined in \"categories\""))
    {
        return problem(
            at_apps(m, js_i),
            ConfigProblem::UnknownCategory { name: name.into() },
        );
    }
    match rest.as_str() {
        "\"owner\" and \"repo\" are required" => {
            problem(at_apps(m, js_i), ConfigProblem::MissingOwnerOrRepo)
        }
        "\"type\" must be \"portable\" or \"installer\"" => Meaning::Skipped(js_i, Skip::BadType),
        "\"tagPrefix\" must be a non-empty string" => skipped_as(Skip::WrongFieldType("tagPrefix"))
            .unwrap_or_else(|| problem(at_apps(m, js_i), ConfigProblem::EmptyTagPrefix)),
        "install.kind must be one of msi, nsis, inno, pkg, deb, rpm" => {
            Meaning::Skipped(js_i, Skip::BadInstallerKind)
        }
        "portable requires install.dir, a category, or a top-level portableRoot" => {
            problem(at_apps(m, js_i), ConfigProblem::NoPortableFolder)
        }
        r if r.starts_with("\"asset\" is not a valid pattern (") => {
            skipped_as(Skip::WrongFieldType("asset")).unwrap_or(Meaning::BadAsset(js_i))
        }
        other => panic!("unrecognised git-updater message: {msg} ({other})"),
    }
}

// ---------------------------------------------------------------------------------------
// validateConfig and validateCategories
// ---------------------------------------------------------------------------------------

type ValidateFn<'a> = &'a dyn Fn(&Config) -> Result<(), ConfigError>;

/// Checks one error case. `Meaning::BadAsset` is compared by kind (and by reason when the
/// fixture's message is not the engine's own).
fn check_error(label: &str, case: &Value, js: &Value, validate_fn: ValidateFn) {
    let err = &case["error"];
    let msg = err["message"].as_str().unwrap();
    let engine_specific = err["messageIsEngineSpecific"] == true;
    let mapped = map_config(js, true);
    let m = mapped.as_ref().ok();
    let want = meaning(msg, js, m);
    let Some(m) = m else {
        assert_eq!(want, Meaning::Rejected, "{label}");
        return;
    };
    // D8-F7: the input is a shared reference and comes back untouched.
    let before = m.config.clone();
    let got = validate_fn(&m.config);
    assert_eq!(m.config, before, "{label}: validate changed its input");
    match want {
        Meaning::Problem(expected) => assert_eq!(got, Err(expected), "{label}"),
        Meaning::Skipped(js_i, skip) => {
            assert!(
                m.skipped.contains(&(js_i, skip.clone())),
                "{label}: repos[{js_i}] should be skipped as {skip:?}, skipped = {:?}",
                m.skipped
            );
            assert_eq!(got, Ok(()), "{label}: the rest of the config is valid");
        }
        Meaning::BadAsset(js_i) => {
            let e = got.expect_err(label);
            assert_eq!(e.at.as_deref(), Some(at_apps(m, js_i).as_str()), "{label}");
            let ConfigProblem::BadAssetPattern { reason } = e.problem else {
                panic!("{label}: wanted BadAssetPattern, got {:?}", e.problem);
            };
            if !engine_specific {
                let expected = msg
                    .strip_suffix(')')
                    .and_then(|s| s.split_once("is not a valid pattern ("))
                    .unwrap()
                    .1;
                assert_eq!(reason, expected, "{label}");
            }
        }
        Meaning::Rejected => panic!("{label}: the file mapped, so it can't be rejected"),
    }
}

/// Checks one success case: valid, input untouched, and every other field of the fixture's
/// `output` is what Molt holds; the folder git-updater filled into `install.dir` is
/// `effective_dir` (D8-F7).
fn check_success(label: &str, js_in: &Value, js_out: &Value, validate_fn: ValidateFn) {
    let m = map_config(js_in, true).unwrap_or_else(|r| panic!("{label}: rejected {r:?}"));
    assert!(m.skipped.is_empty(), "{label}: skipped {:?}", m.skipped);
    let before = m.config.clone();
    assert_eq!(validate_fn(&m.config), Ok(()), "{label}");
    assert_eq!(m.config, before, "{label}: validate changed its input");

    let out = map_config(js_out, true).unwrap();
    assert!(out.skipped.is_empty(), "{label}");
    // Everything but the app list.
    let strip = |c: &Config| {
        let mut v = serde_json::to_value(c).unwrap();
        v.as_object_mut().unwrap().remove("apps");
        v
    };
    assert_eq!(strip(&m.config), strip(&out.config), "{label}");

    assert_eq!(m.config.apps.len(), out.config.apps.len(), "{label}");
    for (i, (app_in, app_out)) in m.config.apps.iter().zip(&out.config.apps).enumerate() {
        let mut vin = serde_json::to_value(app_in).unwrap();
        let mut vout = serde_json::to_value(app_out).unwrap();
        if app_in.app_type == AppType::Portable {
            // git-updater wrote the folder into the app; Molt computes it.
            let filled = js_out["repos"][i]["install"]["dir"].as_str().unwrap();
            assert_eq!(
                effective_dir(&m.config, app_in).as_deref(),
                Some(filled),
                "{label}: apps[{i}]"
            );
            if app_in.dir.is_none() {
                vin.as_object_mut().unwrap().remove("dir");
                vout.as_object_mut().unwrap().remove("dir");
            }
        }
        assert_eq!(vin, vout, "{label}: apps[{i}]");
    }
}

fn run_validate_config(validate_fn: ValidateFn) {
    let all = cases("validateConfig", 85);
    let (mut ran, mut f1, mut f2, mut f7) = (0, 0, 0, 0);
    for case in &all {
        ran += 1;
        let label = ctx("validateConfig", case);
        let js = &case["input"]["config"];
        let name = case["name"].as_str().unwrap();
        // D8-F7: git-updater filled `install.dir` in place (and, on an error, got part way).
        // Count the cases whose fixture records that.
        let mutated = if case.get("error").is_some() {
            case["inputAfter"] != *js
        } else {
            case["output"] != *js
        };
        f7 += usize::from(mutated);

        match name {
            // D8-F1: a `null` app entry was a raw TypeError; Molt's apps can't be null and the
            // entry is refused by name (index).
            "a null repo entry throws a raw TypeError" => {
                f1 += 1;
                let m = map_config(js, true).unwrap();
                assert_eq!(m.skipped, vec![(0, Skip::NotAnObject)], "{label}");
                assert_eq!(validate_fn(&m.config), Ok(()), "{label}");
            }
            // D8-F2: numeric owner/repo were accepted; Molt refuses them (serde, proven in
            // map_config) and the importer skips the entry.
            "owner and repo that are numbers are accepted" => {
                f2 += 1;
                let m = map_config(js, true).unwrap();
                assert_eq!(m.skipped, vec![(0, Skip::OwnerOrRepoNotString)], "{label}");
                let err = serde_json::from_value::<AppDef>(
                    json!({"owner": 1, "repo": 2, "type": "installer"}),
                )
                .unwrap_err();
                assert!(err.to_string().contains("invalid type"), "{err}");
            }
            // D8-F2: duplicate apps were accepted; Molt names the second one.
            "duplicate apps are not detected" => {
                f2 += 1;
                let m = map_config(js, true).unwrap();
                assert_eq!(m.config.apps.len(), 2, "{label}");
                let err = validate_fn(&m.config).unwrap_err();
                assert_eq!(
                    err,
                    ConfigError {
                        at: Some("apps[1]".into()),
                        problem: ConfigProblem::DuplicateApp {
                            key: "o/r#installer".into()
                        }
                    },
                    "{label}"
                );
                assert_eq!(err.to_string(), "apps[1]: o/r#installer is listed twice");
            }
            // D8-F2: a whitespace-only tagPrefix was accepted; Molt rejects it.
            "tagPrefix: whitespace only is accepted" => {
                f2 += 1;
                let m = map_config(js, true).unwrap();
                assert_eq!(
                    validate_fn(&m.config),
                    Err(ConfigError {
                        at: Some("apps[0]".into()),
                        problem: ConfigProblem::EmptyTagPrefix
                    }),
                    "{label}"
                );
            }
            _ if case.get("error").is_some() => check_error(&label, case, js, validate_fn),
            _ => check_success(&label, js, &case["output"], validate_fn),
        }
    }
    assert_eq!(ran, 85);
    assert_eq!(f1, 1, "D8-F1 overrides");
    assert_eq!(f2, 3, "D8-F2 overrides");
    // 4 error cases whose inputAfter shows a partly filled config (12, 24, 25, 84), and
    // 15 success cases whose output carries a folder git-updater filled in.
    assert_eq!(f7, 19, "cases whose fixture records a mutation (D8-F7)");
}

#[test]
fn validate_config_fixtures() {
    run_validate_config(&validate);
}

#[test]
fn validate_categories_fixtures() {
    let all = cases("validateCategories", 22);
    let mut ran = 0;
    for case in &all {
        ran += 1;
        let label = ctx("validateCategories", case);
        let js = &case["input"]["config"];
        if case.get("error").is_some() {
            check_error(&label, case, js, &validate_categories);
        } else {
            assert!(
                case["output"].is_null() && case.get("output").is_some(),
                "{label}"
            );
            let m = map_config(js, true).unwrap();
            assert!(m.skipped.is_empty(), "{label}");
            assert_eq!(validate_categories(&m.config), Ok(()), "{label}");
        }
    }
    assert_eq!(ran, 22);
}

#[test]
fn a_config_must_be_refused_when_its_lists_are_the_wrong_type() {
    // The fixtures' `"repos" array is required` (list of the wrong type) and
    // `"categories" must be an array`: in Molt, serde refuses these when the file is read.
    for bad in [
        json!({"version": 1, "apps": {}}),
        json!({"version": 1, "apps": "nope"}),
        json!({"version": 1, "categories": {}}),
    ] {
        assert!(
            serde_json::from_value::<Config>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn missing_apps_list_is_valid_in_molt() {
    // Known difference, not in D8: git-updater refused a config with no `repos`
    // (`validateConfig({})`, and `null`); Molt's `apps` defaults to empty, so `{"version": 1}`
    // is a valid, empty config. The importer rejects a file with no `repos` itself.
    let config: Config = serde_json::from_value(json!({"version": 1})).unwrap();
    assert!(config.apps.is_empty());
    assert_eq!(validate(&config), Ok(()));
}

// ---------------------------------------------------------------------------------------
// findCategory, portableRootFor, defaultPortableDir, resolvePortableDir
// ---------------------------------------------------------------------------------------

#[test]
fn find_category_fixtures() {
    let all = cases("findCategory", 11);
    let (mut ran, mut found) = (0, 0);
    for case in &all {
        ran += 1;
        let label = ctx("findCategory", case);
        let config = paths_config(&case["input"]["config"]);
        // `find_category` takes a name; a non-string category (null, 5) can't be passed and
        // is `None`, which is git-updater's answer too.
        let got = case["input"]["category"]
            .as_str()
            .and_then(|name| find_category(&config, name));
        match case["output"].as_object() {
            Some(want) => {
                found += 1;
                let got = got.unwrap_or_else(|| panic!("{label}: nothing found"));
                assert_eq!(got.name, want["name"].as_str().unwrap(), "{label}");
                assert_eq!(got.dir, want["dir"].as_str().unwrap(), "{label}");
            }
            None => {
                assert!(case["output"].is_null(), "{label}");
                assert_eq!(got, None, "{label}");
            }
        }
    }
    assert_eq!(ran, 11);
    assert_eq!(found, 5, "cases that find a category");
}

#[test]
fn portable_root_for_fixtures() {
    let all = cases("portableRootFor", 9);
    let (mut ran, mut some) = (0, 0);
    for case in &all {
        ran += 1;
        let label = ctx("portableRootFor", case);
        let config = paths_config(&case["input"]["config"]);
        let app = paths_app(&case["input"]["repo"]);
        let got = portable_root_for(&config, &app);
        match case["output"].as_str() {
            Some(want) => {
                some += 1;
                assert_eq!(got, Some(want), "{label}");
            }
            None => {
                assert!(case["output"].is_null(), "{label}");
                assert_eq!(got, None, "{label}");
            }
        }
    }
    assert_eq!(ran, 9);
    assert_eq!(some, 5, "cases with a root");
}

#[test]
fn default_portable_dir_fixtures() {
    let all = cases("defaultPortableDir", 9);
    let (mut ran, mut some) = (0, 0);
    for case in &all {
        ran += 1;
        let label = ctx("defaultPortableDir", case);
        let config = paths_config(&case["input"]["config"]);
        let app = paths_app(&case["input"]["repo"]);
        let got = default_portable_dir(&config, &app);
        match case["output"].as_str() {
            Some(want) => {
                some += 1;
                assert_eq!(got.as_deref(), Some(want), "{label}");
            }
            None => {
                assert!(case["output"].is_null(), "{label}");
                assert_eq!(got, None, "{label}");
            }
        }
    }
    assert_eq!(ran, 9);
    assert_eq!(some, 5, "cases with a folder");
}

#[test]
fn resolve_portable_dir_fixtures() {
    let all = cases("resolvePortableDir", 19);
    let (mut ran, mut f8) = (0, 0);
    for case in &all {
        ran += 1;
        let label = ctx("resolvePortableDir", case);
        let repo = case["input"]["repoName"].as_str().unwrap();
        let want = case["output"].as_str().unwrap();
        match &case["input"]["root"] {
            Value::String(root) => {
                assert_eq!(resolve_portable_dir(root, repo), want, "{label}");
            }
            // JS `String(5)`: the root is used as its text.
            Value::Number(n) => {
                assert_eq!(resolve_portable_dir(&n.to_string(), repo), want, "{label}");
            }
            // D8-F8: `resolvePortableDir(null, "x")` gave "null/x". Molt's root is a `&str`,
            // not optional. An app with no folder gets `None` from default_portable_dir and
            // never reaches the join (`PortableFolderUnset` earlier in the flow).
            Value::Null => {
                f8 += 1;
                assert_eq!(
                    want, "null/x",
                    "{label}: the fixture records git-updater's answer"
                );
                let no_root = Config::default();
                let app = AppDef::new(RepoRef::new("o", repo), AppType::Portable);
                assert_eq!(default_portable_dir(&no_root, &app), None, "{label}");
                assert_eq!(effective_dir(&no_root, &app), None, "{label}");
            }
            other => panic!("{label}: unexpected root {other}"),
        }
    }
    assert_eq!(ran, 19);
    assert_eq!(f8, 1, "D8-F8 overrides");
}

// ---------------------------------------------------------------------------------------
// planRelocations
// ---------------------------------------------------------------------------------------

fn os_of(platform: &str) -> Os {
    serde_json::from_value(json!(platform)).unwrap()
}

#[test]
fn plan_relocations_fixtures() {
    let all = cases("planRelocations", 81);
    let (mut ran, mut moving, mut config_changed) = (0, 0, 0);
    let mut platforms = [0; 3];
    for case in &all {
        ran += 1;
        let label = ctx("planRelocations", case);
        let platform = case["input"]["platform"].as_str().unwrap();
        platforms[["win32", "darwin", "linux"]
            .iter()
            .position(|p| *p == platform)
            .unwrap()] += 1;
        let old = map_config(&case["input"]["oldConfig"], false).unwrap();
        let new = map_config(&case["input"]["newConfig"], false).unwrap();
        assert!(old.skipped.is_empty() && new.skipped.is_empty(), "{label}");

        let new_before = new.config.clone();
        let plan = plan_relocations(&old.config, &new.config, os_of(platform));
        assert_eq!(new.config, new_before, "{label}: the new config was edited");

        let want: Vec<Relocation> = case["output"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| Relocation {
                key: m["key"].as_str().unwrap().parse().unwrap(),
                from: m["from"].as_str().unwrap().into(),
                to: m["to"].as_str().unwrap().into(),
            })
            .collect();
        if want.is_empty() {
            // No vacuous expectations: the fixture says why nothing moves.
            assert!(case["emptyReason"].is_string(), "{label}");
        } else {
            moving += 1;
        }
        assert_eq!(plan.moves, want, "{label}");

        // D8-F7: git-updater dropped a redundant `install.dir` from the config it was given
        // (`newConfigAfter`); Molt returns the edited copy.
        let expected_config = match case.get("newConfigAfter") {
            Some(after) => {
                config_changed += 1;
                let after = map_config(after, false).unwrap();
                assert!(after.skipped.is_empty(), "{label}");
                after.config
            }
            None => new.config.clone(),
        };
        assert_eq!(plan.config, expected_config, "{label}");
    }
    assert_eq!(ran, 81);
    assert_eq!(
        platforms,
        [27, 27, 27],
        "every scenario runs on all three platforms"
    );
    assert_eq!(moving, 49, "cases that plan at least one move");
    assert_eq!(config_changed, 6, "D8-F7: cases with a newConfigAfter");
}

// ---------------------------------------------------------------------------------------
// buildSummary
// ---------------------------------------------------------------------------------------

/// A git-updater failure message and the Molt error that carries it. The summary prints
/// the error's own text, so the test puts the fixture's wording back before comparing.
fn error_for(reason: &str) -> MoltError {
    match reason {
        "disk image opened — accept the licence, then install the app by hand from it"
        | "this disk image requires agreeing to a licence agreement before it can be opened" => {
            MoltError::InstallerNeedsWindow {
                why: WindowReason::LicenceAgreement,
                file: "widget.dmg".into(),
            }
        }
        "widget is running — close it, then Retry" => MoltError::AppRunning {
            process: "widget".into(),
            when: RunningCheck::BeforeDownload,
        },
        "no Linux installer asset in release. Assets: thing.bin" => MoltError::ChooseAsset {
            reason: ChooseAssetReason::NothingForPlatform {
                platform: "Linux".into(),
                app_type: AppType::Installer,
            },
            from: None,
            to: Some("2.0.0".into()),
            available: vec!["thing.bin".into()],
        },
        other => MoltError::Internal {
            detail: other.into(),
        },
    }
}

struct JsResult {
    /// The fixture's wording, to put back into Molt's line.
    reason: Option<String>,
    note: Option<String>,
}

fn map_result(js: &Value) -> Option<(AppResult, JsResult)> {
    let repo: RepoRef = js["repo"].as_str().unwrap().parse().unwrap();
    let app_type = js
        .get("id")
        .and_then(Value::as_str)
        .map(|id| id.parse::<AppKey>().unwrap().app_type)
        .unwrap_or(AppType::Portable);
    let key = AppKey::new(repo, app_type);
    let s = |k: &str| js.get(k).and_then(Value::as_str).map(str::to_owned);
    let note = s("note").filter(|n| !n.is_empty());
    let mut result = AppResult {
        key,
        outcome: Outcome::Current,
        from: s("from"),
        to: s("to"),
        asset: None,
        verification: None,
        retyped: None,
    };
    let mut reason = None;
    match js["status"].as_str().unwrap() {
        status @ ("updated" | "current") => {
            result.outcome = if status == "updated" {
                Outcome::Updated
            } else {
                Outcome::Current
            };
            match note.as_deref() {
                Some(n) if n.starts_with("switched to Portable") => {
                    result.retyped = Some(RetypeNotice {
                        from: AppType::Installer,
                        to: AppType::Portable,
                        dir: None,
                    });
                }
                Some(n) if n.starts_with("switched to Installer") => {
                    result.retyped = Some(RetypeNotice {
                        from: AppType::Portable,
                        to: AppType::Installer,
                        dir: None,
                    });
                }
                Some(n) => {
                    result.verification = Some(Verification::Skipped { why: n.into() });
                }
                None => {}
            }
        }
        "failed" => {
            reason = s("reason");
            let error = match &reason {
                Some(r) => error_for(r),
                // D8-F3: no reason was recorded; Molt always has an error to print.
                None => MoltError::Internal {
                    detail: "no reason given".into(),
                },
            };
            result.outcome = Outcome::Failed { error };
        }
        // D8-F3: an unknown status is unrepresentable (Molt's outcomes are a closed set).
        _ => return None,
    }
    Some((
        result,
        JsResult {
            reason,
            note: if js["status"] == "failed" { None } else { note },
        },
    ))
}

#[test]
fn build_summary_fixtures() {
    let all = cases("buildSummary", 19);
    let (mut ran, mut f3) = (0, 0);
    for case in &all {
        ran += 1;
        let label = ctx("buildSummary", case);
        let js_results = case["input"]["results"].as_array().unwrap();
        let mapped: Vec<_> = js_results.iter().filter_map(map_result).collect();
        let results: Vec<AppResult> = mapped.iter().map(|(r, _)| r.clone()).collect();
        let summary = build_summary(&results);

        let want_text = case["output"]["text"].as_str().unwrap();
        let want_counts = &case["output"]["counts"];
        let mut want_lines: Vec<&str> = want_text.lines().collect();
        let header = want_lines.remove(0);

        // D8-F3 overrides: the three fixtures that print git-updater's `undefined`, and the
        // unknown status.
        let name = case["name"].as_str().unwrap();
        let is_f3 = matches!(
            name,
            "failed with no reason prints undefined"
                | "updated with no to prints undefined"
                | "an unknown status is counted under its own key and printed like a failure"
        );
        f3 += usize::from(is_f3);
        assert!(
            !summary.text.contains("undefined"),
            "{label}: {}",
            summary.text
        );

        // Header and counts. For an unknown status Molt has no result at all, so the
        // fixture's `skipped` count has nothing to count (D8-F3).
        assert_eq!(summary.text.lines().next().unwrap(), header, "{label}");
        for (key, got) in [
            ("updated", summary.counts.updated),
            ("current", summary.counts.current),
            ("failed", summary.counts.failed),
        ] {
            assert_eq!(
                u64::from(got),
                want_counts[key].as_u64().unwrap(),
                "{label}: {key}"
            );
        }
        let molt_only = summary.counts.available
            + summary.counts.installed
            + summary.counts.waiting
            + summary.counts.skipped
            + summary.counts.cancelled;
        assert_eq!(molt_only, 0, "{label}");
        assert_eq!(summary.stopped_by, None, "{label}");

        // Lines, in order. Molt prints its own error text and note wording; put the
        // fixture's wording back and everything else (glyphs, spacing, order) must match.
        // `want_lines[i]` belongs to `js_results[i]`; an unknown status has no Molt line.
        assert_eq!(want_lines.len(), js_results.len(), "{label}");
        let want_kept: Vec<&str> = js_results
            .iter()
            .zip(&want_lines)
            .filter(|(r, _)| map_result(r).is_some())
            .map(|(_, l)| *l)
            .collect();
        let got_lines: Vec<&str> = summary.text.lines().skip(1).collect();
        assert_eq!(got_lines.len(), mapped.len(), "{label}");
        assert_eq!(want_kept.len(), mapped.len(), "{label}");
        for ((result, js), (got, want)) in mapped.iter().zip(got_lines.iter().zip(&want_kept)) {
            let mut line = (*got).to_owned();
            if let (Outcome::Failed { error }, Some(reason)) = (&result.outcome, &js.reason) {
                let shown = error.to_string();
                assert!(line.contains(&shown), "{label}: {line}");
                line = line.replacen(&shown, reason, 1);
            }
            if let (Some(retyped), Some(note)) = (&result.retyped, &js.note) {
                assert!(line.contains(retyped.note()), "{label}: {line}");
                line = line.replacen(retyped.note(), note, 1);
            }
            match name {
                // D8-F3: git-updater printed "undefined"; Molt prints the error's default text.
                "failed with no reason prints undefined" => {
                    assert_eq!(line, "  ✗ o/a  internal error: no reason given", "{label}");
                    assert_eq!(*want, "  ✗ o/a  undefined", "{label}");
                }
                // D8-F3: "1 → undefined" becomes "1 → —".
                "updated with no to prints undefined" => {
                    assert_eq!(line, want.replace("undefined", "—"), "{label}");
                }
                _ => assert_eq!(line, *want, "{label}"),
            }
        }
    }
    assert_eq!(ran, 19);
    assert_eq!(f3, 3, "D8-F3 overrides");
}

// ---------------------------------------------------------------------------------------
// Assertions ported from git-updater's test/*.test.js that the fixtures don't spell out
// ---------------------------------------------------------------------------------------

fn portable(owner: &str, repo: &str) -> AppDef {
    AppDef::new(RepoRef::new(owner, repo), AppType::Portable)
}

fn games_config() -> Config {
    Config {
        portable_root: Some("C:/Apps".into()),
        categories: vec![Category {
            name: "Games".into(),
            dir: "C:/Games".into(),
            extra: Default::default(),
        }],
        ..Config::default()
    }
}

/// retype.test.js: "an explicit install.dir is preferred over the portable root".
#[test]
fn a_pinned_dir_beats_the_portable_root() {
    let config = Config {
        portable_root: Some("/apps".into()),
        ..Config::default()
    };
    let mut app = portable("acme", "widget");
    app.dir = Some("/custom/place".into());
    assert_eq!(
        effective_dir(&config, &app).as_deref(),
        Some("/custom/place")
    );
    app.dir = None;
    assert_eq!(
        effective_dir(&config, &app).as_deref(),
        Some("/apps/widget")
    );
}

/// retype.test.js: "with no portable folder configured the existing clear error stands";
/// the retype decision relies on `effective_dir` being `None` rather than inventing a folder.
#[test]
fn no_portable_folder_is_none_not_a_guess() {
    let mut config = Config::default();
    let app = portable("acme", "widget");
    assert_eq!(effective_dir(&config, &app), None);
    config.portable_root = Some(String::new());
    assert_eq!(effective_dir(&config, &app), None, "empty root is unset");
    config.apps.push(app);
    assert_eq!(
        validate(&config),
        Err(ConfigError {
            at: Some("apps[0]".into()),
            problem: ConfigProblem::NoPortableFolder
        })
    );
}

/// retype.test.js: "the portable folder survives the switch to installer" (and back).
#[test]
fn the_pinned_dir_survives_a_retype_to_installer_and_back() {
    use molt_core::config::AppPatch;
    let config = Config::default();
    let mut app = portable("acme", "widget");
    app.dir = Some("/apps/obs".into());
    app.apply(&AppPatch {
        app_type: Some(AppType::Installer),
        ..AppPatch::default()
    });
    assert_eq!(app.app_type, AppType::Installer);
    assert_eq!(app.dir.as_deref(), Some("/apps/obs"));
    app.apply(&AppPatch {
        app_type: Some(AppType::Portable),
        ..AppPatch::default()
    });
    assert_eq!(effective_dir(&config, &app).as_deref(), Some("/apps/obs"));
}

/// categories.test.js: the `after.repos[0].install` assertions. A pin that only repeats the
/// old default is dropped, a hand-set one is kept, and one just set to the default is kept.
#[test]
fn only_a_pin_that_repeats_the_old_default_is_dropped() {
    let old_config = |apps: Vec<AppDef>| Config {
        apps,
        ..games_config()
    };
    // Dropped: pinned to the old (portableRoot) default, now in a category.
    let mut before = portable("TeeJS", "open-quake");
    before.dir = Some("C:/Apps/open-quake".into());
    let mut after = before.clone();
    after.category = Some("Games".into());
    let plan = plan_relocations(
        &old_config(vec![before]),
        &old_config(vec![after]),
        Os::Windows,
    );
    assert_eq!(plan.config.apps[0].dir, None);
    assert_eq!(plan.moves.len(), 1);
    assert_eq!(plan.moves[0].to, "C:/Games/open-quake");

    // Kept: hand-set pin elsewhere.
    let mut before = portable("TeeJS", "open-quake");
    before.dir = Some("E:/Quake".into());
    let mut after = before.clone();
    after.category = Some("Games".into());
    let plan = plan_relocations(
        &old_config(vec![before]),
        &old_config(vec![after]),
        Os::Windows,
    );
    assert!(plan.moves.is_empty());
    assert_eq!(plan.config.apps[0].dir.as_deref(), Some("E:/Quake"));

    // Kept: just set, even though it names the default folder.
    let mut before = portable("TeeJS", "open-quake");
    before.category = Some("Games".into());
    let mut after = before.clone();
    after.dir = Some("C:/Games/open-quake".into());
    let plan = plan_relocations(
        &old_config(vec![before]),
        &old_config(vec![after]),
        Os::Windows,
    );
    assert!(plan.moves.is_empty());
    assert_eq!(
        plan.config.apps[0].dir.as_deref(),
        Some("C:/Games/open-quake")
    );
}

/// D8-F1: an installer kind is one of six, and nothing else, including the names that
/// are properties of every JavaScript object.
#[test]
fn installer_kind_is_a_closed_set() {
    for kind in INSTALLER_KINDS {
        let v = json!({"owner": "o", "repo": "r", "type": "installer", "installerKind": kind});
        assert!(serde_json::from_value::<AppDef>(v).is_ok(), "{kind}");
    }
    for kind in [
        "toString",
        "__proto__",
        "constructor",
        "wix",
        "",
        "NSIS",
        "hasOwnProperty",
    ] {
        let v = json!({"owner": "o", "repo": "r", "type": "installer", "installerKind": kind});
        assert!(serde_json::from_value::<AppDef>(v).is_err(), "{kind}");
    }
}

/// D8-F2: the duplicate check ignores case, and the same repo as the other type is fine.
#[test]
fn duplicate_apps_ignore_case_but_not_type() {
    let mut config = Config {
        portable_root: Some("C:/Apps".into()),
        ..Config::default()
    };
    config.apps.push(portable("ShareX", "ShareX"));
    config.apps.push(AppDef::new(
        RepoRef::new("ShareX", "ShareX"),
        AppType::Installer,
    ));
    assert_eq!(validate(&config), Ok(()));
    config.apps.push(portable("sharex", "SHAREX"));
    let err = validate(&config).unwrap_err();
    assert_eq!(err.at.as_deref(), Some("apps[2]"));
    assert_eq!(
        err.problem,
        ConfigProblem::DuplicateApp {
            key: "sharex/SHAREX#portable".into()
        }
    );
}

// ---------------------------------------------------------------------------------------
// R1 gate: behaviour no fixture case reaches, checked against git-updater's JavaScript
// ---------------------------------------------------------------------------------------

fn pinned(owner: &str, repo: &str, dir: &str, category: Option<&str>) -> AppDef {
    let mut app = portable(owner, repo);
    app.dir = Some(dir.into());
    app.category = category.map(str::to_owned);
    app
}

/// A pin that CHANGED to the old default folder while a category is involved is a choice,
/// and is kept: only an unchanged pin is dropped. git-updater moves `/x/r` to `/a/r` and
/// leaves `install.dir` in the new config. No fixture has an old pin that differs.
#[test]
fn a_pin_changed_to_the_old_default_is_kept() {
    let base = Config {
        portable_root: Some("/a".into()),
        categories: vec![Category {
            name: "G".into(),
            dir: "/g".into(),
            extra: Default::default(),
        }],
        ..Config::default()
    };
    let old = Config {
        apps: vec![pinned("o", "r", "/x/r", None)],
        ..base.clone()
    };
    let new = Config {
        apps: vec![pinned("o", "r", "/a/r", Some("G"))],
        ..base
    };
    let plan = plan_relocations(&old, &new, Os::Linux);
    assert_eq!(
        plan.moves,
        vec![Relocation {
            key: "o/r#portable".parse().unwrap(),
            from: "/x/r".into(),
            to: "/a/r".into(),
        }]
    );
    assert_eq!(plan.config, new);
}

/// Two old entries with the same key: the later one is the one compared, as with
/// git-updater's `Map`. git-updater: from `/second`.
#[test]
fn a_duplicated_old_entry_resolves_to_the_last_one() {
    let base = Config {
        portable_root: Some("/a".into()),
        ..Config::default()
    };
    let old = Config {
        apps: vec![
            pinned("o", "r", "/first", None),
            pinned("o", "r", "/second", None),
        ],
        ..base.clone()
    };
    let new = Config {
        apps: vec![pinned("o", "r", "/new", None)],
        ..base
    };
    let plan = plan_relocations(&old, &new, Os::Linux);
    assert_eq!(plan.moves.len(), 1);
    assert_eq!(plan.moves[0].from, "/second");
}

/// An empty `from` prints the em dash, as git-updater's `r.from || '—'` does.
#[test]
fn an_empty_from_version_prints_a_dash() {
    let r = AppResult {
        key: "o/a#portable".parse().unwrap(),
        outcome: Outcome::Updated,
        from: Some(String::new()),
        to: Some("2".into()),
        asset: None,
        verification: None,
        retyped: None,
    };
    assert_eq!(
        build_summary(&[r]).text,
        "updated 1, current 0, failed 0\n  ✓ o/a  — → 2"
    );
}
