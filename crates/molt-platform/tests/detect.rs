//! git-updater's `src/detect.js` matching, against `fixtures/detect/` and
//! `fixtures/launch/`.
//!
//! Every call names the platform (D8-F4): the fixtures record the `process.platform` they
//! ran under, and nothing here reads the host.

mod common;

use common::*;
use molt_core::host::{Flavor, Os};
use molt_core::inventory::{
    InventoryRecord, best_match, matching, name_matches, pick_launch_file, proc_matches, token_runs,
};
use molt_platform::detect::{
    LaunchLookup, installed_flavor, installed_version, is_running, launch_lookup,
};
use serde_json::Value;

const DETECT_FIXTURES: [&str; 8] = [
    "detect/installedFlavor.json",
    "detect/installedVersion.json",
    "detect/isRunning.json",
    "detect/launchTarget.json",
    "detect/nameMatches.json",
    "detect/nameMatches.matrix.json",
    "detect/procMatches.json",
    "detect/tokenRuns.json",
];

#[test]
fn every_detect_fixture_is_run() {
    // 5 + 5 + 3 + 5 + 360 + 3 + 3 + 350
    assert_eq!(assert_directory_covered("detect/", &DETECT_FIXTURES), 734);
    assert_eq!(
        assert_directory_covered("launch/", &["launch/pickLaunchFile.json"]),
        91
    );
}

fn os_of(value: &Value) -> Os {
    serde_json::from_value(value.clone()).unwrap_or_else(|e| panic!("platform {value}: {e}"))
}

// --- nameMatches / tokenRuns / procMatches ---------------------------------------------

#[test]
fn name_matches_fixtures() {
    let mut matched = 0;
    let ran = run_cases("detect/nameMatches.json", |name, case| {
        let i = &case["input"];
        let got = name_matches(
            text_or_empty(&i["name"]),
            text_or_empty(&i["needle"]),
            os_of(&i["platform"]),
        );
        assert_eq!(got, case["output"].as_bool().expect("bool"), "{name}");
        matched += usize::from(got);
    });
    assert_eq!(ran, 360);
    assert!(matched > 0 && matched < ran, "the fixture has both answers");
}

#[test]
fn name_matches_matrix_fixtures() {
    let mut rows = 0;
    let ran = run_cases("detect/nameMatches.matrix.json", |name, case| {
        let os = os_of(&case["input"]["platform"]);
        let pairs = case["input"]["pairs"].as_array().expect("pairs");
        let want = case["output"].as_array().expect("outputs");
        assert_eq!(pairs.len(), want.len(), "{name}");
        for (pair, want) in pairs.iter().zip(want) {
            let (n, t) = (
                pair[0].as_str().expect("name"),
                pair[1].as_str().expect("needle"),
            );
            assert_eq!(
                name_matches(n, t, os),
                want.as_bool().expect("bool"),
                "{name}: {n:?} ~ {t:?}"
            );
            rows += 1;
        }
    });
    assert_eq!(ran, 3);
    assert!(rows > 300, "ran {rows} pairs");
}

#[test]
fn token_runs_fixtures() {
    let ran = run_cases("detect/tokenRuns.json", |name, case| {
        let input = text_or_empty(&case["input"]["name"]);
        let mut got = token_runs(input);
        let mut want = strings(&case["output"]["runs"]);
        // It is a set: no duplicates, and the fixture is sorted.
        let unsorted = got.clone();
        got.sort();
        got.dedup();
        assert_eq!(got.len(), unsorted.len(), "{name}: duplicate runs");
        want.sort();
        assert_eq!(got, want, "{name}");
        // The longest run is the whole normalised name (`is_running` relies on it).
        let longest = got.iter().map(String::len).max().unwrap_or(0);
        assert_eq!(
            longest,
            case["output"]["norm"].as_str().expect("norm").len(),
            "{name}"
        );
    });
    assert_eq!(ran, 350);
}

