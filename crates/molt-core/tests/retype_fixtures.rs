//! Golden-fixture tests for `molt_core::outcome::retype_decision` (WP-S2):
//! `fixtures/runner/retypeIfUnavailable*.json`.
//!
//! git-updater mutates the repo entry and returns `{ from, to, dir, note }`; Molt returns
//! the decision (`RetypeNotice`) and the engine applies it. The fixture's `repoAfter` is
//! therefore checked as "what applying the notice does to the entry". Platform and arch are
//! the case's own; nothing is read from the host.

mod common;

use common::*;
use molt_core::config::{AppDef, AssetPattern, resolve_portable_dir};
use molt_core::host::HostInfo;
use molt_core::outcome::{RetypeNotice, retype_decision};
use molt_core::release::Release;
use molt_core::{AppType, RepoRef};
use serde_json::{Value, json};

const NOTE_TO_PORTABLE: &str = "switched to Portable \u{2014} this app publishes no installer, so the portable copy installs alongside any existing one";
const NOTE_TO_INSTALLER: &str = "switched to Installer \u{2014} this app publishes no portable build for this platform, so updates install system-wide and will ask for authorization";

fn release(names: &[&str]) -> Release {
    Release {
        tag: "v1.0.0".to_owned(),
        name: None,
        prerelease: false,
        draft: false,
        published_at: None,
        notes: None,
        html_url: None,
        assets: names.iter().map(|n| asset(n, 0)).collect(),
    }
}

/// Builds the entry from the fixture's `repo` (`install.dir` is Molt's `dir`).
fn app_from(repo: &Value) -> Option<AppDef> {
    // A missing or unknown `type` is not representable: Molt's `AppType` is closed.
    let t = match repo["type"].as_str() {
        Some("installer") => AppType::Installer,
        Some("portable") => AppType::Portable,
        _ => return None,
    };
    let mut a = AppDef::new(
        RepoRef::new(
            repo["owner"].as_str().unwrap(),
            repo["repo"].as_str().unwrap(),
        ),
        t,
    );
    a.asset = repo["asset"].as_str().map(|s| AssetPattern(s.to_owned()));
    a.dir = repo["install"]["dir"].as_str().map(str::to_owned);
    Some(a)
}

/// The folder the app would use as portable: `portableRoot/<repo>` when a root is set (the
/// fixture's `portableRoot` is a string, possibly empty, or null).
fn portable_dir(root: &Value, repo: &str) -> Option<String> {
    root.as_str()
        .filter(|r| !r.is_empty())
        .map(|r| resolve_portable_dir(r, repo))
}

/// Checks the decision against the fixture's `{ result, repoAfter }`, and that applying it
/// to the entry gives `repoAfter`.
fn check(
    app: &AppDef,
    notice: Option<RetypeNotice>,
    repo_before: &Value,
    expected: &Value,
    id: &str,
) {
    let result = &expected["result"];
    let after = &expected["repoAfter"];
    match notice {
        None => {
            assert!(
                result.is_null(),
                "{id}: Molt keeps the entry, fixture retypes: {result}"
            );
            assert_eq!(
                after, repo_before,
                "{id}: nothing is mutated when there is no switch"
            );
        }
        Some(n) => {
            assert!(
                !result.is_null(),
                "{id}: Molt retypes, fixture does not: {n:?}"
            );
            assert_eq!(n.from, app.app_type, "{id}");
            assert_eq!(n.from.as_str(), result["from"], "{id}: from");
            assert_eq!(n.to.as_str(), result["to"], "{id}: to");
            assert_eq!(n.dir.as_deref(), result["dir"].as_str(), "{id}: dir");
            // The consumer words the note from the direction.
            let note = if n.to == AppType::Portable {
                NOTE_TO_PORTABLE
            } else {
                NOTE_TO_INSTALLER
            };
            assert_eq!(result["note"], note, "{id}: note");
            // What applying it does to the entry.
            assert_eq!(after["type"], n.to.as_str(), "{id}: repoAfter.type");
            if n.to == AppType::Portable {
                assert_eq!(
                    after["install"]["dir"],
                    json!(n.dir),
                    "{id}: repoAfter.install.dir"
                );
            } else {
                // `install.dir` is kept while an installer.
                assert_eq!(
                    after["install"], repo_before["install"],
                    "{id}: install kept"
                );
            }
        }
    }
}

