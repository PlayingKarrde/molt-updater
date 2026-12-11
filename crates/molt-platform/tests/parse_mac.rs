//! macOS parsers against the golden fixtures (`fixtures/platform/mac/`).

mod common;

use common::*;
use molt_platform::parse::{
    LICENCE_AGREEMENT, PKG_IN_DMG, STORE_MANAGED, ToolResult, macos_info_plist_version,
    macos_is_installed_app_path, macos_mount_failure, macos_stderr_reason, macos_system_profiler,
    unix_ps,
};

const FIXTURES: [&str; 7] = [
    "platform/mac/constants.json",
    "platform/mac/isInstalledAppPath.json",
    "platform/mac/mountFailure.json",
    "platform/mac/parseInfoPlistXml.json",
    "platform/mac/parsePs.json",
    "platform/mac/parseSystemProfiler.json",
    "platform/mac/stderrReason.json",
];

#[test]
fn every_mac_fixture_is_run() {
    // 1 + 49 + 13 + 12 + 4 + 12 + 12
    assert_eq!(assert_directory_covered("platform/mac/", &FIXTURES), 103);
}

fn dirs(case: &serde_json::Value) -> Vec<String> {
    strings(&case["input"]["dirs"])
}

#[test]
fn system_profiler_fixtures() {
    let ran = run_cases("platform/mac/parseSystemProfiler.json", |name, case| {
        let dirs = dirs(case);
        let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
        let got = macos_system_profiler(case["input"]["text"].as_str().expect("text"), &dirs);
        if let Some(error) = case.get("error") {
            // "corpus: not-an-array": git-updater throws "rows is not iterable" (a TypeError)
            // when `SPApplicationsDataType` is an object. `Vec` has no room for an error, so
            // the port returns nothing; macOS then falls back to the directory scan, which is
            // what the fallback is for. Not in D8; reported to the coordinator.
            assert_eq!(error["type"], "TypeError", "{name}");
            assert_eq!(name, "corpus: not-an-array");
            assert!(got.is_empty(), "{name}");
        } else {
            assert_eq!(got, records(&case["output"]), "{name}");
        }
    });
    assert_eq!(ran, 12);
}

#[test]
fn info_plist_fixtures() {
    let ran = run_cases("platform/mac/parseInfoPlistXml.json", |name, case| {
        let got = macos_info_plist_version(case["input"]["text"].as_str().expect("text"));
        assert_eq!(got.as_deref(), case["output"].as_str(), "{name}");
    });
    assert_eq!(ran, 12);
}

#[test]
fn ps_fixtures() {
    let ran = run_cases("platform/mac/parsePs.json", |name, case| {
        let got = unix_ps(case["input"]["text"].as_str().expect("text"));
        assert_eq!(got, processes(&case["output"]), "{name}");
    });
    assert_eq!(ran, 4);
}

#[test]
fn installed_app_path_fixtures() {
    let mut accepted = 0;
    let ran = run_cases("platform/mac/isInstalledAppPath.json", |name, case| {
        let dirs = dirs(case);
        let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
        // `String(appPath || '')`: null, undefined, numbers and objects are never a path.
        let path = text_or_empty(&case["input"]["path"]);
        let got = macos_is_installed_app_path(path, &dirs);
        assert_eq!(got, case["output"].as_bool().expect("bool"), "{name}");
        accepted += usize::from(got);
    });
    assert_eq!(ran, 49);
    // Not vacuous: the fixture has both answers.
    assert_eq!(accepted, 12);
}

#[test]
fn stderr_reason_fixtures() {
    let ran = run_cases("platform/mac/stderrReason.json", |name, case| {
        let err = text_or_empty(&case["input"]["result"]["err"]);
        let tool = case["input"]["tool"].as_str().expect("tool");
        let got = macos_stderr_reason(err, tool);
        assert_eq!(got.as_deref(), case["output"].as_str(), "{name}");
    });
    assert_eq!(ran, 12);
}

#[test]
fn mount_failure_fixtures() {
    let ran = run_cases("platform/mac/mountFailure.json", |name, case| {
        let attach = &case["input"]["attach"];
        let result = ToolResult {
            code: attach["code"].as_i64().map(|c| c as i32),
            timed_out: attach["timedOut"].as_bool().unwrap_or(false),
            err: text_or_empty(&attach["err"]).to_owned(),
        };
        let got = macos_mount_failure(
            &result,
            case["input"]["hasLicence"].as_bool().expect("bool"),
        );
        assert_eq!(Some(got.as_str()), case["output"].as_str(), "{name}");
    });
    assert_eq!(ran, 13);
}

