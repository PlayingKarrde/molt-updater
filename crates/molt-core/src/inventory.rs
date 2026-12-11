//! What the OS says is installed and running, and how names are matched against it.
//!
//! The records are produced by `molt-platform`'s pure parsers; the matching is pure and
//! lives here so `molt-catalog` and the engine share it. git-updater: `nameMatches`,
//! `tokenRuns`, `procMatches`, `installedVersion`, `installedFlavor` in `src/detect.js`.
//! Bodies land in WP-S4.

// Signatures are the O1 contract; bodies are `todo!()` until their work package lands.
// Remove this allow with the last `todo!()` in this module.
#![allow(unused_variables)]

use serde::{Deserialize, Serialize};

use crate::host::{Flavor, Os};

/// One installed app from the inventory (uninstall registry, `.app` bundles, dpkg/rpm/
/// flatpak/snap). Records without a name and version are dropped by the parsers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InventoryRecord {
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flavor: Option<Flavor>,
    /// A launchable program (Windows DisplayIcon exe, macOS `.app`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Install directory (Windows InstallLocation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessRecord {
    pub name: String,
    pub pid: u32,
}

/// Where to launch an installed app from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchTarget {
    pub path: Option<String>,
    pub location: Option<String>,
}

/// Every contiguous run of a name's tokens, joined: `obs-studio` → obs, obsstudio, studio.
pub fn token_runs(name: &str) -> Vec<String> {
    todo!("WP-S4: port detect.tokenRuns")
}

/// Do an inventory name and a needle (repo name or `detect`) refer to the same app?
/// Token-boundary matching; on Linux only the needle may be the shorter side.
pub fn name_matches(name: &str, needle: &str, os: Os) -> bool {
    todo!("WP-S4: port detect.nameMatches")
}

/// Process-name match: [`name_matches`] plus Linux's 15-character `comm` truncation.
pub fn proc_matches(proc_name: &str, needle: &str, os: Os) -> bool {
    todo!("WP-S4: port detect.procMatches")
}

/// The matching records for a needle.
pub fn matching<'a>(
    records: &'a [InventoryRecord],
    needle: &str,
    os: Os,
) -> Vec<&'a InventoryRecord> {
    records
        .iter()
        .filter(|r| name_matches(&r.name, needle, os))
        .collect()
}

/// The highest-versioned match: its version is "Current", its flavour drives installer
/// asset choice (git-updater `installedVersion` / `installedFlavor`).
pub fn best_match<'a>(
    records: &'a [InventoryRecord],
    needle: &str,
    os: Os,
) -> Option<&'a InventoryRecord> {
    matching(records, needle, os)
        .into_iter()
        .max_by(|a, b| crate::version::cmp_version(&a.version, &b.version))
}

