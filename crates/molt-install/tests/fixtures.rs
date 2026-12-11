//! Golden fixtures for WP-S8: `fixtures/install/{safeJoin,safeLinkTarget,stripDirs}.json`
//! and `fixtures/installer/detectInstallerKind.json`. (`guessKind` and `installerCmd` run in
//! `molt-core`; `renameWithRetry` belongs to O3.)
//!
//! Every case is executed and the count is asserted against `fixtures/index.json`. Paths are
//! compared with `/` separators so the same fixtures hold on Windows.

#[path = "common_archive/mod.rs"]
mod common;

use std::path::{Path, PathBuf};

use common::*;
use molt_core::config::InstallerKind;
use molt_install::archive::{safe_join, safe_link_target, strip_dirs};
use molt_install::installer::sniff_file;
use molt_install::sniff_installer_kind;
use serde_json::Value;

fn norm(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// `null` in a fixture is JS `undefined`/`null`, which `String(name || '')` makes empty.
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

#[test]
fn safe_join_fixtures() {
    const REL: &str = "install/safeJoin.json";
    let fixture = load(REL);
    let (mut executed, mut allowed, mut refused) = (0, 0, 0);
    for case in cases(&fixture) {
        let input = &case["input"];
        let dest = PathBuf::from(input["destDir"].as_str().unwrap());
        let got = safe_join(&dest, text(&input["name"])).map(|p| norm(&p));
        let want = case["output"].as_str().map(str::to_owned);
        assert_eq!(got, want, "{REL}: {}", case["name"]);
        executed += 1;
        if want.is_some() {
            allowed += 1;
        } else {
            refused += 1;
        }
    }
    // Both outcomes are really exercised.
    assert!(
        allowed > 40 && refused > 60,
        "{allowed} allowed, {refused} refused"
    );
    assert_count(REL, &fixture, executed);
}

#[test]
fn safe_link_target_fixtures() {
    const REL: &str = "install/safeLinkTarget.json";
    let fixture = load(REL);
    let (mut executed, mut allowed, mut refused) = (0, 0, 0);
    for case in cases(&fixture) {
        let input = &case["input"];
        let got = safe_link_target(
            Path::new(input["destDir"].as_str().unwrap()),
            Path::new(input["baseDir"].as_str().unwrap()),
            text(&input["linkname"]),
        )
        .map(|p| norm(&p));
        let want = case["output"].as_str().map(str::to_owned);
        assert_eq!(got, want, "{REL}: {}", case["name"]);
        executed += 1;
        if want.is_some() {
            allowed += 1;
        } else {
            refused += 1;
        }
    }
    assert!(
        allowed >= 8 && refused >= 8,
        "{allowed} allowed, {refused} refused"
    );
    assert_count(REL, &fixture, executed);
}

#[test]
fn strip_dirs_fixtures() {
    const REL: &str = "install/stripDirs.json";
    let fixture = load(REL);
    let mut executed = 0;
    for case in cases(&fixture) {
        let input = &case["input"];
        let dir = tempfile::tempdir().unwrap();
        for entry in input["tree"].as_array().unwrap() {
            let entry = entry.as_str().unwrap();
            let path = dir.path().join(entry.trim_end_matches('/'));
            if entry.ends_with('/') {
                std::fs::create_dir_all(&path).unwrap();
            } else {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, "x").unwrap();
            }
        }
        // The JS tests pass Infinity; the fixture writes it as 99.
        let n = input["n"].as_u64().unwrap() as u32;
        let got = strip_dirs(dir.path(), n);
        let rel = got
            .strip_prefix(dir.path())
            .expect("stays inside the stage")
            .to_string_lossy()
            .replace('\\', "/");
        assert_eq!(
            rel,
            case["output"].as_str().unwrap(),
            "{REL}: {}",
            case["name"]
        );
        executed += 1;
    }
    assert_count(REL, &fixture, executed);
}

fn kind_name(kind: Option<InstallerKind>) -> Value {
    match kind {
        None => Value::Null,
        Some(k) => serde_json::to_value(k).unwrap(),
    }
}

/// `segments` are concatenated: `text` is latin-1, `hex` is bytes, `zero` is a run of NULs.
fn bytes_of(segments: &[Value]) -> Vec<u8> {
    let mut out = Vec::new();
    for s in segments {
        if let Some(t) = s.get("text") {
            out.extend(
                t.as_str()
                    .unwrap()
                    .chars()
                    .map(|c| u8::try_from(c as u32).unwrap()),
            );
        } else if let Some(h) = s.get("hex") {
            let h = h.as_str().unwrap();
            for i in (0..h.len()).step_by(2) {
                out.push(u8::from_str_radix(&h[i..i + 2], 16).unwrap());
            }
        } else if let Some(z) = s.get("zero") {
            out.resize(out.len() + z.as_u64().unwrap() as usize, 0);
        } else {
            panic!("unknown segment {s}");
        }
    }
    out
}

#[test]
fn detect_installer_kind_fixtures() {
    const REL: &str = "installer/detectInstallerKind.json";
    let fixture = load(REL);
    let (mut from_bytes, mut from_file) = (0, 0);
    let dir = tempfile::tempdir().unwrap();
    for (i, case) in cases(&fixture).iter().enumerate() {
        let input = &case["input"];
        let name = input["file"].as_str().unwrap();
        let bytes = bytes_of(input["segments"].as_array().unwrap());
        let missing = input
            .get("missing")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let label = case["name"].as_str().unwrap();

        // The bytes API. A file that does not exist reads as nothing.
        let got = sniff_installer_kind(name, if missing { &[] } else { &bytes });
        assert_eq!(kind_name(got), case["output"], "{REL}: {label} (bytes)");
        from_bytes += 1;

        // The streaming file API must agree on the same bytes written to a real file.
        let path = dir.path().join(format!("{i}-{name}"));
        if !missing {
            std::fs::write(&path, &bytes).unwrap();
        }
        let got = sniff_file(&path);
        assert_eq!(kind_name(got), case["output"], "{REL}: {label} (file)");
        from_file += 1;
    }
    assert_count(REL, &fixture, from_bytes);
    assert_count(REL, &fixture, from_file);
}

#[test]
fn a_marker_split_across_read_chunks_is_still_found() {
    // The file scan reads 1 MiB at a time; a marker straddling a boundary must not be missed,
    // and the Inno marker must still outrank a Nullsoft one found earlier in the file.
    let dir = tempfile::tempdir().unwrap();
    let chunk = 1 << 20;
    for split in 1..10 {
        let mut bytes = vec![b'.'; chunk - split];
        bytes.extend_from_slice(b"Inno Setup");
        bytes.resize(bytes.len() + 100, b'.');
        let path = dir.path().join("a.exe");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(
            sniff_file(&path),
            Some(InstallerKind::Inno),
            "split {split}"
        );
        assert_eq!(
            sniff_installer_kind("a.exe", &bytes),
            Some(InstallerKind::Inno)
        );
    }
    let mut bytes = b"Nullsoft ".to_vec();
    bytes.resize(chunk * 2, b'.');
    bytes.extend_from_slice(b"Inno Setup");
    let path = dir.path().join("b.exe");
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(sniff_file(&path), Some(InstallerKind::Inno));
    // And a nsis-only marker late in a big file is found, not lost to the carry-over.
    let mut bytes = vec![b'.'; chunk + 5];
    bytes.extend_from_slice(b"Nullsoft");
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(sniff_file(&path), Some(InstallerKind::Nsis));
}
