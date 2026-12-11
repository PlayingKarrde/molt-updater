//! Known-apps catalog for Scan this PC and Browse all.
//!
//! The entries live in an embedded data file (WP-S5 converts `catalog.js`), so adding an
//! app is data-only. Matching is pure: the inventory comes in as records, the OS as a
//! parameter.
//!
//! Reference: git-updater `src/catalog.js` at `e91c02d`. See `docs/PLAN.md` WP-S5.
#![forbid(unsafe_code)]
use std::collections::BTreeSet;
use std::sync::OnceLock;

use molt_core::host::{Flavor, Os};
use molt_core::inventory::InventoryRecord;
use molt_core::{AppType, RepoRef};
use regex::Regex;
use serde::{Deserialize, Serialize};

/// The embedded data file. Adding an app is a data-only change to this file.
const CATALOG_JSON: &str = include_str!("../data/catalog.json");

/// One known app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    pub name: String,
    pub repo: RepoRef,
    /// Regex over the human-facing installed name (Windows, macOS). The source is
    /// JavaScript regex syntax and always matches case-insensitively, as in git-updater;
    /// see [`find_installed`] for how it is compiled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#match: Option<String>,
    /// Exact Linux package identifiers; an entry without any is not offered on Linux.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linux: Vec<String>,
    /// OSes the upstream ships for. `None` (absent) means all of them; `Some([])` means
    /// none (D8-K4: offered nowhere, matching git-updater's `onPlatform`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platforms: Option<Vec<Os>>,
}

/// One row of `data/catalog.json`. `repo` is the `owner/repo` string git-updater uses;
/// `note` is free text for maintainers and is not carried into [`CatalogEntry`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    name: String,
    repo: String,
    #[serde(rename = "match")]
    match_source: Option<String>,
    #[serde(default)]
    linux: Vec<String>,
    #[serde(default)]
    platforms: Option<Vec<Os>>,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

struct Catalog {
    entries: Vec<CatalogEntry>,
    /// Compiled `match`, parallel to `entries`.
    regexes: Vec<Option<Regex>>,
}

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let raw: Vec<RawEntry> =
            serde_json::from_str(CATALOG_JSON).expect("data/catalog.json is not valid");
        let mut entries = Vec::with_capacity(raw.len());
        let mut regexes = Vec::with_capacity(raw.len());
        for r in raw {
            let repo = r
                .repo
                .parse::<RepoRef>()
                .unwrap_or_else(|e| panic!("catalog entry {:?}: {e}", r.name));
            let re = r.match_source.as_deref().map(|src| {
                compile_match(src)
                    .unwrap_or_else(|e| panic!("catalog entry {:?}: bad match: {e}", r.name))
            });
            regexes.push(re);
            entries.push(CatalogEntry {
                name: r.name,
                repo,
                r#match: r.match_source,
                linux: r.linux,
                platforms: r.platforms,
            });
        }
        Catalog { entries, regexes }
    })
}

/// Every entry, parsed once from the embedded data file, in source order.
pub fn entries() -> &'static [CatalogEntry] {
    &catalog().entries
}

/// Whether an entry applies to `os` (git-updater `onPlatform`). No `platforms` means all
/// OSes; an empty list means none (D8-K4).
pub fn on_platform(entry: &CatalogEntry, os: Os) -> bool {
    match &entry.platforms {
        None => true,
        Some(list) => list.contains(&os),
    }
}

