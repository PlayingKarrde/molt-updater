//! What the OS says is installed and running, and how names are matched against it.
//!
//! The records are produced by `molt-platform`'s pure parsers; the matching is pure and
//! lives here so `molt-catalog` and the engine share it. git-updater: `nameMatches`,
//! `tokenRuns`, `procMatches`, `installedVersion`, `installedFlavor` in `src/detect.js`.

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

/// git-updater's `norm`: lower-cased, one trailing `.exe`/`.app` removed.
fn lower_without_ext(s: &str) -> String {
    let lower = s.to_lowercase();
    match lower
        .strip_suffix(".exe")
        .or_else(|| lower.strip_suffix(".app"))
    {
        Some(stripped) => stripped.to_owned(),
        None => lower,
    }
}

/// git-updater's `norm`: [`lower_without_ext`] with everything but `[a-z0-9]` dropped.
fn norm(s: &str) -> String {
    lower_without_ext(s)
        .chars()
        .filter(|c| matches!(c, 'a'..='z' | '0'..='9'))
        .collect()
}

/// git-updater's `tokens`: lower-cased, a trailing `.exe`/`.app` removed, split on runs of
/// anything but `[a-z0-9]`.
fn tokens(s: &str) -> Vec<String> {
    lower_without_ext(s)
        .split(|c: char| !matches!(c, 'a'..='z' | '0'..='9'))
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Is `target` the join of some contiguous run of `tokens`?
fn has_run(tokens: &[String], target: &str) -> bool {
    (0..tokens.len()).any(|i| {
        let mut run = String::new();
        for t in &tokens[i..] {
            run.push_str(t);
            if run.len() > target.len() {
                return false;
            }
            if run == target {
                return true;
            }
        }
        false
    })
}

/// Every contiguous run of a name's tokens, joined: `obs-studio` → obs, obsstudio, studio.
///
/// A set in git-updater: no duplicates, in first-seen order.
pub fn token_runs(name: &str) -> Vec<String> {
    let t = tokens(name);
    let mut out: Vec<String> = Vec::new();
    for i in 0..t.len() {
        let mut run = String::new();
        for tok in &t[i..] {
            run.push_str(tok);
            if !out.contains(&run) {
                out.push(run.clone());
            }
        }
    }
    out
}

/// Do an inventory name and a needle (repo name or `detect`) refer to the same app?
/// Token-boundary matching; on Linux only the needle may be the shorter side.
///
/// The platform is always explicit: git-updater defaulted it to the host's (D8-F4).
pub fn name_matches(name: &str, needle: &str, os: Os) -> bool {
    let n = norm(name);
    let t = norm(needle);
    if n.len() < 2 || t.len() < 2 {
        return false;
    }
    if n == t {
        return true;
    }
    // Linux: the inventory name is the upstream's own identifier, so only the needle may be
    // the shorter side (D8-K5). Elsewhere the names are human-facing and either side may
    // carry the extra words, so a run in either direction counts.
    let needle_in_name = has_run(&tokens(name), &t);
    if os == Os::Linux {
        return needle_in_name;
    }
    needle_in_name || has_run(&tokens(needle), &n)
}

/// Process-name match: [`name_matches`] plus Linux's 15-character `comm` truncation.
pub fn proc_matches(proc_name: &str, needle: &str, os: Os) -> bool {
    if name_matches(proc_name, needle, os) {
        return true;
    }
    // Linux `comm` is cut at 15 characters mid-token; accept that prefix of the needle.
    let pn = norm(proc_name);
    pn.len() >= 15 && norm(needle).starts_with(&pn)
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

/// UTF-16 length, which is what JavaScript's `.length` (and so git-updater's sort
/// tie-breaks) counts.
fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Which file to launch for a portable app from its install manifest (git-updater
/// `pickLaunchFile`). `is_exec` answers "has the execute bit" on Unix; the caller stats.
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
    let base = |p: &str| p[p.rfind('/').map_or(0, |i| i + 1)..].to_owned();
    let depth = |p: &str| p.split('/').count();
    let simple_norm = |s: &str| -> String {
        s.to_lowercase()
            .chars()
            .filter(|c| matches!(c, 'a'..='z' | '0'..='9'))
            .collect()
    };
    let want = simple_norm(repo_name);
    // JS `named`: the first entry whose key contains, or is contained in, the repo name.
    // An empty key therefore matches any non-empty name (`want.includes('')`).
    let named = |arr: &[String], key: &dyn Fn(&str) -> String| -> Option<String> {
        arr.iter()
            .find(|p| {
                let n = simple_norm(&key(p));
                !want.is_empty() && (n == want || n.contains(&want) || want.contains(&n))
            })
            .cloned()
    };
    let by_depth_then_len = |a: &String, b: &String| {
        depth(a)
            .cmp(&depth(b))
            .then_with(|| js_len(a).cmp(&js_len(b)))
    };
    let strip_ci = |s: &str, ext: &str| -> String {
        if s.len() >= ext.len() && s.is_char_boundary(s.len() - ext.len()) {
            let (head, tail) = s.split_at(s.len() - ext.len());
            if tail.eq_ignore_ascii_case(ext) {
                return head.to_owned();
            }
        }
        s.to_owned()
    };
    let ends_ci = |s: &str, ext: &str| {
        s.len() >= ext.len()
            && s.is_char_boundary(s.len() - ext.len())
            && s[s.len() - ext.len()..].eq_ignore_ascii_case(ext)
    };

    match os {
        Os::Macos => {
            // A .app bundle is many manifest entries under Foo.app/...; the launch target is
            // the bundle directory itself: the shallowest `.app` prefix, name-matched if
            // possible.
            let mut apps: Vec<String> = Vec::new();
            for p in &list {
                if let Some(prefix) = app_prefix(p)
                    && !apps.contains(&prefix)
                {
                    apps.push(prefix);
                }
            }
            apps.sort_by(by_depth_then_len);
            if apps.is_empty() {
                return None;
            }
            named(&apps, &|p| strip_ci(&base(p), ".app")).or_else(|| apps.first().cloned())
        }
        Os::Windows => {
            // Drop the executables that ship alongside the app but are not it. If that
            // leaves nothing, fall back to the unfiltered set rather than refuse to launch.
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
            let is_noise = |p: &String| {
                let b = simple_norm(&strip_ci(&base(p), ".exe"));
                NOISE.iter().any(|n| b.contains(n))
            };
            let mut exes: Vec<&String> = list.iter().filter(|p| ends_ci(p, ".exe")).collect();
            let kept: Vec<&String> = exes.iter().copied().filter(|p| !is_noise(p)).collect();
            if !kept.is_empty() {
                exes = kept;
            }
            let score = |p: &String| -> f64 {
                let nb = simple_norm(&strip_ci(&base(p), ".exe"));
                // Prefer shallow, then shorter, as a stable tie-break.
                let mut s = -(depth(p) as f64) - js_len(p) as f64 / 1000.0;
                if !want.is_empty() && nb == want {
                    s += 100.0;
                } else if !want.is_empty() && (nb.contains(&want) || want.contains(&nb)) {
                    s += 50.0;
                }
                s
            };
            // First of the highest scores, which is what a stable sort by descending score
            // puts at the front.
            let mut best: Option<(&String, f64)> = None;
            for p in exes {
                let s = score(p);
                if best.is_none_or(|(_, bs)| s > bs) {
                    best = Some((p, s));
                }
            }
            best.map(|(p, _)| p.clone())
        }
        Os::Linux => {
            // An AppImage if present, else the top-level extension-less binary.
            let mut appimg: Vec<String> = list
                .iter()
                .filter(|p| ends_ci(p, ".appimage"))
                .cloned()
                .collect();
            appimg.sort_by(by_depth_then_len);
            if !appimg.is_empty() {
                return named(&appimg, &|p| base(p)).or_else(|| appimg.first().cloned());
            }
            // "No extension" is a weak signal: LICENSE, README and friends all pass it. The
            // execute bit is the real evidence, so use it when the caller can supply it, and
            // fall back to excluding the usual documents by name.
            let mut bins: Vec<String> = list
                .iter()
                .filter(|p| {
                    let b = base(p);
                    !has_short_extension(&b) && !is_doc_name(&b)
                })
                .cloned()
                .collect();
            if let Some(is_exec) = is_exec {
                let runnable: Vec<String> = bins.iter().filter(|p| is_exec(p)).cloned().collect();
                // Only narrow when the check actually found something: a manifest whose modes
                // were lost (a .zip carries none) would otherwise go from "wrong file" to
                // "no file".
                if !runnable.is_empty() {
                    bins = runnable;
                }
            }
            bins.sort_by(by_depth_then_len);
            if bins.is_empty() {
                return None;
            }
            named(&bins, &|p| base(p)).or_else(|| bins.first().cloned())
        }
    }
}

/// JS `/^(.*?\.app)(\/|$)/i`: the path up to and including the first `.app` that ends a
/// path component. `.` does not cross a line terminator.
fn app_prefix(p: &str) -> Option<String> {
    let is_lt = |c: char| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}');
    for (i, c) in p.char_indices() {
        if is_lt(c) {
            return None;
        }
        if c == '.' {
            let end = i + 4;
            if p.is_char_boundary(end)
                && p.len() >= end
                && p[i..end].eq_ignore_ascii_case(".app")
                && (p.len() == end || p[end..].starts_with('/'))
            {
                return Some(p[..end].to_owned());
            }
        }
    }
    None
}

/// JS `/\.[a-z0-9]{1,5}$/i` on a file name.
fn has_short_extension(base: &str) -> bool {
    match base.rfind('.') {
        Some(i) => {
            let ext = &base[i + 1..];
            (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric())
        }
        None => false,
    }
}

/// JS `DOCS`: files a tarball carries that are never the program.
fn is_doc_name(base: &str) -> bool {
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
    let lower = base.to_ascii_lowercase();
    DOCS.contains(&lower.as_str())
}