#[test]
fn proc_matches_fixtures() {
    let mut matched = 0;
    let ran = run_cases("detect/procMatches.json", |name, case| {
        let i = &case["input"];
        let os = os_of(&i["platform"]);
        let procs = strings(&i["procNames"]);
        let needles = strings(&i["needles"]);
        let want = case["output"].as_object().expect("output");
        assert_eq!(want.len(), needles.len(), "{name}");
        for needle in &needles {
            let want = want[needle]
                .as_array()
                .unwrap_or_else(|| panic!("{name}: no row for {needle}"));
            assert_eq!(want.len(), procs.len(), "{name}");
            for (proc, want) in procs.iter().zip(want) {
                let got = proc_matches(proc, needle, os);
                assert_eq!(
                    got,
                    want.as_bool().expect("bool"),
                    "{name}: {proc:?} ~ {needle:?}"
                );
                matched += usize::from(got);
            }
        }
    });
    assert_eq!(ran, 3);
    assert!(matched > 10, "matched {matched}");
}

#[test]
fn is_running_fixtures() {
    let mut running = 0;
    let ran = run_cases("detect/isRunning.json", |name, case| {
        let i = &case["input"];
        let os = os_of(&i["platform"]);
        let procs = processes(&i["processes"]);
        let want = case["output"].as_object().expect("output");
        let needles = strings(&i["needles"]);
        assert_eq!(want.len(), needles.len(), "{name}");
        for needle in &needles {
            let got = is_running(&procs, needle, os);
            assert_eq!(
                got,
                want[needle].as_bool().expect("bool"),
                "{name}: {needle:?}"
            );
            running += usize::from(got);
        }
    });
    assert_eq!(ran, 3);
    assert!(running > 0);
}

// --- installedVersion / installedFlavor / launchTarget ---------------------------------

fn inventory(case: &Value) -> Vec<InventoryRecord> {
    let rows = records(&case["input"]["inventory"]);
    // `allInstalled()` drops rows with no name or no version; the parsers already do.
    assert!(
        rows.iter()
            .all(|r| !r.name.is_empty() && !r.version.is_empty())
    );
    rows
}

/// The label git-updater's fixtures give the empty needle.
fn key(needle: &str) -> &str {
    if needle.is_empty() { "(empty)" } else { needle }
}

/// Everything about the winner that does not need version ordering: which rows are in the
/// running. The winner itself needs `cmp_version` (WP-S1), see the ignored tests below.
#[test]
fn installed_fixtures_match_the_same_rows() {
    let mut cases_run = 0;
    for path in [
        "detect/installedVersion.json",
        "detect/installedFlavor.json",
        "detect/launchTarget.json",
    ] {
        let mut hits_seen = 0;
        run_cases(path, |name, case| {
            let (rows, os) = (inventory(case), os_of(&case["input"]["platform"]));
            let want = case["output"].as_object().expect("output");
            let needles = strings(&case["input"]["needles"]);
            assert_eq!(want.len(), needles.len(), "{path} {name}");
            for needle in &needles {
                let hits = matching(&rows, needle, os);
                let want = &want[key(needle)];
                assert_eq!(want.is_null(), hits.is_empty(), "{path} {name}: {needle:?}");
                hits_seen += hits.len();
                match (path, want) {
                    (_, Value::Null) => {}
                    ("detect/installedVersion.json", v) => {
                        assert!(
                            hits.iter().any(|h| Some(h.version.as_str()) == v.as_str()),
                            "{name}: {needle:?}"
                        );
                    }
                    ("detect/installedFlavor.json", v) => {
                        let flavor: Option<Flavor> =
                            serde_json::from_value(v.clone()).expect("flavor");
                        assert!(
                            hits.iter().any(|h| h.flavor == flavor),
                            "{name}: {needle:?}"
                        );
                    }
                    (_, v) => {
                        // A (null, null) answer is a row with neither, or no launch data at all.
                        let (p, l) = (v["path"].as_str(), v["location"].as_str());
                        assert!(
                            hits.iter().any(|h| {
                                let (hp, hl) = (
                                    h.path.as_deref().filter(|s| !s.is_empty()),
                                    h.location.as_deref().filter(|s| !s.is_empty()),
                                );
                                (hp, hl) == (p, l)
                            }),
                            "{name}: {needle:?}"
                        );
                    }
                }
                cases_run += 1;
            }
        });
        assert!(hits_seen > 0, "{path}: nothing matched anything");
    }
    assert_eq!(cases_run, 3 * 5 * 23, "needle checks run");
}

