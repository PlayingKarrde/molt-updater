//! Ported from git-updater `test/catalog.test.js`. Most assertions also exist as fixture
//! cases; the data-shape checks and a few extra edges live here.

use std::collections::{BTreeMap, BTreeSet};

use molt_catalog::{CatalogEntry, entries, find_installed, match_installed, on_platform};
use molt_core::RepoRef;
use molt_core::host::Os;
use molt_core::inventory::InventoryRecord;

fn inv(names: &[&str]) -> Vec<InventoryRecord> {
    names
        .iter()
        .map(|n| InventoryRecord {
            name: (*n).to_owned(),
            version: "1.0".to_owned(),
            flavor: None,
            path: None,
            location: None,
        })
        .collect()
}

fn repos(names: &[&str], tracked: &[&str], os: Os) -> Vec<String> {
    let t: BTreeSet<RepoRef> = tracked.iter().map(|s| s.parse().unwrap()).collect();
    match_installed(&inv(names), &t, os)
        .into_iter()
        .map(|m| m.repo.to_string())
        .collect()
}

fn none() -> [&'static str; 0] {
    []
}

#[test]
fn no_duplicate_repos() {
    let lower: Vec<String> = entries()
        .iter()
        .map(|e| e.repo.to_string().to_lowercase())
        .collect();
    let unique: BTreeSet<_> = lower.iter().collect();
    assert_eq!(unique.len(), lower.len());
    assert!(!lower.is_empty());
}

#[test]
fn generic_names_stay_exact_anchored() {
    let names = ["Bunch of Tools", "uvex Driver", "action runner", "pilot"];
    assert!(repos(&names, &none(), Os::Windows).is_empty());
}

#[test]
fn finds_known_apps_by_registry_display_name() {
    let names = [
        "7-Zip 26.02 (x64 edition)",
        "Notepad++ (64-bit x64)",
        "Git version 2.47.0",
        "Some Random App",
    ];
    let mut got = repos(&names, &none(), Os::Windows);
    got.sort();
    assert_eq!(
        got,
        [
            "git-for-windows/git",
            "ip7z/7zip",
            "notepad-plus-plus/notepad-plus-plus"
        ]
    );
}

#[test]
fn marks_already_tracked_repos() {
    let t: BTreeSet<RepoRef> = ["ip7z/7zip".parse().unwrap()].into();
    let rows = match_installed(&inv(&["7-Zip 26.02 (x64 edition)"]), &t, Os::Windows);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].tracked);
    assert_eq!(rows[0].installed_version, "1.0");
    assert_eq!(rows[0].display_name, "7-Zip 26.02 (x64 edition)");
}

#[test]
fn temurin_maps_per_major_version() {
    let one = repos(
        &["Eclipse Temurin JRE with Hotspot 21.0.5+11 (x64)"],
        &none(),
        Os::Windows,
    );
    assert_eq!(one, ["adoptium/temurin21-binaries"]);
    // The first number after the product name decides; a later 11 (build suffix) or a
    // longer number that merely starts with a catalog major must not match.
    for (name, repo) in [
        ("Temurin 8", "adoptium/temurin8-binaries"),
        (
            "AdoptOpenJDK JDK with Hotspot 8u292 (x64)",
            "adoptium/temurin8-binaries",
        ),
        ("Eclipse Temurin JDK 11", "adoptium/temurin11-binaries"),
        (
            "Eclipse Temurin JDK with Hotspot 25.0.1+9",
            "adoptium/temurin25-binaries",
        ),
    ] {
        assert_eq!(repos(&[name], &none(), Os::Windows), [repo], "{name}");
    }
    for name in ["Temurin 18.0.1", "Temurin 80", "Temurin 211", "Temurin"] {
        let got = repos(&[name], &none(), Os::Windows);
        assert!(
            !got.iter()
                .any(|r| r == "adoptium/temurin8-binaries" || r == "adoptium/temurin21-binaries"),
            "{name}: {got:?}"
        );
    }
}

#[test]
fn windows_only_entries_are_never_offered_elsewhere() {
    let win_only = ["ShareX", "Notepad++ (64-bit x64)", "PowerToys (Preview)"];
    assert_eq!(repos(&win_only, &none(), Os::Windows).len(), 3);
    assert!(repos(&win_only, &none(), Os::Macos).is_empty());
    assert!(repos(&win_only, &none(), Os::Linux).is_empty());
}

#[test]
fn entry_without_platforms_is_offered_everywhere() {
    for os in [Os::Windows, Os::Macos, Os::Linux] {
        assert_eq!(
            repos(&["OBS Studio"], &none(), os),
            ["obsproject/obs-studio"],
            "{os:?}"
        );
    }
}

