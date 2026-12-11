//! Shared plumbing for the golden-fixture tests: load a fixture, run every case, and prove
//! the number of cases run is the number `fixtures/index.json` lists.
#![allow(dead_code)] // each test binary uses a different part

use std::path::PathBuf;

use molt_core::inventory::{InventoryRecord, ProcessRecord};
use serde_json::Value;

pub fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

pub fn read_json(relative: &str) -> Value {
    let path = fixtures_dir().join(relative);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The case count `fixtures/index.json` records for a fixture file.
pub fn index_count(relative: &str) -> usize {
    let index = read_json("index.json");
    let entry = index["fixtures"]
        .as_array()
        .expect("index.json has a fixtures array")
        .iter()
        .find(|f| f["path"] == relative)
        .unwrap_or_else(|| panic!("{relative} is not listed in fixtures/index.json"));
    entry["cases"].as_u64().expect("cases is a number") as usize
}

/// Every fixture path in `fixtures/index.json` under a directory prefix.
pub fn index_paths(prefix: &str) -> Vec<String> {
    read_json("index.json")["fixtures"]
        .as_array()
        .expect("index.json has a fixtures array")
        .iter()
        .map(|f| f["path"].as_str().expect("path").to_owned())
        .filter(|p| p.starts_with(prefix))
        .collect()
}

/// Runs `f` on every case of a fixture, and asserts that the file, the index and the number of
/// cases actually run all agree. Returns that number.
pub fn run_cases(relative: &str, mut f: impl FnMut(&str, &Value)) -> usize {
    let fixture = read_json(relative);
    let cases = fixture["cases"].as_array().expect("cases is an array");
    let expected = index_count(relative);
    assert_eq!(
        cases.len(),
        expected,
        "{relative}: file vs fixtures/index.json"
    );
    let mut ran = 0;
    for case in cases {
        // A few cases are named after a JS value that is not text.
        let name = case["name"]
            .as_str()
            .map_or_else(|| case["name"].to_string(), str::to_owned);
        f(&name, case);
        ran += 1;
    }
    assert_eq!(
        ran, expected,
        "{relative}: cases run vs fixtures/index.json"
    );
    assert!(ran > 0, "{relative}: no cases ran");
    ran
}

/// Asserts that every fixture under `prefix` is one of `covered` (so a new fixture file
/// cannot go untested) and returns the total number of cases those files hold.
pub fn assert_directory_covered(prefix: &str, covered: &[&str]) -> usize {
    let mut listed = index_paths(prefix);
    listed.sort();
    let mut mine: Vec<String> = covered.iter().map(|s| (*s).to_owned()).collect();
    mine.sort();
    assert_eq!(
        listed, mine,
        "fixtures under {prefix} vs the files these tests run"
    );
    covered.iter().map(|p| index_count(p)).sum()
}

pub fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("expected an array, got {value}"))
        .iter()
        .map(|v| {
            v.as_str()
                .unwrap_or_else(|| panic!("expected a string, got {v}"))
                .to_owned()
        })
        .collect()
}

/// A JSON string, or "" for null (git-updater treats a missing text as empty).
pub fn text_or_empty(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}

pub fn records(value: &Value) -> Vec<InventoryRecord> {
    serde_json::from_value(value.clone()).unwrap_or_else(|e| panic!("records {value}: {e}"))
}

/// Fixture processes carry the pid as text; `ProcessRecord.pid` is a `u32`. JS `Number(pid)`
/// ignores surrounding whitespace, so the expectation is trimmed and parsed.
pub fn processes(value: &Value) -> Vec<ProcessRecord> {
    value
        .as_array()
        .expect("processes is an array")
        .iter()
        .map(|p| ProcessRecord {
            name: p["name"].as_str().expect("process name").to_owned(),
            pid: p["pid"]
                .as_str()
                .expect("pid is text in the fixtures")
                .trim()
                .parse()
                .expect("fixture pids are numbers"),
            started_at: None,
        })
        .collect()
}

/// A JS `files` argument: `null` and missing mean none, and a `null` entry is an empty path
/// (`(files || []).filter(Boolean)`).
pub fn paths_or_empty(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|a| a.iter().map(|v| text_or_empty(v).to_owned()).collect())
        .unwrap_or_default()
}

/// JS `String(value)` for the JSON values the fixtures put in a manifest: `null` is the text
/// "null" and a number is its digits. (git-updater stringifies manifest entries, so a `null`
/// becomes a file called `null`; Rust manifests are strings and cannot hold one.)
pub fn js_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}