#[test]
#[ignore = "needs molt_core::version::cmp_version, which lands with WP-S1"]
fn installed_version_fixtures() {
    let mut found = 0;
    let ran = run_cases("detect/installedVersion.json", |name, case| {
        let (rows, os) = (inventory(case), os_of(&case["input"]["platform"]));
        let want = case["output"].as_object().expect("output");
        for needle in strings(&case["input"]["needles"]) {
            let got = installed_version(&rows, &needle, os);
            assert_eq!(got, want[key(&needle)].as_str(), "{name}: {needle:?}");
            found += usize::from(got.is_some());
        }
    });
    assert_eq!(ran, 5);
    assert!(found > 0);
}

#[test]
#[ignore = "needs molt_core::version::cmp_version, which lands with WP-S1"]
fn installed_flavor_fixtures() {
    let mut found = 0;
    let ran = run_cases("detect/installedFlavor.json", |name, case| {
        let (rows, os) = (inventory(case), os_of(&case["input"]["platform"]));
        let want = case["output"].as_object().expect("output");
        for needle in strings(&case["input"]["needles"]) {
            let got = installed_flavor(&rows, &needle, os);
            let want: Option<Flavor> =
                serde_json::from_value(want[key(&needle)].clone()).expect("flavor");
            assert_eq!(got, want, "{name}: {needle:?}");
            found += usize::from(got.is_some());
        }
    });
    assert_eq!(ran, 5);
    assert!(found > 0);
}

#[test]
#[ignore = "needs molt_core::version::cmp_version, which lands with WP-S1"]
fn launch_target_fixtures() {
    let mut known = 0;
    let ran = run_cases("detect/launchTarget.json", |name, case| {
        let (rows, os) = (inventory(case), os_of(&case["input"]["platform"]));
        let want = case["output"].as_object().expect("output");
        for needle in strings(&case["input"]["needles"]) {
            let want = &want[key(&needle)];
            match launch_lookup(&rows, &needle, os) {
                LaunchLookup::NotInstalled => assert!(want.is_null(), "{name}: {needle:?}"),
                // The fixture stubs `platform.launchTargetFor` to find nothing, so a row that
                // needs the lookup ends as `{ path: null, location: null }`.
                LaunchLookup::NeedsLookup(_) => {
                    assert_eq!(want["path"], Value::Null, "{name}: {needle:?}");
                    assert_eq!(want["location"], Value::Null, "{name}: {needle:?}");
                }
                LaunchLookup::Known(t) => {
                    assert_eq!(
                        t.path.as_deref(),
                        want["path"].as_str(),
                        "{name}: {needle:?}"
                    );
                    assert_eq!(
                        t.location.as_deref(),
                        want["location"].as_str(),
                        "{name}: {needle:?}"
                    );
                    known += 1;
                }
            }
        }
    });
    assert_eq!(ran, 5);
    assert!(known > 0);
}

#[test]
#[ignore = "needs molt_core::version::cmp_version, which lands with WP-S1"]
fn best_match_is_the_highest_version_and_the_last_of_equals() {
    let rec = |name: &str, version: &str, flavor: Flavor| InventoryRecord {
        name: name.into(),
        version: version.into(),
        flavor: Some(flavor),
        path: None,
        location: None,
    };
    let rows = [
        rec("7-Zip 23.01", "23.01", Flavor::Exe),
        rec("7-Zip 26.02", "26.02", Flavor::Msi),
        rec("7-Zip (copy)", "26.02", Flavor::Exe),
        rec("Other", "99", Flavor::Exe),
    ];
    let best = best_match(&rows, "7zip", Os::Windows).expect("a match");
    assert_eq!(
        (best.version.as_str(), best.flavor),
        ("26.02", Some(Flavor::Exe))
    );
}

