//! Golden-fixture tests for `molt_core::assets` (WP-S2): every file in `fixtures/assets/`
//! plus `fixtures/platform/mac/isInstalledAppPath.json`.
//!
//! The platform, architecture and distro release of every case come from the fixture's
//! `input`; nothing is read from the machine running the tests. Each run asserts that the
//! number of cases it executed equals the count in `fixtures/index.json`.
//!
//! Deliberate departures from the fixtures are overridden here, never in the fixture files,
//! and each names its D8 row (docs/decisions/D8-parity-deviations.md).

mod common;

use common::*;
use molt_core::MoltError;
use molt_core::assets::{
    self, ChoiceStatus, appfilter, asset_choices, asset_pattern_for, asset_pattern_unchecked,
    compile_pattern, linux_release_score, mac_companion_zips, match_asset, pick_asset,
    resolve_asset, tables,
};
use molt_core::config::{AssetPattern, ConfigProblem};
use molt_core::error::ChooseAssetReason;
use molt_core::host::Arch;
use molt_core::release::Asset;
use serde_json::{Value, json};

fn pat(s: &str) -> AssetPattern {
    AssetPattern(s.to_owned())
}

// ---------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------

/// Rebuilds the text git-updater would have thrown from the structured error, so a whole
/// message is compared and not a fragment. `elide`: matrix fixtures replace the trailing
/// asset list with `<assets>`.
///
/// Returns the message and whether git-updater flags such an error `chooseAsset` (the
/// engine-specific invalid-pattern error is flagged too, because `resolveAsset` flags
/// everything except the "only ships ..." errors).
fn js_message(err: &MoltError, assets: &[Asset], elide: bool) -> (String, bool) {
    let list = |names: Vec<String>| {
        if elide {
            "<assets>".to_owned()
        } else if names.is_empty() {
            "(none)".to_owned()
        } else {
            names.join(", ")
        }
    };
    match err {
        MoltError::OnlyShipsOtherType { ships } => (
            match ships {
                molt_core::AppType::Portable => {
                    "this app only ships portable builds \u{2014} Edit the app and change its type to Portable"
                }
                molt_core::AppType::Installer => {
                    "this app only ships an installer \u{2014} Edit the app and change its type to Installer"
                }
            }
            .to_owned(),
            false,
        ),
        MoltError::ChooseAsset {
            reason:
                ChooseAssetReason::NothingForPlatform {
                    platform,
                    app_type,
                },
            from: None,
            to: None,
            available,
        } => (
            format!(
                "no {platform} {app_type} asset in release. Assets: {}",
                list(available.clone())
            ),
            true,
        ),
        MoltError::ChooseAsset {
            reason: ChooseAssetReason::PatternMatchesNothing { pattern },
            from: None,
            to: None,
            available,
        } => (
            format!(
                "no asset matched \"{pattern}\". Available: {}",
                list(available.clone())
            ),
            true,
        ),
        MoltError::ChooseAsset {
            reason: ChooseAssetReason::PatternAmbiguous { pattern, count },
            from: None,
            to: None,
            available,
        } => {
            // The matched names are not carried by the error; recompute them.
            let m = compile_pattern(&pat(pattern)).expect("an ambiguous pattern compiles");
            let hits: Vec<&str> = available
                .iter()
                .map(String::as_str)
                .filter(|n| m.is_match(n))
                .collect();
            assert_eq!(hits.len(), *count, "ambiguous count");
            assert_eq!(available.len(), assets.len(), "available is every asset");
            (
                format!(
                    "pattern \"{pattern}\" matched {count} assets ({}); tighten it",
                    hits.join(", ")
                ),
                true,
            )
        }
        other => panic!("unexpected error kind: {other:?}"),
    }
}