/// Compile a catalog `match` (a JavaScript regex source, flags `i`) with the `regex`
/// crate, keeping JavaScript meaning where the two engines differ:
///
/// - case folding is ASCII-only (`(?i-u)`). JavaScript's `/i` without the `u` flag never
///   maps a non-ASCII letter to an ASCII one, so `^Syncthing\b` must not match "ſyncthing"
///   (U+017F) and `k` must not match the Kelvin sign (U+212A), which Unicode `(?i)` would
///   allow (D8-K3);
/// - `\b`, `\d`, `\D`, `\w`, `\W` are ASCII-only, as in JS without the `u` flag;
/// - `.` excludes all four JS line terminators;
/// - a trailing `(?!\d)` (the only lookaround in the catalog: the Temurin entries) becomes
///   `(?:[^0-9]|$)`. This is equivalent for a yes/no test, which is all that is needed.
///
/// Any other lookaround is rejected by `regex` with a clear error.
///
/// With Unicode off, a negated class would also match stray bytes of a multi-byte
/// character, which `Regex` refuses to compile. Every construct that is negated, or that
/// names non-ASCII text, is therefore wrapped in its own `(?u:...)` group. Case folding
/// inside such a group is still Unicode folding; no catalog entry has one.
fn compile_match(source: &str) -> Result<Regex, regex::Error> {
    #[cfg(test)]
    COMPILES.with(|c| c.set(c.get() + 1));
    let source = source.strip_suffix("(?!\\d)").map_or_else(
        || translate_js(source),
        |head| format!("{}(?:{NOT_DIGIT}|$)", translate_js(head)),
    );
    Regex::new(&format!("(?i-u){source}"))
}

#[cfg(test)]
thread_local! {
    /// How many times this thread has compiled a catalog regex (to prove the cache).
    static COMPILES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

const NOT_DIGIT: &str = "(?u:[^0-9])";
const NOT_WORD: &str = "(?u:[^0-9A-Za-z_])";
const NOT_LINE_TERMINATOR: &str = "(?u:[^\\n\\r\\u{2028}\\u{2029}])";

fn translate_js(source: &str) -> String {
    let mut out = String::with_capacity(source.len() + 8);
    let mut chars = source.chars().peekable();
    // Where the open class starts in `out`, and whether it needs Unicode mode.
    let mut class: Option<(usize, bool)> = None;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let next = chars.next();
                let in_class = class.is_some();
                match (next, in_class) {
                    (Some('b'), false) => out.push_str("(?-u:\\b)"),
                    (Some('d'), false) => out.push_str("[0-9]"),
                    (Some('D'), false) => out.push_str(NOT_DIGIT),
                    (Some('w'), false) => out.push_str("[0-9A-Za-z_]"),
                    (Some('W'), false) => out.push_str(NOT_WORD),
                    (Some('s'), false) => out.push_str("(?u:\\s)"),
                    (Some('S'), false) => out.push_str("(?u:\\S)"),
                    (Some('d'), true) => out.push_str("0-9"),
                    (Some('w'), true) => out.push_str("0-9A-Za-z_"),
                    (Some(n), _) => {
                        if let (Some((_, u)), 's' | 'S' | 'D' | 'W') = (&mut class, n) {
                            *u = true;
                        }
                        out.push('\\');
                        out.push(n);
                    }
                    (None, _) => out.push('\\'),
                }
            }
            '[' if class.is_none() => {
                class = Some((out.len(), chars.peek() == Some(&'^')));
                out.push(c);
            }
            ']' if class.is_some() => {
                out.push(c);
                if let Some((start, true)) = class.take() {
                    out.insert_str(start, "(?u:");
                    out.push(')');
                }
            }
            '.' if class.is_none() => out.push_str(NOT_LINE_TERMINATOR),
            _ => {
                if let (Some((_, u)), false) = (&mut class, c.is_ascii()) {
                    *u = true;
                }
                out.push(c);
            }
        }
    }
    out
}

/// This entry's installed row, matching the way the OS's namespace requires
/// (git-updater `findInstalled`).
///
/// Windows and macOS compare the human-facing name against the entry's `match` regex
/// (case-insensitive, unanchored unless the pattern anchors itself). Linux ignores the
/// regex and compares `name` to the entry's `linux` identifiers, exactly and
/// case-insensitively (D8-K5); an entry without identifiers never matches there. An
/// entry whose `match` is absent, or does not compile, matches nothing on Windows and
/// macOS.
pub fn find_installed<'a>(
    entry: &CatalogEntry,
    installed: &'a [InventoryRecord],
    os: Os,
) -> Option<&'a InventoryRecord> {
    let cat = catalog();
    // A catalog entry (from `entries()`) uses the regex compiled once with the catalog.
    // Any other entry value is compiled on the spot.
    if let Some(i) = cat.entries.iter().position(|e| std::ptr::eq(e, entry)) {
        return find_with(entry, cat.regexes[i].as_ref(), installed, os);
    }
    let re = entry
        .r#match
        .as_deref()
        .and_then(|src| compile_match(src).ok());
    find_with(entry, re.as_ref(), installed, os)
}

