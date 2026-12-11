//! `fixtures/catalog/findInstalled.json`, `matchInstalled.json` and
//! `matchInstalled.matrix.json`, executed against `find_installed` / `match_installed`.

mod common;

use std::collections::BTreeSet;

use common::{cases, entry, fixture, indexed_cases, os, records, repos, str_list};
use molt_catalog::{find_installed, match_installed};
use molt_core::AppType;
use molt_core::host::Os;
use serde_json::Value;

#[test]
fn find_installed_fixture() {
    let rel = "catalog/findInstalled.json";
    let fx = fixture(rel);
    let (mut ran, mut skipped_platform) = (0, 0);
    for case in cases(&fx) {
        let name = case["name"].as_str().unwrap();
        let input = &case["input"];
        let platform = input["platform"].as_str().unwrap();
        let Some(o) = os(platform) else {
            skipped_platform += 1;
            continue;
        };
        // Catalog patterns are always /i. The synthetic entries with flags "" use `.*` or
        // `zzz`, which no case folding can change, so compiling them /i is not a departure.
        let m = &input["entry"]["match"];
        if m["flags"] == "" {
            assert!(matches!(m["source"].as_str(), Some(".*" | "zzz")), "{name}");
        }
        let e = entry(&input["entry"]);
        let rows = records(&input["installed"]);
        let got = find_installed(&e, &rows, o);

        let want_idx = match &case["output"] {
            Value::Null => None,
            want => Some(
                input["installed"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .position(|r| r == want)
                    .unwrap_or_else(|| panic!("{name}: expected row is not an input row")),
            ),
        };
        let got_idx = got.map(|g| rows.iter().position(|r| std::ptr::eq(r, g)).unwrap());
        assert_eq!(got_idx, want_idx, "{name}");
        ran += 1;
    }
    // A case on a platform Molt has no `Os` for (FreeBSD) would be skipped; there are none.
    assert_eq!(
        skipped_platform, 0,
        "cases with a platform Molt has no Os for"
    );
    assert_eq!(ran + skipped_platform, indexed_cases(rel));
    assert_eq!(ran + skipped_platform, 23);
}

struct Counts {
    ran: usize,
    /// Cases whose platform has no `Os`, run as macOS (they are also counted in `ran`).
    unrepresentable: usize,
}

fn run_match_installed(rel: &str) -> Counts {
    let fx = fixture(rel);
    let mut counts = Counts {
        ran: 0,
        unrepresentable: 0,
    };
    for case in cases(&fx) {
        let name = case["name"].as_str().unwrap();
        let input = &case["input"];
        let platform = input["platform"].as_str().unwrap();
        // A platform Molt has no `Os` for (FreeBSD) takes git-updater's non-Linux path:
        // `onPlatform` admits every entry without `platforms` (the data has only
        // `["windows"]` lists, which exclude it), and `findInstalled` uses the regex. That
        // is exactly what macOS does, so these cases run as macOS rather than being skipped
        // (R1 review).
        let o = os(platform).unwrap_or_else(|| {
            counts.unrepresentable += 1;
            Os::Macos
        });
        let rows = records(&input["installed"]);

        // JS tracks a repo when the Set holds its LOWER-CASED name. Molt's `RepoRef` ignores
        // case (ARCHITECTURE.md, "Decided"), so a set entry that is not already lower-case,
        // which JS can never match, is dropped here instead of matching.
        // This is the fixture case "tracked set given in the wrong case does not match".
        let tracked_in: Vec<String> = input["trackedRepos"]
            .as_array()
            .map(|a| str_list(&Value::Array(a.clone())))
            .unwrap_or_default();
        let tracked: BTreeSet<_> = repos(
            &tracked_in
                .iter()
                .filter(|r| **r == r.to_lowercase())
                .cloned()
                .collect::<Vec<_>>(),
        );

        let got = match_installed(&rows, &tracked, o);
        let want = case["output"].as_array().unwrap();
        if want.is_empty() {
            assert!(
                case["emptyReason"].is_string(),
                "{name}: empty output needs a reason"
            );
        }
        assert_eq!(got.len(), want.len(), "{name}: row count");
        for (g, w) in got.iter().zip(want) {
            assert_eq!(g.name, w["name"].as_str().unwrap(), "{name}");
            assert_eq!(g.repo.to_string(), w["repo"].as_str().unwrap(), "{name}");
            assert_eq!(g.display_name, w["displayName"].as_str().unwrap(), "{name}");
            assert_eq!(
                g.installed_version,
                w["version"].as_str().unwrap(),
                "{name}"
            );
            let expect_tracked = w["tracked"].as_bool().unwrap();
            let json_tracked = tracked_in
                .iter()
                .any(|t| *t == g.repo.to_string().to_lowercase());
            assert_eq!(expect_tracked, json_tracked, "{name}: fixture tracked flag");
            assert_eq!(g.tracked, expect_tracked, "{name}: tracked");
            assert_eq!(g.suggested_type, AppType::Installer, "{name}");
            assert_eq!(g.flavor, None, "{name}");
        }
        counts.ran += 1;
    }
    counts
}

#[test]
fn match_installed_fixture() {
    let rel = "catalog/matchInstalled.json";
    let c = run_match_installed(rel);
    // Two FreeBSD cases have no `Os`; they ran as macOS (see `run_match_installed`). That
    // stands in for FreeBSD only while no entry lists macOS in `platforms`.
    assert!(
        molt_catalog::entries()
            .iter()
            .all(|e| e.platforms.as_ref().is_none_or(|p| !p.contains(&Os::Macos))),
        "an entry now names macOS; FreeBSD can no longer run as macOS"
    );
    assert_eq!(c.unrepresentable, 2);
    assert_eq!(c.ran, indexed_cases(rel));
    assert_eq!(c.ran, 25);
}

#[test]
fn match_installed_matrix_fixture() {
    let rel = "catalog/matchInstalled.matrix.json";
    let c = run_match_installed(rel);
    assert_eq!(c.unrepresentable, 0);
    assert_eq!(c.ran, indexed_cases(rel));
    assert_eq!(c.ran, 14);
    // Vacuity guard: the matrix has to produce real rows, not just agree on nothing.
    let fx = fixture(rel);
    let total: usize = cases(&fx)
        .iter()
        .map(|c| c["output"].as_array().unwrap().len())
        .sum();
    assert!(total > 100, "matrix produced only {total} expected rows");
}
