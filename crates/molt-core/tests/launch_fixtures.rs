//! WP-S1: `fixtures/launch/pickLaunchFile.json`, recorded from git-updater's
//! `core.pickLaunchFile`. The Rust function lives in `molt_core::inventory` (ARCHITECTURE.md
//! places it there). Every case runs on the platform recorded in its input; nothing reads
//! the host.

use std::path::PathBuf;

use molt_core::host::Os;
use molt_core::inventory::pick_launch_file;
use serde_json::Value;

fn load(path: &str) -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(path);
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixture file")).expect("json")
}

/// JS `String(x)` for the junk the fixtures put in a manifest: `null` becomes `"null"`
/// and a number its decimal text, which is what git-updater then searches.
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Number(n) => n.to_string(),
        other => panic!("unexpected manifest entry {other}"),
    }
}

#[test]
fn pick_launch_file_fixtures() {
    let index = load("index.json");
    let indexed = index["fixtures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "launch/pickLaunchFile.json")
        .expect("in index")["cases"]
        .as_u64()
        .unwrap() as usize;
    let cases = load("launch/pickLaunchFile.json")["cases"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(cases.len(), indexed);
    assert_eq!(cases.len(), 91);

    let (mut some, mut none, mut with_exec) = (0, 0, 0);
    for c in &cases {
        let name = c["name"].as_str().unwrap();
        let input = &c["input"];
        let files: Vec<String> = input["files"]
            .as_array()
            .map(|a| a.iter().map(js_string).collect())
            .unwrap_or_default(); // a null manifest
        let os: Os = serde_json::from_value(input["platform"].clone()).expect("platform");
        let repo = input["repoName"].as_str().unwrap();
        let exec_files: Option<Vec<&str>> = input.get("execFiles").map(|e| {
            e.as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap())
                .collect()
        });
        with_exec += usize::from(exec_files.is_some());
        let pred = |p: &str| exec_files.as_ref().is_some_and(|e| e.contains(&p));
        let got = match &exec_files {
            Some(_) => pick_launch_file(&files, repo, os, Some(&pred)),
            None => pick_launch_file(&files, repo, os, None),
        };
        let want = c["output"].as_str().map(str::to_owned);
        assert_eq!(got, want, "{name}");
        if want.is_some() {
            some += 1;
        } else {
            none += 1;
        }
    }
    // The fixture is not vacuous: both outcomes occur, as do the exec-bit cases.
    assert_eq!((some, none), (38, 53));
    assert!(with_exec >= 3, "{with_exec}");
}

#[test]
fn os_aliases_cover_the_fixture_spellings() {
    for (s, os) in [
        ("win32", Os::Windows),
        ("darwin", Os::Macos),
        ("linux", Os::Linux),
    ] {
        let parsed: Os = serde_json::from_value(Value::from(s)).unwrap();
        assert_eq!(parsed, os);
    }
}

fn pick(files: &[&str], repo: &str, os: Os) -> Option<String> {
    let files: Vec<String> = files.iter().map(|s| (*s).to_owned()).collect();
    pick_launch_file(&files, repo, os, None)
}

#[test]
fn pick_launch_file_edges_beyond_the_fixture() {
    // Windows scoring: the name outranks depth; then shallow; then short; then first listed.
    assert_eq!(
        pick(&["a/b/obs.exe", "tool.exe"], "obs", Os::Windows).as_deref(),
        Some("a/b/obs.exe")
    );
    assert_eq!(
        pick(&["x/aa.exe", "y/bb.exe"], "zzz", Os::Windows).as_deref(),
        Some("x/aa.exe")
    );
    // Name matching is symmetric containment, and an empty stem matches everything.
    assert_eq!(
        pick(&["deep/dir/zz.exe", ".exe"], "anything", Os::Windows).as_deref(),
        Some(".exe")
    );
    // Linux: the empty-name rule never name-matches; the shallowest binary wins.
    assert_eq!(
        pick(&["a/bin", "tool"], "", Os::Linux).as_deref(),
        Some("tool")
    );
    // macOS: only the bundle directory is returned, and `.app` matches in any case.
    assert_eq!(
        pick(&["Foo.APP/Contents/x"], "x", Os::Macos).as_deref(),
        Some("Foo.APP")
    );
    // Noise (uninstallers, helpers) is dropped even when it is the shallowest candidate.
    assert_eq!(
        pick(&["unins000.exe", "deep/app.exe"], "zzz", Os::Windows).as_deref(),
        Some("deep/app.exe")
    );
    // An exact name beats a partial one however deep it is (bonus 100 vs 50) ...
    assert_eq!(
        pick(
            &["a/b/c/d/e/f/g/obs.exe", "obs-studio-x.exe", "tool.exe"],
            "obs",
            Os::Windows
        )
        .as_deref(),
        Some("a/b/c/d/e/f/g/obs.exe")
    );
    // ... a partial match beats a much shallower non-match (bonus 50) ...
    assert_eq!(
        pick(
            &["a/b/c/d/e/f/g/h/i/j/k/zzobsyy.exe", "t.exe"],
            "obs",
            Os::Windows
        )
        .as_deref(),
        Some("a/b/c/d/e/f/g/h/i/j/k/zzobsyy.exe")
    );
    // ... and an exact stem outranks a shallower noise-free partial match.
    assert_eq!(
        pick(
            &["deep/dir/obs-helper.exe", "x/y/z/obs.exe"],
            "obs",
            Os::Windows
        )
        .as_deref(),
        Some("x/y/z/obs.exe")
    );
    // Ties keep the earlier entry.
    assert_eq!(
        pick(&["x/a.exe", "x/b.exe", "x/c.exe"], "zz", Os::Windows).as_deref(),
        Some("x/a.exe")
    );
    assert_eq!(
        pick(&["Z/Foo.app/x", "A/Bar.app/y"], "bar", Os::Macos).as_deref(),
        Some("A/Bar.app")
    );
    assert_eq!(
        pick(&["a/Foo.app/x", "Bar.app/y", "bar.app"], "foo", Os::Macos).as_deref(),
        Some("a/Foo.app")
    );
    // An empty manifest, or nothing launchable, is None on every platform.
    for os in [Os::Windows, Os::Macos, Os::Linux] {
        assert_eq!(pick(&[], "x", os), None);
        assert_eq!(pick(&["", ""], "x", os), None);
    }
}

/// R1 gate: behaviour the 91 fixture cases do not pin, each checked against git-updater's
/// `pickLaunchFile` at the pinned commit.
#[test]
fn pick_launch_file_terms_the_fixture_does_not_reach() {
    // Windows: with no name match, depth outranks length (`-depth - length / 1000`).
    // git-updater: "dddddddddd.exe".
    assert_eq!(
        pick(&["a/b/c.exe", "dddddddddd.exe"], "zzz", Os::Windows).as_deref(),
        Some("dddddddddd.exe")
    );
    // macOS: bundles sort by depth first, length second. git-updater: "LongBundleName.app".
    assert_eq!(
        pick(&["a/b/X.app/c", "LongBundleName.app/x"], "zzz", Os::Macos).as_deref(),
        Some("LongBundleName.app")
    );
    // Linux: every document name is excluded, matched case-insensitively. git-updater
    // skips a top-level `Dockerfile` for the deeper binary.
    for doc in [
        "LICENSE",
        "licence",
        "README",
        "changelog",
        "CHANGES",
        "authors",
        "COPYING",
        "notice",
        "install",
        "NEWS",
        "todo",
        "VERSION",
        "manifest",
        "Makefile",
        "Dockerfile",
    ] {
        assert_eq!(
            pick(&[doc, "x/tool"], "zzz", Os::Linux).as_deref(),
            Some("x/tool"),
            "{doc}"
        );
    }
}