#[test]
fn constants_fixture() {
    let ran = run_cases("platform/mac/constants.json", |_, case| {
        let out = &case["output"];
        assert_eq!(out["LICENCE_AGREEMENT"], LICENCE_AGREEMENT);
        assert_eq!(out["PKG_IN_DMG"], PKG_IN_DMG);
        assert_eq!(strings(&out["STORE_MANAGED"]), STORE_MANAGED);
    });
    assert_eq!(ran, 1);
}

// --- assertions ported from git-updater's test/platform.test.js that read best as prose ---

fn profile(rows: &str) -> String {
    format!("{{\"SPApplicationsDataType\":[{rows}]}}")
}

const MAC_DIRS: [&str; 2] = ["/Applications", "/Users/example/Applications"];

/// Store-managed apps are the one provenance rule, and every other provenance is kept.
#[test]
fn only_store_provenances_are_excluded() {
    let row = |name: &str, from: &str| {
        format!(
            "{{\"_name\":\"{name}\",\"version\":\"1.0\",\"path\":\"/Applications/{name}.app\",\"obtained_from\":\"{from}\"}}"
        )
    };
    let rows: Vec<String> = [
        "apple",
        "apple_sw",
        "mac_app_store",
        "identified_developer",
        "unknown",
        "other",
    ]
    .iter()
    .enumerate()
    .map(|(i, from)| row(&format!("App{i}"), from))
    .collect();
    let got = macos_system_profiler(&profile(&rows.join(",")), &MAC_DIRS);
    let names: Vec<&str> = got.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["App3", "App4", "App5"]);
}

/// A scan with no app directories finds nothing, never "everything".
#[test]
fn no_app_dirs_means_no_apps() {
    let text = profile("{\"_name\":\"A\",\"version\":\"1\",\"path\":\"/Applications/A.app\"}");
    assert!(macos_system_profiler(&text, &[]).is_empty());
    assert_eq!(macos_system_profiler(&text, &MAC_DIRS).len(), 1);
}

/// A name or version that is not text cannot be a record.
#[test]
fn system_profiler_rows_of_the_wrong_shape_are_skipped() {
    let text = profile(
        "null, 5, {\"_name\":7,\"version\":\"1\",\"path\":\"/Applications/A.app\"}, \
         {\"_name\":\"B\",\"version\":3,\"path\":\"/Applications/B.app\"}, \
         {\"_name\":\"C\",\"version\":\"1\",\"path\":null}, \
         {\"_name\":\"D\",\"version\":\"1\",\"path\":\"/Applications/D.app\"}",
    );
    let got = macos_system_profiler(&text, &MAC_DIRS);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].name, "D");
}

#[test]
fn ps_pids_that_do_not_fit_are_dropped() {
    let got = unix_ps("99999999999 big\n 5 ok\n");
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].name.as_str(), got[0].pid), ("ok", 5));
}

/// A bundle nested inside another bundle is a helper, not an installed app, even one folder
/// below an app directory (clause 2 of git-updater's `isInstalledAppPath`).
#[test]
fn a_bundle_inside_a_bundle_is_not_an_installed_app() {
    assert!(!macos_is_installed_app_path(
        "/Applications/Foo.app/Helper.app",
        &["/Applications"]
    ));
    assert!(macos_is_installed_app_path(
        "/Applications/Foo/Helper.app",
        &["/Applications"]
    ));
    // A directory called `..x` is refused by the same prefix test git-updater applies.
    assert!(!macos_is_installed_app_path(
        "/Applications/..x/App.app",
        &["/Applications"]
    ));
    assert!(macos_is_installed_app_path(
        "/Applications/.x/App.app",
        &["/Applications"]
    ));
}

#[test]
fn ps_lines_follow_the_pattern_they_were_recorded_with() {
    // A line of nothing but a pid and one space has no command.
    assert!(unix_ps("5 \n12\n").is_empty());
    // A lone carriage return inside the command is not matched by `.`, so the row is lost.
    assert!(unix_ps(" 5 a\rb\n").is_empty());
    // Whitespace-only commands: the pattern gives back one separator character to be the
    // command, so it is the LAST whitespace character (a non-breaking space counts).
    let got = unix_ps("  5 \u{a0} \n");
    assert_eq!((got[0].name.as_str(), got[0].pid), (" ", 5));
    let got = unix_ps("  5 \u{a0} \u{a0}\n");
    assert_eq!((got[0].name.as_str(), got[0].pid), ("\u{a0}", 5));
    // The pid is read greedily and the rest is the command, spaces kept inside.
    let got = unix_ps("1234 Isolated Web Co\n");
    assert_eq!(
        (got[0].name.as_str(), got[0].pid),
        ("Isolated Web Co", 1234)
    );
}