// --- core.pickLaunchFile -----------------------------------------------------------------

#[test]
fn pick_launch_file_fixtures() {
    let mut picked = 0;
    let ran = run_cases("launch/pickLaunchFile.json", |name, case| {
        let i = &case["input"];
        // `(files || []).map(String)`: a null manifest is empty, a null entry is the file "null".
        let files: Vec<String> = i["files"]
            .as_array()
            .map(|a| a.iter().map(js_string).collect())
            .unwrap_or_default();
        let exec: Option<Vec<String>> = i.get("execFiles").filter(|v| !v.is_null()).map(strings);
        let is_exec = |p: &str| exec.as_ref().is_some_and(|e| e.iter().any(|f| f == p));
        let got = pick_launch_file(
            &files,
            text_or_empty(&i["repoName"]),
            os_of(&i["platform"]),
            exec.as_ref().map(|_| &is_exec as &dyn Fn(&str) -> bool),
        );
        assert_eq!(got.as_deref(), case["output"].as_str(), "{name}");
        picked += usize::from(got.is_some());
    });
    assert_eq!(ran, 91);
    assert!(picked > 0 && picked < ran, "the fixture has both outcomes");
}

// --- assertions ported from git-updater's test/detect.test.js --------------------------
//
// The fixture holds every one of these as a row (360 pairs, sources: detect.test.js); they
// are repeated here as the named reasons the rules exist.

#[test]
fn a_human_facing_name_rarely_spells_the_repo_name() {
    let win = |n, t| name_matches(n, t, Os::Windows);
    assert!(win("Brave", "brave-browser"));
    assert!(win("Notepad++", "notepad-plus-plus"));
    assert!(win("7-Zip 26.02 (x64 edition)", "7zip"));
    assert!(
        win("Mozilla Firefox", "firefox"),
        "a vendor prefix is a token, not noise"
    );
    assert!(win("Git version 2.53.0", "git"));
    assert!(name_matches("OBS Studio.app", "obs-studio", Os::Macos));
    assert!(name_matches("Claude.app", "claude", Os::Macos));
}

/// D8-K5: Linux matches package identifiers, the needle being the only shorter side.
#[test]
fn linux_matches_identifiers_exactly_and_only_one_way() {
    let linux = |n, t| name_matches(n, t, Os::Linux);
    assert!(linux("bedrock-panel", "bedrock-panel"));
    assert!(linux("7zip", "7zip"), "the package is 7zip, not 7-Zip");
    assert!(
        linux("joplin-desktop", "joplin"),
        "a packaging suffix is its own token"
    );
    assert!(
        linux("OBS Studio", "obs-studio"),
        "flatpak and snap report a human name"
    );
    assert!(
        !linux("git", "git-updater"),
        "the git package is not git-updater"
    );
    assert!(!linux("code", "vscode-insiders"));
    // The same shape elsewhere stays open: the extra words land on either side.
    assert!(name_matches("git", "git-updater", Os::Windows));
    assert!(name_matches("OBS Studio", "obs-studio-portable", Os::Macos));
    assert!(!name_matches("Brave", "brave-browser", Os::Linux));
}

/// The reported bug: GNU ed matched "bedrock-panel" because "bedrockpanel" contains "ed".
#[test]
fn a_letter_run_that_is_not_a_token_is_not_a_match() {
    for os in [Os::Linux, Os::Windows, Os::Macos] {
        assert!(!name_matches("ed", "bedrock-panel", os), "{os:?}");
    }
    assert!(!name_matches("bc", "libbcrypt", Os::Linux));
    assert!(!name_matches("at", "catalina", Os::Linux));
    assert!(!name_matches("iw", "kiwix", Os::Linux));
    assert!(!name_matches("libtesseract5", "tesseract", Os::Linux));
}

#[test]
fn a_token_match_is_contiguous_and_covers_the_whole_other_name() {
    assert!(name_matches("obs-studio-32.2.2", "obs-studio", Os::Linux));
    assert!(!name_matches("obs-tools-studio", "obs-studio", Os::Linux));
    assert!(!name_matches("brave-studio", "obs-studio", Os::Linux));
}