/// Checks a Molt error against a fixture's `error` object.
fn check_error(
    err: &MoltError,
    expected: &Value,
    assets: &[Asset],
    elide: bool,
    resolve: bool,
    id: &str,
) {
    let want = expected["message"].as_str().expect("error.message");
    // D8-K3: an invalid pattern's text is the JS engine's; compare the kind (and, for the
    // empty pattern, git-updater's own text).
    if expected["messageIsEngineSpecific"] == json!(true) {
        let MoltError::Config(e) = err else {
            panic!("{id}: expected a pattern error, got {err:?}");
        };
        assert!(
            matches!(&e.problem, ConfigProblem::BadAssetPattern { reason }
                if reason.starts_with("Invalid regular expression")),
            "{id}: {e:?}"
        );
        assert_eq!(expected["type"], "SyntaxError", "{id}");
        // D8-F12: git-updater's `resolveAsset` flags an invalid saved regex `chooseAsset`
        // (the fixture name says "without", which is wrong). Molt returns a `Config`
        // error, which is not a chooser error. Assert both sides of the difference.
        let molt_offers_chooser = matches!(err, MoltError::ChooseAsset { .. });
        if resolve {
            assert_eq!(
                expected["chooseAsset"],
                json!(true),
                "{id}: git-updater flags it chooseAsset"
            );
            assert!(
                !molt_offers_chooser,
                "{id}: D8-F12: Molt reports Config(BadAssetPattern), not chooseAsset"
            );
        } else {
            assert!(expected.get("chooseAsset").is_none(), "{id}");
        }
        return;
    }
    let (got, flagged) = js_message(err, assets, elide);
    assert_eq!(got, want, "{id}");
    // Only `resolveAsset` sets the flag; `pickAsset` and `matchAsset` throw plain errors.
    if resolve {
        assert_eq!(
            flagged,
            expected["chooseAsset"] == json!(true),
            "{id}: chooseAsset flag"
        );
    } else {
        assert!(expected.get("chooseAsset").is_none(), "{id}");
    }
}

// ---------------------------------------------------------------------------------------
// pickAsset
// ---------------------------------------------------------------------------------------

fn check_pick(
    result: Result<&Asset, MoltError>,
    expected: &Value,
    assets: &[Asset],
    elide: bool,
    resolve: bool,
    id: &str,
) {
    match (result, expected.get("error")) {
        (Ok(a), None) => assert_eq!(Some(a.name.as_str()), expected["name"].as_str(), "{id}"),
        (Err(e), Some(err)) => check_error(&e, err, assets, elide, resolve, id),
        (got, want) => panic!(
            "{id}: got {got:?}, fixture says {want:?} / {}",
            expected["name"]
        ),
    }
}

#[test]
fn pick_asset_flat() {
    let rel = "assets/pickAsset.json";
    let f = load(rel);
    let mut n = 0;
    for c in cases(&f) {
        let i = &c["input"];
        let list = assets(&i["assets"]);
        let id = c["name"].as_str().unwrap();
        // git-updater falls back to the Linux table for a platform it does not know (freebsd,
        // aix). Molt's `Os` has only the three it ships on, so those cases run as Linux.
        let platform = match i["platform"].as_str().unwrap() {
            p @ ("win32" | "darwin" | "linux") => p,
            _ => {
                assert!(id.contains("unknown platform"), "{id}");
                "linux"
            }
        };
        // An architecture git-updater does not know (riscv64, arm) is scored like x64; `Arch`
        // is a closed enum, so those cases run as x64, which is exactly that rule.
        let arch_name = match i["arch"].as_str().unwrap() {
            a @ ("x64" | "arm64" | "ia32") => a,
            _ => {
                assert!(id.contains("unknown arch"), "{id}");
                "x64"
            }
        };
        let h = host(platform, arch_name, &i["host"]);
        // One case passes a `type` that is neither "portable" nor "installer". git-updater
        // does not score it purely as portable, despite the case name: `scoreAsset` takes the
        // portable extensions but `typeScore` takes its installer branch, and the error path
        // would name "weird". `AppType` is a closed enum and the importer refuses such an
        // entry, so the case runs as portable; for this asset list both readings pick the
        // same file (R1 review).
        let t = match i["type"].as_str().unwrap() {
            "weird" => {
                assert!(id.contains("unknown type is scored as portable"), "{id}");
                "portable"
            }
            t => t,
        };
        let r = pick_asset(&list, app_type(t), &h, flavor(&i["flavor"]));
        // The flat fixture carries the whole case in `output` (name) or `error`.
        let expected = if c.get("error").is_some() {
            json!({ "error": c["error"] })
        } else {
            json!({ "name": c["output"] })
        };
        check_pick(r, &expected, &list, false, false, id);
        n += 1;
    }
    assert_count(rel, &f, n);
}

