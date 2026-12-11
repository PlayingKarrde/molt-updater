//! Shared helpers for the catalog fixture tests.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use molt_catalog::CatalogEntry;
use molt_core::RepoRef;
use molt_core::host::Os;
use molt_core::inventory::InventoryRecord;
use serde_json::Value;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A fixture file, parsed.
pub fn fixture(rel: &str) -> Value {
    let path = fixtures_dir().join(rel);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

pub fn cases(fx: &Value) -> &Vec<Value> {
    fx["cases"].as_array().expect("cases")
}

/// The case count `fixtures/index.json` records for a fixture file.
pub fn indexed_cases(rel: &str) -> usize {
    let index = fixture("index.json");
    let hits: Vec<&Value> = index["fixtures"]
        .as_array()
        .expect("fixtures")
        .iter()
        .filter(|f| f["path"] == rel)
        .collect();
    assert_eq!(hits.len(), 1, "{rel} must be listed once in index.json");
    hits[0]["cases"].as_u64().expect("cases") as usize
}

/// JS platform spelling to `Os`. `None` for a platform Molt has no `Os` for (`freebsd`).
pub fn os(platform: &str) -> Option<Os> {
    match platform {
        "win32" => Some(Os::Windows),
        "darwin" => Some(Os::Macos),
        "linux" => Some(Os::Linux),
        _ => None,
    }
}

pub fn str_list(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|s| s.as_str().expect("string").to_owned())
        .collect()
}

/// A fixture catalog entry (`{ name, repo, match: {source, flags}, linux?, platforms? }`)
/// as a `CatalogEntry`. A missing or null `platforms` is `None` (everywhere), as in JS.
pub fn entry(v: &Value) -> CatalogEntry {
    CatalogEntry {
        name: v["name"].as_str().expect("name").to_owned(),
        repo: v["repo"]
            .as_str()
            .expect("repo")
            .parse()
            .expect("repo parses"),
        r#match: v
            .get("match")
            .filter(|m| !m.is_null())
            .map(|m| m["source"].as_str().expect("source").to_owned()),
        linux: v.get("linux").map(str_list).unwrap_or_default(),
        platforms: v.get("platforms").filter(|p| !p.is_null()).map(|p| {
            str_list(p)
                .iter()
                .map(|s| os(s).unwrap_or_else(|| panic!("platform {s}")))
                .collect()
        }),
    }
}

/// A registry-shaped `{ DisplayName, DisplayVersion }` row as an inventory record. A
/// missing or null field is the empty string (JS reads both as falsy: `DisplayName || ''`,
/// `DisplayVersion || ''`).
pub fn record(v: &Value) -> InventoryRecord {
    let field = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    InventoryRecord {
        name: field("DisplayName"),
        version: field("DisplayVersion"),
        flavor: None,
        path: None,
        location: None,
    }
}

/// `installed` is `null` in one fixture case: JS treats that as an empty inventory.
pub fn records(v: &Value) -> Vec<InventoryRecord> {
    v.as_array()
        .map(|a| a.iter().map(record).collect())
        .unwrap_or_default()
}

pub fn repos(names: &[String]) -> BTreeSet<RepoRef> {
    names.iter().map(|s| s.parse().expect("repo")).collect()
}