#[test]
fn platforms_name_only_real_platforms_and_are_not_empty() {
    for e in entries() {
        if let Some(p) = &e.platforms {
            assert!(!p.is_empty(), "{}", e.name);
        }
    }
    // `platforms` entries in the data file are parsed through `Os`, so a bad name would
    // already have failed to load; the 12 platform-limited entries are all Windows-only.
    let limited: Vec<&CatalogEntry> = entries().iter().filter(|e| e.platforms.is_some()).collect();
    assert_eq!(limited.len(), 12);
    assert!(
        limited
            .iter()
            .all(|e| e.platforms.as_deref() == Some(&[Os::Windows][..]))
    );
}

#[test]
fn linux_does_not_match_a_library_or_an_unrelated_package() {
    assert!(repos(&["libtesseract5", "libtesseract-dev"], &none(), Os::Linux).is_empty());
    assert!(repos(&["orca"], &none(), Os::Linux).is_empty());
}

#[test]
fn linux_matches_the_real_package_name_which_the_display_regex_misses() {
    assert_eq!(repos(&["7zip"], &none(), Os::Linux), ["ip7z/7zip"]);
    let e = entries().iter().find(|e| e.name == "7-Zip").unwrap();
    assert!(
        find_installed(e, &inv(&["7zip"]), Os::Windows).is_none(),
        "/^7-Zip/i misses 7zip"
    );
}

#[test]
fn linux_matches_flatpak_and_snap_human_names_as_well_as_package_names() {
    assert_eq!(
        repos(&["obs-studio"], &none(), Os::Linux),
        ["obsproject/obs-studio"]
    );
    assert_eq!(
        repos(&["OBS Studio"], &none(), Os::Linux),
        ["obsproject/obs-studio"]
    );
}

#[test]
fn entry_without_linux_identifiers_is_not_offered_on_linux() {
    let no_ids: Vec<&CatalogEntry> = entries()
        .iter()
        .filter(|e| e.linux.is_empty() && on_platform(e, Os::Linux))
        .collect();
    assert!(
        no_ids.len() > 10,
        "fixture assumes some entries are still unannotated"
    );
    let names: Vec<&str> = no_ids.iter().map(|e| e.name.as_str()).collect();
    assert!(repos(&names, &none(), Os::Linux).is_empty());
}

#[test]
fn windows_and_macos_still_use_the_display_name_regex() {
    assert_eq!(
        repos(&["7-Zip 26.02 (x64 edition)"], &none(), Os::Windows),
        ["ip7z/7zip"]
    );
    assert_eq!(
        repos(&["OBS Studio"], &none(), Os::Macos),
        ["obsproject/obs-studio"]
    );
}

#[test]
fn p7zip_full_is_not_treated_as_7zip() {
    assert!(repos(&["p7zip-full"], &none(), Os::Linux).is_empty());
    assert_eq!(repos(&["7zip"], &none(), Os::Linux), ["ip7z/7zip"]);
}

#[test]
fn no_linux_identifier_is_claimed_by_two_repos() {
    let mut owner: BTreeMap<String, String> = BTreeMap::new();
    for e in entries() {
        for id in &e.linux {
            let prev = owner.insert(id.to_lowercase(), e.repo.to_string());
            assert!(
                prev.is_none() || prev.as_deref() == Some(&e.repo.to_string()),
                "{id:?} claimed by {prev:?} and {}",
                e.repo
            );
        }
    }
    assert!(owner.len() > 40);
}

/// JS `\b` and `\D` are ASCII-only. `é` is not a word character in JS, so
/// `/^OpenCode\b/i` matches "OpenCodeé"; the regex crate's Unicode `\b` would not.
#[test]
fn patterns_keep_javascript_ascii_word_boundaries() {
    assert_eq!(
        repos(&["OpenCodeé"], &none(), Os::Windows),
        ["anomalyco/opencode"]
    );
    assert_eq!(
        repos(&["OpenCode"], &none(), Os::Windows),
        ["anomalyco/opencode"]
    );
    assert!(repos(&["OpenCodeX"], &none(), Os::Windows).is_empty());
}

/// JS `.` stops at `\r`, `\n`, U+2028 and U+2029 (`/^Git\b.*\(64-bit\)/i`).
#[test]
fn dot_excludes_javascript_line_terminators() {
    assert_eq!(
        repos(&["Git 2.47 (64-bit)"], &none(), Os::Windows),
        ["git-for-windows/git"]
    );
    assert!(repos(&["Git 2.47\r(64-bit)"], &none(), Os::Windows).is_empty());
    assert!(repos(&["Git 2.47\u{2028}(64-bit)"], &none(), Os::Windows).is_empty());
}