#[test]
fn pick_asset_matrix() {
    let rel = "assets/pickAsset.matrix.json";
    let f = load(rel);
    let (mut n, mut rows, mut errors) = (0, 0, 0);
    for c in cases(&f) {
        let list = assets(&c["input"]["assets"]);
        for row in c["output"].as_array().unwrap() {
            let h = host(
                row["platform"].as_str().unwrap(),
                row["arch"].as_str().unwrap(),
                &row["host"],
            );
            let id = format!(
                "{} [{}/{}/{}/{}]",
                c["name"], row["platform"], row["arch"], row["type"], row["flavor"]
            );
            let r = pick_asset(
                &list,
                app_type(row["type"].as_str().unwrap()),
                &h,
                flavor(&row["flavor"]),
            );
            errors += usize::from(r.is_err());
            check_pick(r, row, &list, true, false, &id);
            rows += 1;
        }
        n += 1;
    }
    assert_count(rel, &f, n);
    assert!(rows > 3000 && errors > 1000, "{rows} rows, {errors} errors");
}

// ---------------------------------------------------------------------------------------
// resolveAsset
// ---------------------------------------------------------------------------------------

/// The fixture's `repo` has `asset` as a string (possibly empty).
fn app_from_repo(repo: &Value) -> molt_core::config::AppDef {
    let mut a = app(app_type(repo["type"].as_str().unwrap()));
    a.asset = repo["asset"].as_str().map(pat);
    a
}

#[test]
fn resolve_asset_flat() {
    let rel = "assets/resolveAsset.json";
    let f = load(rel);
    let mut n = 0;
    for c in cases(&f) {
        let i = &c["input"];
        let list = assets(&i["assets"]);
        // No arch when a saved pattern is set (it is irrelevant); x64 stands in.
        let h = host(
            i["platform"].as_str().unwrap(),
            i.get("arch").and_then(Value::as_str).unwrap_or("x64"),
            &i["host"],
        );
        let r = resolve_asset(&app_from_repo(&i["repo"]), &list, &h, flavor(&i["flavor"]));
        let id = c["name"].as_str().unwrap();
        let expected = if c.get("error").is_some() {
            json!({ "error": c["error"] })
        } else {
            json!({ "name": c["output"] })
        };
        check_pick(r, &expected, &list, false, true, id);
        n += 1;
    }
    assert_count(rel, &f, n);
}

#[test]
fn resolve_asset_matrix() {
    let rel = "assets/resolveAsset.matrix.json";
    let f = load(rel);
    let (mut n, mut rows) = (0, 0);
    let mut via_seen = std::collections::BTreeSet::new();
    for c in cases(&f) {
        let list = assets(&c["input"]["assets"]);
        let all = names(&list);
        let tag = c["input"]["tag"].as_str().unwrap_or("");
        let mut last_auto: Option<String> = None;
        for row in c["output"].as_array().unwrap() {
            let h = host(
                row["platform"].as_str().unwrap(),
                row["arch"].as_str().unwrap(),
                &row["host"],
            );
            let via = row["via"].as_str().unwrap();
            via_seen.insert(via.to_owned());
            let mut a = app(app_type(row["type"].as_str().unwrap()));
            match via {
                "auto" => {
                    last_auto = row["name"].as_str().map(str::to_owned);
                }
                "saved" => {
                    // The row's pattern is what assetPatternFor makes of the auto pick.
                    let auto = last_auto
                        .as_deref()
                        .expect("a saved row follows an auto row");
                    assert_eq!(
                        asset_pattern_for(auto, tag, &all).as_str(),
                        row["pattern"].as_str().unwrap()
                    );
                    a.asset = Some(pat(row["pattern"].as_str().unwrap()));
                }
                "stale" | "any" => a.asset = Some(pat(row["pattern"].as_str().unwrap())),
                other => panic!("unknown via {other}"),
            }
            let id = format!(
                "{} [{}/{}/{}/{}]",
                c["name"], row["platform"], row["arch"], row["type"], via
            );
            let r = resolve_asset(&a, &list, &h, flavor(&row["flavor"]));
            check_pick(r, row, &list, true, true, &id);
            rows += 1;
        }
        n += 1;
    }
    assert_count(rel, &f, n);
    assert!(rows > 2000, "{rows} rows");
    assert_eq!(via_seen.len(), 4, "{via_seen:?}");
}

// ---------------------------------------------------------------------------------------
// assetChoices
// ---------------------------------------------------------------------------------------

