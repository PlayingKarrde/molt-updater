//! `fixtures/catalog/CATALOG.json` and `onPlatform.json`: the embedded data file equals the
//! JS catalog field for field, and platform filtering agrees on every platform.

mod common;

use common::{cases, fixture, indexed_cases, os, str_list};
use molt_catalog::{entries, on_platform};
use molt_core::host::Os;

#[test]
fn entry_count_and_every_entry_round_trips_field_for_field() {
    let fx = fixture("catalog/CATALOG.json");
    assert_eq!(cases(&fx).len(), indexed_cases("catalog/CATALOG.json"));
    let out = &cases(&fx)[0]["output"];
    let want = out["entries"].as_array().unwrap();
    assert_eq!(out["count"].as_u64().unwrap() as usize, want.len());
    assert_eq!(120, want.len(), "the JS catalog at e91c02d has 120 entries");
    assert_eq!(
        entries().len(),
        want.len(),
        "entry count equals the JS count"
    );

    let (mut with_linux, mut with_platforms) = (0, 0);
    for (i, (got, w)) in entries().iter().zip(want).enumerate() {
        let who = format!("entry {i} {}", w["name"]);
        assert_eq!(w["index"].as_u64().unwrap() as usize, i, "{who}: order");
        assert_eq!(got.name, w["name"].as_str().unwrap(), "{who}: name");
        // Display case is preserved, so compare the text, not the case-insensitive RepoRef.
        assert_eq!(
            got.repo.to_string(),
            w["repo"].as_str().unwrap(),
            "{who}: repo"
        );
        assert_eq!(w["match"]["flags"], "i", "{who}: every JS pattern is /i");
        assert_eq!(
            got.r#match.as_deref(),
            w["match"]["source"].as_str(),
            "{who}: match"
        );

        match w.get("linux") {
            Some(l) => {
                with_linux += 1;
                assert_eq!(got.linux, str_list(l), "{who}: linux");
            }
            None => assert!(got.linux.is_empty(), "{who}: linux absent"),
        }
        match w.get("platforms") {
            Some(p) => {
                with_platforms += 1;
                let want: Vec<Os> = str_list(p).iter().map(|s| os(s).unwrap()).collect();
                assert_eq!(
                    got.platforms.as_deref(),
                    Some(want.as_slice()),
                    "{who}: platforms"
                );
            }
            None => assert_eq!(got.platforms, None, "{who}: platforms absent means all"),
        }
    }
    assert_eq!(with_linux, out["withLinuxIdentifiers"].as_u64().unwrap());
    assert_eq!(with_platforms, out["withPlatformsField"].as_u64().unwrap());
    assert_eq!((with_linux, with_platforms), (40, 12));

    for (platform, offered) in out["offeredOnPlatform"].as_object().unwrap() {
        let o = os(platform).unwrap();
        let n = entries().iter().filter(|e| on_platform(e, o)).count();
        assert_eq!(n as u64, offered.as_u64().unwrap(), "offered on {platform}");
    }
}

/// `platforms: []` is data the file must never contain (fixtures README), and
/// `on_platform` treats it as nowhere (D8-K4), so one slip could hide an app.
#[test]
fn data_file_never_holds_an_empty_platforms_list_or_empty_identifiers() {
    for e in entries() {
        if let Some(p) = &e.platforms {
            assert!(
                !p.is_empty(),
                "{}: platforms: [] would hide the app everywhere",
                e.name
            );
        }
        assert!(
            e.linux.iter().all(|id| !id.trim().is_empty()),
            "{}: blank linux id",
            e.name
        );
    }
}

#[test]
fn on_platform_fixture() {
    let rel = "catalog/onPlatform.json";
    let fx = fixture(rel);
    let mut ran = 0;
    for case in cases(&fx) {
        let name = case["name"].as_str().unwrap();
        let input = &case["input"];
        ran += 1;
        if let Some(entry) = input.get("entry") {
            // Synthetic entry: `platforms` absent / null / a list (possibly empty).
            let e = common::entry(&serde_json::json!({
                "name": "X", "repo": "o/x", "match": {"source": "x", "flags": "i"},
                "platforms": entry.get("platforms").cloned().unwrap_or(serde_json::Value::Null),
            }));
            let want = case["output"].as_object().unwrap();
            let platforms = input["platforms"].as_array().unwrap();
            assert_eq!(platforms.len(), want.len(), "{name}");
            for p in platforms {
                let p = p.as_str().unwrap();
                let expect = want[p].as_bool().unwrap();
                match os(p) {
                    Some(o) => assert_eq!(on_platform(&e, o), expect, "{name} [{p}]"),
                    // Molt has no FreeBSD `Os`. JS answers true for it exactly when the
                    // entry has no `platforms` list, which is the one thing to check.
                    None => assert_eq!(e.platforms.is_none(), expect, "{name} [{p}]"),
                }
            }
        } else {
            // The real catalog: names offered on the platform, in catalog order.
            let p = input["platform"].as_str().unwrap();
            let want: Vec<String> = str_list(&case["output"]);
            let got: Vec<String> = match os(p) {
                Some(o) => entries()
                    .iter()
                    .filter(|e| on_platform(e, o))
                    .map(|e| e.name.clone())
                    .collect(),
                // FreeBSD: only entries with no `platforms` list are offered.
                None => entries()
                    .iter()
                    .filter(|e| e.platforms.is_none())
                    .map(|e| e.name.clone())
                    .collect(),
            };
            assert!(
                !want.is_empty(),
                "{name}: expected output must not be empty"
            );
            assert_eq!(got, want, "{name}");
        }
    }
    assert_eq!(ran, indexed_cases(rel));
    assert_eq!(ran, 9);
}

/// D8-K4: an empty list means nowhere (O1's placeholder said everywhere).
#[test]
fn empty_platforms_list_means_offered_nowhere() {
    let mut e = entries()[0].clone();
    assert!(on_platform(&e, Os::Linux));
    e.platforms = Some(vec![]);
    for o in [Os::Windows, Os::Macos, Os::Linux] {
        assert!(!on_platform(&e, o), "{o:?}");
    }
    e.platforms = Some(vec![Os::Macos]);
    assert!(on_platform(&e, Os::Macos) && !on_platform(&e, Os::Windows));
}