fn find_with<'a>(
    entry: &CatalogEntry,
    re: Option<&Regex>,
    installed: &'a [InventoryRecord],
    os: Os,
) -> Option<&'a InventoryRecord> {
    if os == Os::Linux {
        if entry.linux.is_empty() {
            return None;
        }
        let want: BTreeSet<String> = entry.linux.iter().map(|s| s.to_lowercase()).collect();
        return installed
            .iter()
            .find(|r| want.contains(&r.name.to_lowercase()));
    }
    let re = re?;
    installed.iter().find(|r| re.is_match(&r.name))
}

/// A catalog entry found installed on this machine (Scan this PC).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMatch {
    pub name: String,
    pub repo: RepoRef,
    /// The inventory's own name for the app ("7-Zip 26.02 (x64 edition)").
    pub display_name: String,
    /// The inventory's version, empty when it has none.
    pub installed_version: String,
    pub flavor: Option<Flavor>,
    /// What Add would track it as (Scan adds installed apps as installers).
    pub suggested_type: AppType,
    /// Already tracked (as either type).
    pub tracked: bool,
}

/// Installed catalog apps on `os` (git-updater `matchInstalled`): one row per entry that
/// is offered on `os` and has a match, in catalog order.
///
/// Linux is matched by exact package identifiers (D8-K5), so it does return rows; the
/// UI offers Scan this PC only where [`can_scan`] is true, because a package manager owns
/// those apps and adding them would install a second copy.
pub fn match_installed(
    installed: &[InventoryRecord],
    tracked: &BTreeSet<RepoRef>,
    os: Os,
) -> Vec<CatalogMatch> {
    let cat = catalog();
    let mut out = Vec::new();
    for (entry, re) in cat.entries.iter().zip(&cat.regexes) {
        if !on_platform(entry, os) {
            continue;
        }
        let Some(hit) = find_with(entry, re.as_ref(), installed, os) else {
            continue;
        };
        out.push(CatalogMatch {
            name: entry.name.clone(),
            repo: entry.repo.clone(),
            display_name: hit.name.clone(),
            installed_version: hit.version.clone(),
            flavor: hit.flavor,
            suggested_type: AppType::Installer,
            tracked: tracked.contains(&entry.repo),
        });
    }
    out
}

/// Whether Scan this PC exists on this OS.
pub const fn can_scan(os: Os) -> bool {
    matches!(os, Os::Windows | Os::Macos)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R1 gate: the catalog's regexes are compiled once, with the catalog, not on every
    /// `find_installed` call.
    #[test]
    fn find_installed_does_not_recompile_catalog_regexes() {
        let cat = entries(); // forces the one-time compile (maybe on another thread)
        let rows = [InventoryRecord {
            name: "Syncthing".into(),
            version: "1".into(),
            flavor: None,
            path: None,
            location: None,
        }];
        let before = COMPILES.with(std::cell::Cell::get);
        for entry in cat {
            let _ = find_installed(entry, &rows, Os::Windows);
        }
        assert_eq!(COMPILES.with(std::cell::Cell::get), before);
        let sync = cat.iter().find(|e| e.name == "Syncthing").unwrap();
        assert!(find_installed(sync, &rows, Os::Windows).is_some());
        assert_eq!(COMPILES.with(std::cell::Cell::get), before);
        // An entry that is not from the catalog still works, compiled on the spot.
        let own = CatalogEntry {
            r#match: Some("^sync".into()),
            ..sync.clone()
        };
        assert!(find_installed(&own, &rows, Os::Windows).is_some());
        assert_eq!(COMPILES.with(std::cell::Cell::get), before + 1);
    }
}