fn status_of(s: &str) -> ChoiceStatus {
    match s {
        "ok" => ChoiceStatus::Ok,
        "other-type" => ChoiceStatus::OtherType,
        "unknown" => ChoiceStatus::Unknown,
        "rejected" => ChoiceStatus::Rejected,
        other => panic!("status {other}"),
    }
}

fn rank(s: ChoiceStatus) -> u8 {
    match s {
        ChoiceStatus::Ok => 0,
        ChoiceStatus::Unknown => 1,
        ChoiceStatus::Rejected => 2,
        ChoiceStatus::OtherType => 3,
    }
}

/// Compares Molt's chooser output with a fixture result `{ label, choices, auto, close }`.
///
/// D8-F4: the fixture orders files with equal status and score by the host's ICU
/// `localeCompare` (en-US); Molt orders them by lower-cased name, then name, byte-wise.
/// Where those orders disagree the expected list is re-sorted the D8-F4 way before the
/// comparison, after checking that only files with equal status and score moved. The id of
/// each such case is pushed to `d8_f4` so a run reports exactly which ones were overridden.
fn check_choices(got: &assets::AssetChoices, expected: &Value, id: &str, d8_f4: &mut Vec<String>) {
    assert_eq!(
        got.platform,
        expected["label"].as_str().unwrap(),
        "{id}: label"
    );
    assert_eq!(got.auto.as_deref(), expected["auto"].as_str(), "{id}: auto");
    assert_eq!(
        got.close,
        expected["close"].as_bool().unwrap(),
        "{id}: close"
    );

    let fixture_order: Vec<&Value> = expected["choices"].as_array().unwrap().iter().collect();
    let key = |c: &Value| {
        (
            rank(status_of(c["status"].as_str().unwrap())),
            c["score"].as_f64(),
        )
    };
    let mut d8_order = fixture_order.clone();
    d8_order.sort_by(|x, y| {
        let (xs, ys) = (
            x["score"].as_f64().unwrap_or(0.0),
            y["score"].as_f64().unwrap_or(0.0),
        );
        key(x)
            .0
            .cmp(&key(y).0)
            .then(ys.total_cmp(&xs))
            .then_with(|| {
                assets::tie_order(x["name"].as_str().unwrap(), y["name"].as_str().unwrap())
            })
    });
    let moved = fixture_order
        .iter()
        .zip(&d8_order)
        .any(|(a, b)| a["name"] != b["name"]);
    if moved {
        // Only files with equal status and score may have swapped places.
        let seq = |v: &[&Value]| v.iter().map(|c| key(c)).collect::<Vec<_>>();
        assert_eq!(
            seq(&fixture_order),
            seq(&d8_order),
            "{id}: more than ties moved"
        );
        let at = fixture_order
            .iter()
            .zip(&d8_order)
            .position(|(a, b)| a["name"] != b["name"])
            .unwrap();
        d8_f4.push(format!(
            "{id}: fixture {} / Molt {}",
            fixture_order[at]["name"], d8_order[at]["name"]
        ));
    }

    assert_eq!(got.choices.len(), d8_order.len(), "{id}: choices");
    for (g, w) in got.choices.iter().zip(&d8_order) {
        assert_eq!(g.name, w["name"].as_str().unwrap(), "{id}: order");
        assert_eq!(
            g.size,
            w["size"].as_u64().unwrap(),
            "{id}: size of {}",
            g.name
        );
        assert_eq!(g.score, w["score"].as_f64(), "{id}: score of {}", g.name);
        assert_eq!(
            g.status,
            status_of(w["status"].as_str().unwrap()),
            "{id}: status of {}",
            g.name
        );
        assert_eq!(
            g.auto,
            w["auto"].as_bool().unwrap(),
            "{id}: auto of {}",
            g.name
        );
    }
}

#[test]
fn asset_choices_flat() {
    let rel = "assets/assetChoices.json";
    let f = load(rel);
    let (mut n, mut d8_f4) = (0, Vec::new());
    for c in cases(&f) {
        let i = &c["input"];
        let list = assets(&i["assets"]);
        let h = host(
            i["platform"].as_str().unwrap(),
            i["arch"].as_str().unwrap(),
            &i["host"],
        );
        let a = app(app_type(i["type"].as_str().unwrap()));
        let got = asset_choices(&a, "", &list, &h, flavor(&i["flavor"]));
        check_choices(&got, &c["output"], c["name"].as_str().unwrap(), &mut d8_f4);
        n += 1;
    }
    assert_count(rel, &f, n);
    // D8-F4: the one flat case whose expectation relied on ICU ordering.
    assert_eq!(d8_f4.len(), 1, "{d8_f4:#?}");
    assert!(
        d8_f4[0].starts_with(
            "equal scores are ordered by localeCompare (case and punctuation) [linux/x64/portable]:"
        ),
        "{d8_f4:#?}"
    );
}

