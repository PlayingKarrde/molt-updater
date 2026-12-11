#![allow(dead_code)]

use molt_store::{MoltPaths, Store};

/// A store in two fresh temp folders. Keep the `TempDir` alive for the test's length.
pub fn temp_store() -> (tempfile::TempDir, Store) {
    let root = tempfile::tempdir().unwrap();
    let paths = MoltPaths::at(root.path().join("config"), root.path().join("data"));
    (root, Store::new(paths))
}

/// The names in a folder, sorted.
pub fn names(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}