/// Which file to launch for a portable app from its install manifest (git-updater
/// `pickLaunchFile`). `is_exec` answers "has the execute bit" on Unix; the caller stats.
///
/// `files` are manifest-relative paths with either separator; empty entries are ignored.
/// `repo_name` biases the choice toward the app's own binary. The result is a manifest
/// path, or the `.app` directory on macOS; `None` when nothing launchable is present.
pub fn pick_launch_file(
    files: &[String],
    repo_name: &str,
    os: Os,
    is_exec: Option<&dyn Fn(&str) -> bool>,
) -> Option<String> {
    let list: Vec<String> = files
        .iter()
        .map(|f| f.replace('\\', "/"))
        .filter(|f| !f.is_empty())
        .collect();
    if list.is_empty() {
        return None;
    }
    let want = launch_norm(repo_name);
    // Is `key` the repo's name, or does one contain the other?
    let name_hit = |key: &str| {
        let n = launch_norm(key);
        !want.is_empty() && (n == want || n.contains(&want) || want.contains(&n))
    };
    let named = |paths: &[&str], key: fn(&str) -> &str| -> Option<String> {
        paths
            .iter()
            .find(|p| name_hit(key(p)))
            .map(|p| (*p).to_owned())
    };

    match os {
        Os::Macos => {
            // A `.app` bundle is many manifest entries under `Foo.app/`; the launch target
            // is the bundle directory: the shallowest one, name-matched if possible.
            let mut apps: Vec<&str> = Vec::new();
            for p in &list {
                match app_bundle_prefix(p) {
                    Some(app) if !apps.contains(&app) => apps.push(app),
                    _ => {}
                }
            }
            apps.sort_by_key(|p| (launch_depth(p), js_len(p)));
            let first = (*apps.first()?).to_owned();
            Some(named(&apps, |p| strip_suffix_ci(launch_base(p), ".app")).unwrap_or(first))
        }
        Os::Windows => {
            // Drop uninstallers, redistributables and crash/updater helpers; if that leaves
            // nothing, fall back to the unfiltered set rather than refuse to launch.
            const NOISE: [&str; 13] = [
                "unins",
                "setup",
                "install",
                "update",
                "vcredist",
                "dxsetup",
                "dotnet",
                "crashpad",
                "crashhandler",
                "crashreporter",
                "reporter",
                "helper",
                "updater",
            ];
            let stem = |p: &str| launch_norm(strip_suffix_ci(launch_base(p), ".exe"));
            let all: Vec<&str> = list
                .iter()
                .map(String::as_str)
                .filter(|p| ends_with_ci(p, ".exe"))
                .collect();
            let kept: Vec<&str> = all
                .iter()
                .copied()
                .filter(|p| {
                    let b = stem(p);
                    !NOISE.iter().any(|n| b.contains(n))
                })
                .collect();
            let exes = if kept.is_empty() { all } else { kept };
            // Shallow first, then short, as a stable tie-break; a name match outranks both.
            let score = |p: &str| {
                let nb = stem(p);
                let mut s = -(launch_depth(p) as f64) - js_len(p) as f64 / 1000.0;
                if !want.is_empty() && nb == want {
                    s += 100.0;
                } else if !want.is_empty() && (nb.contains(&want) || want.contains(&nb)) {
                    s += 50.0;
                }
                s
            };
            let mut best: Option<(&str, f64)> = None;
            for p in exes {
                let sc = score(p);
                // Strictly greater: the earliest of equal scores wins, like a stable sort.
                if best.is_none_or(|(_, b)| sc > b) {
                    best = Some((p, sc));
                }
            }
            best.map(|(p, _)| p.to_owned())
        }
        Os::Linux => {
            let by_depth =
                |paths: &mut Vec<&str>| paths.sort_by_key(|p| (launch_depth(p), js_len(p)));
            // An AppImage if present, else the top-level extension-less binary.
            let mut appimages: Vec<&str> = list
                .iter()
                .map(String::as_str)
                .filter(|p| ends_with_ci(p, ".appimage"))
                .collect();
            if !appimages.is_empty() {
                by_depth(&mut appimages);
                return named(&appimages, launch_base)
                    .or_else(|| appimages.first().map(|p| (*p).to_owned()));
            }
            // No extension is a weak signal (LICENSE, README, ...), so exclude the usual
            // documents by name, and narrow to the execute bit when the caller can say.
            const DOCS: [&str; 15] = [
                "license",
                "licence",
                "readme",
                "changelog",
                "changes",
                "authors",
                "copying",
                "notice",
                "install",
                "news",
                "todo",
                "version",
                "manifest",
                "makefile",
                "dockerfile",
            ];
            let mut bins: Vec<&str> = list
                .iter()
                .map(String::as_str)
                .filter(|p| {
                    let b = launch_base(p);
                    !has_short_extension(b) && !DOCS.iter().any(|d| b.eq_ignore_ascii_case(d))
                })
                .collect();
            if let Some(is_exec) = is_exec {
                let runnable: Vec<&str> = bins.iter().copied().filter(|p| is_exec(p)).collect();
                // Only narrow when the check found something: a manifest whose modes were
                // lost (a .zip carries none) would otherwise go from "wrong file" to "no file".
                if !runnable.is_empty() {
                    bins = runnable;
                }
            }
            by_depth(&mut bins);
            let first = (*bins.first()?).to_owned();
            Some(named(&bins, launch_base).unwrap_or(first))
        }
    }
}

/// `norm` in `pickLaunchFile`: lower-case, then keep only `[a-z0-9]`.
fn launch_norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

fn launch_base(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

fn launch_depth(p: &str) -> usize {
    p.split('/').count()
}

/// JS `String.length` (UTF-16 code units).
fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn ends_with_ci(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len()
        && s.as_bytes()[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

fn strip_suffix_ci<'a>(s: &'a str, suffix: &str) -> &'a str {
    if ends_with_ci(s, suffix) {
        &s[..s.len() - suffix.len()]
    } else {
        s
    }
}

/// `/\.[a-z0-9]{1,5}$/i`: a dot followed by one to five alphanumerics at the end.
fn has_short_extension(base: &str) -> bool {
    base.rsplit_once('.').is_some_and(|(_, ext)| {
        (1..=5).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// `/^(.*?\.app)(\/|$)/i`: the shortest prefix ending in `.app` that is followed by a `/`
/// or the end of the path. `.` does not match a line terminator.
fn app_bundle_prefix(p: &str) -> Option<&str> {
    let b = p.as_bytes();
    for i in 0..b.len().saturating_sub(3) {
        let end = i + 4;
        if b[i..end].eq_ignore_ascii_case(b".app") && (end == b.len() || b[end] == b'/') {
            let prefix = &p[..end];
            // A line terminator before this point means `.*?` cannot reach it, nor any later one.
            return (!prefix.contains(['\n', '\r', '\u{2028}', '\u{2029}'])).then_some(prefix);
        }
    }
    None
}