#[test]
fn two_letter_names_match_themselves_and_one_letter_never_does() {
    assert!(name_matches("uv", "uv", Os::Linux));
    assert!(name_matches("act", "act", Os::Linux));
    assert!(!name_matches("e", "ed", Os::Linux));
    assert!(!name_matches("e", "e", Os::Windows));
}

#[test]
fn empty_and_junk_input_never_matches() {
    assert!(!name_matches("", "bedrock-panel", Os::Linux));
    assert!(!name_matches("bedrock-panel", "", Os::Linux));
    assert!(!name_matches("---", "bedrock-panel", Os::Linux));
    assert!(!name_matches("---", "---", Os::Windows));
}

/// The process rule on top: `/usr/bin/ed` is a process too, and Linux `comm` is cut at 15.
#[test]
fn process_names_take_the_same_token_rule_and_the_comm_truncation() {
    assert!(!proc_matches("ed", "bedrock-panel", Os::Linux));
    // A name of 15 normalised characters that starts the needle is `comm` cut short...
    assert!(proc_matches(
        "abcdefghijklmno",
        "abcdefghijklmnopqrst",
        Os::Linux
    ));
    assert!(proc_matches(
        "abcde-fghij-klmno",
        "abcdefghijklmnopqrst",
        Os::Linux
    ));
    // ...fourteen is just a shorter name, and the prefix must really be one.
    assert!(!proc_matches(
        "abcdefghijklmn",
        "abcdefghijklmnopqrst",
        Os::Linux
    ));
    assert!(!proc_matches(
        "abcdefghijklmnx",
        "abcdefghijklmnopqrst",
        Os::Linux
    ));
}

// --- pickLaunchFile behaviours the fixture rows do not isolate --------------------------

fn pick(files: &[&str], repo: &str, os: Os) -> Option<String> {
    let files: Vec<String> = files.iter().map(|s| (*s).to_owned()).collect();
    pick_launch_file(&files, repo, os, None)
}

/// An exact name beats a partial one even when it is nested deeper and listed later.
#[test]
fn windows_exact_name_beats_partial_name_beats_depth() {
    for files in [
        ["tool-extra.exe", "bin/tool.exe"],
        ["bin/tool.exe", "tool-extra.exe"],
    ] {
        assert_eq!(
            pick(&files, "tool", Os::Windows).as_deref(),
            Some("bin/tool.exe")
        );
    }
    // Equal scores keep manifest order: the first of two same-depth, same-length exes.
    assert_eq!(
        pick(&["a/x.exe", "b/x.exe"], "zzz", Os::Windows).as_deref(),
        Some("a/x.exe")
    );
    assert_eq!(
        pick(&["b/x.exe", "a/x.exe"], "zzz", Os::Windows).as_deref(),
        Some("b/x.exe")
    );
    // Backslash manifests are normalised.
    assert_eq!(
        pick(&["app\\Tool.EXE"], "tool", Os::Windows).as_deref(),
        Some("app/Tool.EXE")
    );
}

/// Noise executables are only dropped when something else is left.
#[test]
fn windows_noise_is_dropped_only_when_something_else_remains() {
    assert_eq!(
        pick(&["unins000.exe", "app.exe"], "zzz", Os::Windows).as_deref(),
        Some("app.exe")
    );
    assert_eq!(
        pick(&["unins000.exe", "setup.exe"], "zzz", Os::Windows).as_deref(),
        Some("setup.exe")
    );
}

#[test]
fn execute_bit_narrows_linux_candidates_only_when_it_finds_something() {
    let files: Vec<String> = ["bin/run", "tool", "data"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let only_run = |p: &str| p == "bin/run";
    assert_eq!(
        pick_launch_file(&files, "zzz", Os::Linux, Some(&only_run)).as_deref(),
        Some("bin/run")
    );
    let none = |_: &str| false;
    assert_eq!(
        pick_launch_file(&files, "zzz", Os::Linux, Some(&none)).as_deref(),
        Some("tool")
    );
}