/// D8-F4: the matrix cases whose fixture order relied on ICU `localeCompare` and differs from
/// the fixed tie order, with how many of their platform/arch/type rows differ. Every one
/// is a reordering of files with equal status and score (`check_choices` asserts that).
/// Pinned, so a new disagreement cannot hide behind the override.
const D8_F4_MATRIX: [(&str, usize); 9] = [
    ("PowerShell/PowerShell@v7.7.1", 9),
    ("TeeJS/open-quake@v1.0.1", 8),
    ("peazip/PeaZip@11.5.0", 10),
    ("qbittorrent/qBittorrent@release-5.3.1", 9),
    ("sharkdp/bat@v0.27.0", 10),
    ("tests: app-1.2.3-linux-x86_64.tar.xz +1", 8),
    ("tests: app_1.2.3_amd64.deb +1", 9),
    ("tests: bedrock-panel-arm64.dmg +5", 8),
    ("yt-dlp/yt-dlp@2026.12.06", 10),
];

#[test]
fn asset_choices_matrix() {
    let rel = "assets/assetChoices.matrix.json";
    let f = load(rel);
    let (mut n, mut rows, mut d8_f4) = (0, 0, Vec::new());
    for c in cases(&f) {
        let list = assets(&c["input"]["assets"]);
        for row in c["output"].as_array().unwrap() {
            let h = host(
                row["platform"].as_str().unwrap(),
                row["arch"].as_str().unwrap(),
                &json!(null),
            );
            let a = app(app_type(row["type"].as_str().unwrap()));
            let got = asset_choices(&a, "", &list, &h, None);
            let id = format!(
                "{} [{}/{}/{}]",
                c["name"], row["platform"], row["arch"], row["type"]
            );
            check_choices(&got, &row["result"], &id, &mut d8_f4);
            rows += 1;
        }
        n += 1;
    }
    assert_count(rel, &f, n);
    assert!(rows > 700, "{rows} rows");
    let mut by_case: std::collections::BTreeMap<String, usize> = Default::default();
    for id in &d8_f4 {
        // ids look like `"<case name>" [platform/arch/type]: fixture ...`
        let case = id.split("\" [").next().unwrap().trim_start_matches('"');
        *by_case.entry(case.to_owned()).or_default() += 1;
    }
    let want: std::collections::BTreeMap<String, usize> = D8_F4_MATRIX
        .iter()
        .map(|(k, v)| ((*k).to_owned(), *v))
        .collect();
    assert_eq!(by_case, want, "D8-F4 overrides: {d8_f4:#?}");
}

// ---------------------------------------------------------------------------------------
// assetPatternFor
// ---------------------------------------------------------------------------------------

#[test]
fn asset_pattern_for_flat() {
    let rel = "assets/assetPatternFor.json";
    let f = load(rel);
    let mut n = 0;
    let (mut with_names, mut without) = (0, 0);
    for c in cases(&f) {
        let i = &c["input"];
        let name = i["name"].as_str().unwrap();
        let tag = i["tag"].as_str().unwrap_or("");
        let got = match i.get("names") {
            Some(names) => {
                with_names += 1;
                let owned: Vec<String> = names
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_owned())
                    .collect();
                let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
                asset_pattern_for(name, tag, &refs)
            }
            None => {
                without += 1;
                asset_pattern_unchecked(name, tag)
            }
        };
        assert_eq!(got.as_str(), c["output"].as_str().unwrap(), "{}", c["name"]);
        n += 1;
    }
    assert_count(rel, &f, n);
    assert!(with_names >= 5 && without >= 5, "{with_names}/{without}");
}

