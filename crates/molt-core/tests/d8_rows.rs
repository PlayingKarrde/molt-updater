//! Every D8 ID that code or a test cites must have a row in
//! `docs/decisions/D8-parity-deviations.md`, and the table must hold the rows the Phase 1
//! gate review (R1) required. A departure with no row is a departure nobody approved.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read_dir").flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != "target" && name != ".git" {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// `D8-F12`, `D8-K3`: every `D8-` followed by F or K and digits.
fn ids_in(text: &str) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let mut rest = text;
    while let Some(at) = rest.find("D8-") {
        let tail = &rest[at + 3..];
        let mut chars = tail.chars();
        if let Some(kind @ ('F' | 'K')) = chars.next() {
            let digits: String = chars.take_while(char::is_ascii_digit).collect();
            if !digits.is_empty() {
                ids.insert(format!("D8-{kind}{digits}"));
            }
        }
        rest = tail;
    }
    ids
}

/// The IDs that start a table row of the D8 document.
fn rows(doc: &str) -> BTreeSet<String> {
    doc.lines()
        .filter_map(|l| l.strip_prefix("| "))
        .map(|l| l.split(' ').next().unwrap_or(""))
        .filter(|id| ids_in(id).len() == 1)
        .map(str::to_owned)
        .collect()
}

#[test]
fn every_cited_d8_id_has_a_row() {
    let root = workspace();
    let doc = fs::read_to_string(root.join("docs/decisions/D8-parity-deviations.md"))
        .expect("D8 document");
    let rows = rows(&doc);

    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files);
    rust_files(&root.join("apps"), &mut files);
    assert!(files.len() > 50, "only {} files scanned", files.len());

    let mut cited = BTreeSet::new();
    for f in &files {
        cited.extend(ids_in(&fs::read_to_string(f).expect("read source")));
    }
    assert!(cited.len() >= 10, "found only {cited:?}");
    let missing: Vec<_> = cited.difference(&rows).collect();
    assert!(
        missing.is_empty(),
        "cited but not in the D8 table: {missing:?}"
    );
}

#[test]
fn the_d8_table_is_complete() {
    let doc = fs::read_to_string(workspace().join("docs/decisions/D8-parity-deviations.md"))
        .expect("D8 document");
    let want: BTreeSet<String> = (1..=22)
        .map(|n| format!("D8-F{n}"))
        .chain((1..=5).map(|n| format!("D8-K{n}")))
        .collect();
    assert_eq!(rows(&doc), want);
}