#[test]
fn every_entry_is_found_by_a_row_named_like_itself_where_the_pattern_allows() {
    // Smoke test that the embedded patterns all compile and match something real.
    let hits = entries()
        .iter()
        .filter(|e| find_installed(e, &inv(&[e.name.as_str()]), Os::Windows).is_some())
        .count();
    assert!(
        hits > 100,
        "only {hits} of {} entries match their own name",
        entries().len()
    );
}

/// R1 gate: catalog `\D` and `\w` are ASCII, as in JavaScript without the `u` flag. A
/// non-ASCII digit is a `\D` there. git-updater: `/(Temurin|AdoptOpenJDK)\D*8(?!\d)/i`
/// matches "Eclipse Temurin ٣ 8" and does not match "Temurin 18".
#[test]
fn class_escapes_are_ascii_like_javascript() {
    let entry = |src: &str| CatalogEntry {
        name: "X".into(),
        repo: "o/x".parse().unwrap(),
        r#match: Some(src.into()),
        linux: vec![],
        platforms: None,
    };
    let temurin = entry(r"(Temurin|AdoptOpenJDK)\D*8(?!\d)");
    assert!(find_installed(&temurin, &inv(&["Eclipse Temurin \u{663} 8"]), Os::Windows).is_some());
    assert!(find_installed(&temurin, &inv(&["Temurin 18"]), Os::Windows).is_none());
    // `\w` does not match a non-ASCII letter.
    let word = entry(r"^a\wb$");
    assert!(find_installed(&word, &inv(&["a_b"]), Os::Windows).is_some());
    assert!(find_installed(&word, &inv(&["a\u{e9}b"]), Os::Windows).is_none());
}

/// R1 gate, D8-K3: catalog patterns are case-insensitive the JavaScript way. `/i` without
/// the `u` flag folds ASCII letters with each other and never maps a non-ASCII letter to
/// an ASCII one, so U+017F (long s) is not "s" and U+212A (Kelvin sign) is not "k".
#[test]
fn case_folding_never_maps_non_ascii_to_ascii() {
    let entry = |src: &str| CatalogEntry {
        name: "X".into(),
        repo: "o/x".parse().unwrap(),
        r#match: Some(src.into()),
        linux: vec![],
        platforms: None,
    };
    let found =
        |e: &CatalogEntry, name: &str| find_installed(e, &inv(&[name]), Os::Windows).is_some();

    // The real catalog entry: ASCII case is folded, the long s is not.
    let sync = entries()
        .iter()
        .find(|e| e.repo.to_string() == "syncthing/syncthing")
        .unwrap();
    assert!(found(sync, "Syncthing"));
    assert!(found(sync, "SYNCTHING 1.0"));
    assert!(!found(sync, "\u{17f}yncthing"));

    // A pattern with `k`: the Kelvin sign is not a `k`, in either direction.
    let k = entry("^k$");
    assert!(found(&k, "k"));
    assert!(found(&k, "K"));
    assert!(!found(&k, "\u{212a}"));
    let kelvin = entry("^\u{212a}$");
    assert!(!found(&kelvin, "k"));
    assert!(found(&kelvin, "\u{212a}"));

    // ASCII classes fold too (`[a-z]` matches "Q"), and still reject non-ASCII.
    let class = entry("^[a-z]+$");
    assert!(found(&class, "Qwerty"));
    assert!(!found(&class, "\u{17f}"));
    assert!(!found(&class, "\u{212a}"));
}

/// R1 gate: negated classes and `\W`, `\S` still compile and match whole characters.
#[test]
fn negated_classes_match_whole_characters() {
    let entry = |src: &str| CatalogEntry {
        name: "X".into(),
        repo: "o/x".parse().unwrap(),
        r#match: Some(src.into()),
        linux: vec![],
        platforms: None,
    };
    let found =
        |e: &CatalogEntry, name: &str| find_installed(e, &inv(&[name]), Os::Windows).is_some();
    let neg = entry("^a[^x]b$");
    assert!(found(&neg, "a\u{e9}b"));
    assert!(!found(&neg, "axb"));
    let non_word = entry(r"^a\Wb$");
    assert!(found(&non_word, "a\u{e9}b"));
    assert!(!found(&non_word, "a_b"));
    let non_space = entry(r"^a\Sb$");
    assert!(found(&non_space, "a\u{e9}b"));
    assert!(!found(&non_space, "a b"));
}