#[test]
fn asset_pattern_for_matrix() {
    let rel = "assets/assetPatternFor.matrix.json";
    let f = load(rel);
    let (mut n, mut files) = (0, 0);
    for c in cases(&f) {
        let list = assets(&c["input"]["assets"]);
        let all = names(&list);
        let tag = c["input"]["tag"].as_str().unwrap_or("");
        let out = &c["output"];
        for (i, name) in all.iter().enumerate() {
            let with = asset_pattern_for(name, tag, &all);
            assert_eq!(
                with.as_str(),
                out["withNames"][i].as_str().unwrap(),
                "{} / {name}",
                c["name"]
            );
            let without = asset_pattern_unchecked(name, tag);
            assert_eq!(
                without.as_str(),
                out["withoutNames"][i].as_str().unwrap(),
                "{} / {name}",
                c["name"]
            );
            let hits = {
                let m = compile_pattern(&with).unwrap();
                all.iter().filter(|x| m.is_match(x)).count()
            };
            assert_eq!(
                hits as u64,
                out["roundTrip"][i].as_u64().unwrap(),
                "{} / {name}",
                c["name"]
            );
            files += 1;
        }
        n += 1;
    }
    assert_count(rel, &f, n);
    assert!(files > 1000, "{files} files");
}

// ---------------------------------------------------------------------------------------
// compilePattern, matchAsset
// ---------------------------------------------------------------------------------------