fn host_of(platform: &str, arch: &str) -> HostInfo {
    host(platform, arch, &Value::Null)
}

#[test]
fn retype_flat() {
    let rel = "runner/retypeIfUnavailable.json";
    let f = load(rel);
    let (mut n, mut switched, mut unrepresentable) = (0, 0, 0);
    for c in cases(&f) {
        let i = &c["input"];
        let id = c["name"].as_str().unwrap();
        let repo = &i["repo"];
        match app_from(repo) {
            Some(a) => {
                let names: Vec<&str> = i["release"]["assets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x["name"].as_str().unwrap())
                    .collect();
                let h = host_of(i["platform"].as_str().unwrap(), i["arch"].as_str().unwrap());
                let pd = portable_dir(&i["portableRoot"], repo["repo"].as_str().unwrap());
                let notice = retype_decision(&a, &release(&names), &h, pd.as_deref());
                switched += usize::from(notice.is_some());
                check(&a, notice, repo, &c["output"], id);
            }
            None => {
                // An entry with no (or an unknown) type: JS returns null and leaves it alone.
                // Molt's `AppType` cannot express it; the importer rejects such entries.
                assert!(c["output"]["result"].is_null(), "{id}");
                assert_eq!(c["output"]["repoAfter"], *repo, "{id}");
                unrepresentable += 1;
            }
        }
        n += 1;
    }
    assert_count(rel, &f, n);
    assert_eq!(unrepresentable, 16);
    assert!(switched >= 30, "{switched}");
}

#[test]
fn retype_matrix() {
    let rel = "runner/retypeIfUnavailable.matrix.json";
    let f = load(rel);
    let (mut n, mut rows, mut to_portable, mut to_installer, mut kept) = (0, 0, 0, 0, 0);
    for c in cases(&f) {
        let i = &c["input"];
        let names: Vec<&str> = i["assets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap())
            .collect();
        let rel_ = release(&names);
        let typ = i["type"].as_str().unwrap();
        for row in c["output"].as_array().unwrap() {
            let platform = row["platform"].as_str().unwrap();
            let h = host_of(platform, row["arch"].as_str().unwrap());
            let repo = json!({ "owner": "o", "repo": "tool", "type": typ });
            let a = app_from(&repo).unwrap();
            let pd = portable_dir(&i["portableRoot"][platform], "tool");
            let notice = retype_decision(&a, &rel_, &h, pd.as_deref());
            match notice.as_ref().map(|n| n.to) {
                Some(AppType::Portable) => to_portable += 1,
                Some(AppType::Installer) => to_installer += 1,
                None => kept += 1,
            }
            let id = format!("{} [{platform}/{}]", c["name"], row["arch"]);
            check(&a, notice, &repo, row, &id);
            rows += 1;
        }
        n += 1;
    }
    assert_count(rel, &f, n);
    assert!(
        rows > 1500 && to_portable > 20 && to_installer > 20 && kept > 1000,
        "{rows} {to_portable} {to_installer} {kept}"
    );
}

/// R1 gate: an empty `dir` is no pin, so a switch to portable uses the portable root.
/// git-updater: `(repo.install && repo.install.dir) || resolvePortableDir(root, repo)`, and
/// `""` is falsy. No fixture case has an empty `install.dir` on an installer entry.
#[test]
fn an_empty_dir_is_not_a_pin_when_switching_to_portable() {
    let mut a = AppDef::new(RepoRef::new("o", "tool"), AppType::Installer);
    a.dir = Some(String::new());
    let h = host_of("win32", "x64");
    let notice = retype_decision(
        &a,
        &release(&["tool-1.0.0-win-x64.zip"]),
        &h,
        Some("C:/Apps/tool"),
    );
    assert_eq!(
        notice,
        Some(RetypeNotice {
            from: AppType::Installer,
            to: AppType::Portable,
            dir: Some("C:/Apps/tool".to_owned()),
        })
    );
    // And to installer, an empty `dir` is not carried over as a kept folder.
    let mut p = AppDef::new(RepoRef::new("o", "tool"), AppType::Portable);
    p.dir = Some(String::new());
    let notice = retype_decision(&p, &release(&["tool-1.0.0-x64.msi"]), &h, None);
    assert_eq!(notice.and_then(|n| n.dir), None);
}
