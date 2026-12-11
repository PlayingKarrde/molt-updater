//! Shared helpers for the fixture-driven tests: loading `fixtures/`, turning the fixtures'
//! JS spellings into molt-core types, and checking counts against `fixtures/index.json`.
//! Everything the code under test reads (platform, arch, distro release) comes from the
//! fixture case; nothing is read from the machine running the tests.
#![allow(dead_code)]

use std::path::PathBuf;

use molt_core::config::AppDef;
use molt_core::host::{Arch, Flavor, HostInfo, Os, OsRelease};
use molt_core::release::Asset;
use molt_core::{AppType, RepoRef};
use serde_json::{Value, json};

pub fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

pub fn load(rel: &str) -> Value {
    let path = fixtures_dir().join(rel);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The number of cases `fixtures/index.json` lists for a fixture file.
pub fn index_cases(rel: &str) -> usize {
    let index = load("index.json");
    let files = index["fixtures"].as_array().expect("index.fixtures");
    let entry = files
        .iter()
        .find(|f| f["path"] == rel)
        .unwrap_or_else(|| panic!("{rel} is not in fixtures/index.json"));
    entry["cases"].as_u64().expect("cases") as usize
}

pub fn cases(fixture: &Value) -> &Vec<Value> {
    fixture["cases"].as_array().expect("cases")
}

/// Asserts that a run executed exactly the number of cases the index lists. A loop over an
/// empty or truncated fixture would otherwise pass.
pub fn assert_count(rel: &str, fixture: &Value, executed: usize) {
    let listed = index_cases(rel);
    assert_eq!(cases(fixture).len(), listed, "{rel}: file vs index.json");
    assert_eq!(executed, listed, "{rel}: cases executed vs index.json");
    assert!(executed > 0, "{rel}: nothing was executed");
}

pub fn os(platform: &str) -> Os {
    serde_json::from_value(json!(platform)).unwrap_or_else(|e| panic!("platform {platform}: {e}"))
}

pub fn arch(a: &str) -> Arch {
    serde_json::from_value(json!(a)).unwrap_or_else(|e| panic!("arch {a}: {e}"))
}

pub fn flavor(v: &Value) -> Option<Flavor> {
    if v.is_null() {
        None
    } else {
        Some(serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("flavor {v}: {e}")))
    }
}

pub fn os_release(v: &Value) -> Option<OsRelease> {
    // `String(host.versionId)`: a number is its decimal text.
    let text = |f: &Value| match f {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    if v.is_null() {
        None
    } else {
        Some(OsRelease {
            // A missing id or version is falsy in JS and always scores 0; empty says so.
            id: text(&v["id"]),
            version_id: text(&v["versionId"]),
        })
    }
}

/// `host` is the fixture's `{ id, versionId }` or null.
pub fn host(platform: &str, arch_name: &str, host: &Value) -> HostInfo {
    HostInfo {
        os: os(platform),
        arch: arch(arch_name),
        os_release: os_release(host),
    }
}

pub fn asset(name: &str, size: u64) -> Asset {
    Asset {
        name: name.to_owned(),
        size,
        download_url: format!("https://example.invalid/download/{name}"),
        digest: None,
    }
}

/// Fixtures pass either bare names or `{ name, size }`.
pub fn assets(v: &Value) -> Vec<Asset> {
    // `assets || []`: a null list is an empty one.
    let empty = Vec::new();
    v.as_array()
        .unwrap_or(&empty)
        .iter()
        .map(|a| match a {
            Value::String(s) => asset(s, 0),
            o => asset(
                o["name"].as_str().expect("asset name"),
                o["size"].as_u64().unwrap_or(0),
            ),
        })
        .collect()
}

pub fn names(assets: &[Asset]) -> Vec<&str> {
    assets.iter().map(|a| a.name.as_str()).collect()
}

pub fn app_type(v: &str) -> AppType {
    serde_json::from_value(json!(v)).unwrap_or_else(|e| panic!("type {v}: {e}"))
}

pub fn app(app_type: AppType) -> AppDef {
    AppDef::new(RepoRef::new("o".to_owned(), "tool".to_owned()), app_type)
}