#[test]
fn compile_pattern_cases() {
    let rel = "assets/compilePattern.json";
    let f = load(rel);
    let (mut n, mut not_a_string) = (0, 0);
    for c in cases(&f) {
        let i = &c["input"];
        let id = c["name"].to_string();
        let names: Vec<&str> = i["names"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        match (i["pattern"].as_str(), c.get("error")) {
            (Some(p), None) => {
                let m = compile_pattern(&pat(p)).unwrap_or_else(|e| panic!("{id}: {e}"));
                let got: Vec<bool> = names.iter().map(|n| m.is_match(n)).collect();
                let want: Vec<bool> = c["output"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_bool().unwrap())
                    .collect();
                assert_eq!(got, want, "{id}");
            }
            (Some(p), Some(err)) => {
                // D8-K3: engine-specific text is compared by kind.
                let e = compile_pattern(&pat(p)).expect_err(&id);
                if err["messageIsEngineSpecific"] == json!(true) {
                    assert!(e.starts_with("Invalid regular expression"), "{id}: {e}");
                    assert_eq!(err["type"], "SyntaxError");
                } else {
                    assert_eq!(e, err["message"].as_str().unwrap(), "{id}");
                }
            }
            (None, Some(err)) => {
                // The pattern is null, undefined or a number in JS: a type Molt's API does
                // not have. The nearest representable input, "", fails the same way.
                assert_eq!(err["message"], "asset pattern is required", "{id}");
                assert_eq!(
                    compile_pattern(&pat("")).unwrap_err(),
                    "asset pattern is required"
                );
                not_a_string += 1;
            }
            (None, None) => panic!("{id}: non-string pattern without an error"),
        }
        n += 1;
    }
    assert_count(rel, &f, n);
    assert_eq!(not_a_string, 3);
}

#[test]
fn match_asset_flat() {
    let rel = "assets/matchAsset.json";
    let f = load(rel);
    let mut n = 0;
    for c in cases(&f) {
        let i = &c["input"];
        let list = assets(&i["assets"]);
        let r = match_asset(&list, &pat(i["pattern"].as_str().unwrap()));
        let expected = if c.get("error").is_some() {
            json!({ "error": c["error"] })
        } else {
            json!({ "name": c["output"] })
        };
        check_pick(
            r,
            &expected,
            &list,
            false,
            false,
            c["name"].as_str().unwrap(),
        );
        n += 1;
    }
    assert_count(rel, &f, n);
}

#[test]
fn match_asset_matrix() {
    let rel = "assets/matchAsset.matrix.json";
    let f = load(rel);
    let (mut n, mut rows, mut ok, mut none, mut many, mut bad) = (0, 0, 0, 0, 0, 0);
    for c in cases(&f) {
        let list = assets(&c["input"]["assets"]);
        for row in c["output"].as_array().unwrap() {
            let r = match_asset(&list, &pat(row["pattern"].as_str().unwrap()));
            match &r {
                Ok(_) => ok += 1,
                Err(MoltError::ChooseAsset {
                    reason: ChooseAssetReason::PatternMatchesNothing { .. },
                    ..
                }) => none += 1,
                Err(MoltError::ChooseAsset {
                    reason: ChooseAssetReason::PatternAmbiguous { .. },
                    ..
                }) => many += 1,
                Err(MoltError::Config(_)) => bad += 1,
                Err(e) => panic!("{e:?}"),
            }
            let id = format!("{} / {}", c["name"], row["pattern"]);
            check_pick(r, row, &list, true, false, &id);
            rows += 1;
        }
        n += 1;
    }
    assert_count(rel, &f, n);
    // Every outcome kind was exercised, including the invalid pattern in the pool.
    assert!(
        rows > 1500 && ok > 50 && none > 500 && many > 100 && bad == n,
        "{rows} {ok} {none} {many} {bad}"
    );
}

// ---------------------------------------------------------------------------------------
// Tables and scores
// ---------------------------------------------------------------------------------------

#[test]
fn mac_companion_zips_cases() {
    let rel = "assets/macCompanionZips.json";
    let f = load(rel);
    let (mut n, mut nonempty) = (0, 0);
    for c in cases(&f) {
        let owned: Vec<String> = c["input"]["names"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        let mut got: Vec<&str> = mac_companion_zips(&refs).into_iter().collect();
        got.sort_unstable();
        let want: Vec<&str> = c["output"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        // The fixture sorts with JavaScript's UTF-16 order; ASCII names sort the same.
        assert_eq!(got, want, "{}", c["name"]);
        nonempty += usize::from(!want.is_empty());
        n += 1;
    }
    assert_count(rel, &f, n);
    assert!(nonempty > 10, "{nonempty}");
}

#[test]
fn linux_release_score_cases() {
    let rel = "assets/linuxReleaseScore.json";
    let f = load(rel);
    let (mut n, mut scored) = (0, 0);
    for c in cases(&f) {
        let i = &c["input"];
        let host = os_release(&i["host"]);
        let list = i["names"].as_array().unwrap();
        let out = c["output"].as_array().unwrap();
        assert_eq!(list.len(), out.len());
        for (name, want) in list.iter().zip(out) {
            let got = linux_release_score(name.as_str().unwrap(), host.as_ref());
            assert_eq!(Some(got), want.as_f64(), "{} / {name}", c["name"]);
            scored += usize::from(got != 0.0);
        }
        n += 1;
    }
    assert_count(rel, &f, n);
    assert!(scored > 50, "{scored}");
}

#[test]
fn asset_table_cases() {
    let rel = "assets/assetTable.json";
    let f = load(rel);
    let (mut n, mut rows, mut aix_checked) = (0, 0, false);
    for c in cases(&f) {
        let i = &c["input"];
        let platform = i["platform"].as_str().unwrap();
        // git-updater falls back to the Linux table for a platform it does not know
        // ("aix"). Molt's `Os` has only the three it ships on; the fallback case runs
        // against the Linux table, as the fixture's own `id` says it should.
        let os = if platform == "aix" {
            assert_eq!(c["output"]["id"], "linux");
            aix_checked = true;
            os("linux")
        } else {
            os(platform)
        };
        let t = tables::table(os);
        assert_eq!(c["output"]["label"].as_str().unwrap(), t.label());
        let names = i["names"].as_array().unwrap();
        let out = c["output"]["rows"].as_array().unwrap();
        assert_eq!(names.len(), out.len());
        for (name, row) in names.iter().zip(out) {
            let name = name.as_str().unwrap();
            let id = format!("{platform} / {name}");
            assert_eq!(row["name"], name);
            assert_eq!(
                t.rejects(name),
                row["reject"].as_bool().unwrap(),
                "{id}: reject"
            );
            assert_eq!(
                t.portable_ext(name),
                row["portableExt"].as_bool().unwrap(),
                "{id}: portableExt"
            );
            assert_eq!(
                t.installer_ext(name),
                row["installerExt"].as_bool().unwrap(),
                "{id}: installerExt"
            );
            assert_eq!(
                i64::from(t.os_bonus(name)),
                row["osBonus"].as_i64().unwrap(),
                "{id}: osBonus"
            );
            let tok = t.arch_tokens(name);
            let want = &row["tokens"];
            assert_eq!(tok.is_x64, want["isX64"].as_bool().unwrap(), "{id}: isX64");
            assert_eq!(tok.is_arm, want["isArm"].as_bool().unwrap(), "{id}: isArm");
            assert_eq!(tok.is_x86, want["isX86"].as_bool().unwrap(), "{id}: isX86");
            assert_eq!(
                tok.is_universal,
                want["isUniversal"].as_bool().unwrap(),
                "{id}: isUniversal"
            );
            for (key, a) in [
                ("x64", Arch::X64),
                ("arm64", Arch::Arm64),
                ("ia32", Arch::X86),
            ] {
                assert_eq!(
                    i64::from(t.arch_score(tok, a)),
                    row["archScore"][key].as_i64().unwrap(),
                    "{id}: archScore {key}"
                );
            }
            let ts = &row["typeScore"];
            let portable = molt_core::AppType::Portable;
            let installer = molt_core::AppType::Installer;
            assert_eq!(
                i64::from(t.type_score(name, portable, None)),
                ts["portable"].as_i64().unwrap(),
                "{id}: portable"
            );
            for key in ["msi", "exe", "deb", "rpm", "none"] {
                let fl = if key == "none" {
                    None
                } else {
                    flavor(&json!(key))
                };
                assert_eq!(
                    i64::from(t.type_score(name, installer, fl)),
                    ts["installer"][key].as_i64().unwrap(),
                    "{id}: installer {key}"
                );
            }
            rows += 1;
        }
        n += 1;
    }
    assert_count(rel, &f, n);
    assert!(aix_checked && rows > 1500, "{rows}");
}

// ---------------------------------------------------------------------------------------
// appfilter
// ---------------------------------------------------------------------------------------

#[test]
fn is_installed_app_path_cases() {
    let rel = "platform/mac/isInstalledAppPath.json";
    let f = load(rel);
    let (mut n, mut yes, mut non_string) = (0, 0, 0);
    for c in cases(&f) {
        let i = &c["input"];
        let owned: Vec<String> = i["dirs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        let dirs: Vec<&str> = owned.iter().map(String::as_str).collect();
        // `String(appPath || '')`: a non-string path is its JS string form, which is never
        // an app path ("", "5", "[object Object]").
        let path = match &i["path"] {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            Value::Object(o) if o.contains_key("$undefined") => String::new(),
            Value::Object(_) => "[object Object]".to_owned(),
            other => {
                non_string += 1;
                other.to_string()
            }
        };
        let got = appfilter::is_installed_app_path(&path, &dirs);
        assert_eq!(
            got,
            c["output"].as_bool().unwrap(),
            "{} ({:?})",
            c["name"],
            path
        );
        yes += usize::from(got);
        n += 1;
    }
    assert_count(rel, &f, n);
    assert_eq!((yes, non_string), (12, 1));
}

// ---------------------------------------------------------------------------------------
// R1 gate: behaviour no fixture case reaches, checked against git-updater's JavaScript
// ---------------------------------------------------------------------------------------

/// A glob is case-insensitive the JavaScript way (`i` without `u`): a non-ASCII character
/// whose upper case is ASCII does not fold to it. git-updater: `compilePattern("s")("\u017F")`
/// and `compilePattern("I")("\u0131")` are false; `compilePattern("\u00e4")("\u00c4")` is true.
#[test]
fn glob_case_folding_never_maps_non_ascii_to_ascii() {
    let m = |p: &str, name: &str| compile_pattern(&pat(p)).unwrap().is_match(name);
    assert!(!m("s", "\u{17F}"));
    assert!(!m("I", "\u{131}"));
    assert!(!m("k", "\u{212A}"));
    assert!(m("\u{e4}", "\u{c4}"));
}

/// Inside a class `\b` is a backspace, not a word boundary or a `b`.
/// git-updater: `/[\b]/` matches "\b" (U+0008) and not "b".
#[test]
fn backspace_escape_inside_a_class() {
    let m = compile_pattern(&pat(r"/[\b]/")).unwrap();
    assert!(m.is_match("\u{8}"));
    assert!(!m.is_match("b"));
}

/// The Linux portable `.zip` rule is `^(?=.*(?:linux|gnu|x11)).*\.zip$`: `.` never crosses
/// a line terminator, so a name containing one is not a Linux zip.
/// git-updater: "app-linux\n.zip" and "x\napp-linux.zip" false, "app-linux.zip" true.
#[test]
fn linux_zip_rule_does_not_cross_a_line_terminator() {
    let t = tables::table(os("linux"));
    assert!(t.portable_ext("app-linux.zip"));
    for name in [
        "app-linux\n.zip",
        "x\napp-linux.zip",
        "app-linux\r.zip",
        "app-gnu\u{2028}.zip",
        "app-x11\u{2029}.zip",
    ] {
        assert!(!t.portable_ext(name), "{name:?}");
    }
}
