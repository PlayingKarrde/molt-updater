//! The Rust counterpart of git-updater's `test/hostindependence.test.js` (R1 gate).
//!
//! git-updater's check is about tests: platform-sensitive functions must be given their
//! platform explicitly. In Molt the types already force that (`Os`, `Arch` and `HostInfo`
//! are parameters with no default), so the remaining risk is in the code itself: a pure
//! module that quietly reads the machine it runs on. This reads the source of the pure
//! crates and modules and refuses anything that looks at the host: the target OS, the
//! environment, the working directory, the clock, the locale, or the host path separator.
//!
//! Scope: all of `molt-core` and `molt-catalog`, and `molt-platform`'s `parse` and `detect`
//! modules (the rest of `molt-platform` is the IO layer, which is host-specific by design).
//! Comment lines and the `#[cfg(test)]` module at the end of a file are not checked.

use std::path::{Path, PathBuf};

/// Things a pure module must never touch. Each is a plain substring.
const FORBIDDEN: [&str; 20] = [
    "std::env",
    "env::consts",
    "env::var",
    "env::current_dir",
    "current_dir(",
    "cfg!(target",
    "cfg(target",
    "cfg!(windows",
    "cfg(windows",
    "cfg!(unix",
    "cfg(unix",
    "SystemTime",
    "Instant::now",
    "chrono::",
    "MAIN_SEPARATOR",
    "Path::new",
    "PathBuf",
    "canonicalize(",
    "home_dir",
    "locale",
];

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The lines of `text` that are code outside the trailing test module. Only a
/// `#[cfg(test)]` that opens a `mod` ends the code: a `#[cfg(test)]` on a single item in
/// the middle of a file must not hide the rest of the file from the scan.
fn code_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let lines: Vec<&str> = text.lines().collect();
    let end = (0..lines.len())
        .find(|&i| {
            lines[i].trim() == "#[cfg(test)]"
                && lines
                    .get(i + 1)
                    .is_some_and(|l| l.trim_start().starts_with("mod "))
        })
        .unwrap_or(lines.len());
    lines
        .into_iter()
        .enumerate()
        .take(end)
        .filter(|(_, l)| !l.trim_start().starts_with("//"))
        .map(|(i, l)| (i + 1, l))
}

fn violations(files: &[PathBuf]) -> Vec<String> {
    let mut found = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(f).unwrap();
        for (n, line) in code_lines(&text) {
            // Text after `//` on a code line is a comment too.
            let code = line.split("//").next().unwrap_or("");
            for bad in FORBIDDEN {
                if code.contains(bad) {
                    found.push(format!("{}:{n}: {bad}", f.display()));
                }
            }
        }
    }
    found
}

fn pure_sources() -> Vec<PathBuf> {
    let root = workspace();
    let mut files = Vec::new();
    rust_files(&root.join("crates/molt-core/src"), &mut files);
    rust_files(&root.join("crates/molt-catalog/src"), &mut files);
    rust_files(&root.join("crates/molt-platform/src/parse"), &mut files);
    files.push(root.join("crates/molt-platform/src/parse.rs"));
    files.push(root.join("crates/molt-platform/src/detect.rs"));
    files
}

#[test]
fn pure_modules_never_read_the_host() {
    let files = pure_sources();
    // Not vacuous: every module of the pure layer is read.
    assert!(files.len() >= 20, "only {} files scanned", files.len());
    for must in [
        "version.rs",
        "inventory.rs",
        "assets.rs",
        "config.rs",
        "outcome.rs",
        "detect.rs",
        "linux.rs",
        "mac.rs",
        "win.rs",
    ] {
        assert!(
            files.iter().any(|f| f.ends_with(must)),
            "{must} is not scanned"
        );
    }
    let found = violations(&files);
    assert!(
        found.is_empty(),
        "host-dependent code:\n{}",
        found.join("\n")
    );
}

#[test]
fn the_scan_catches_what_it_looks_for() {
    // The scanner itself must not be vacuous: a host read on a code line is reported, the
    // same text in a comment or after the test module is not.
    let dir = std::env::temp_dir().join(format!("molt-hostscan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("probe.rs");
    std::fs::write(
        &f,
        "// std::env::consts::OS in a comment\n\
         fn os() -> &'static str { std::env::consts::OS }\n\
         #[cfg(test)]\n\
         fn only_in_tests() {}\n\
         fn cwd() { let _ = std::env::current_dir(); }\n\
         #[cfg(test)]\n\
         mod tests { fn t() { let _ = std::env::var(\"X\"); } }\n",
    )
    .unwrap();
    let found = violations(std::slice::from_ref(&f));
    std::fs::remove_dir_all(&dir).unwrap();
    // Line 2: `std::env` and `env::consts`. Line 5, after a lone `#[cfg(test)]` item and
    // before the test module: `std::env`, `env::current_dir` and `current_dir(`.
    assert_eq!(found.len(), 5, "{found:?}");
    assert_eq!(
        found.iter().filter(|v| v.contains(":2: ")).count(),
        2,
        "{found:?}"
    );
    assert_eq!(
        found.iter().filter(|v| v.contains(":5: ")).count(),
        3,
        "{found:?}"
    );
}
