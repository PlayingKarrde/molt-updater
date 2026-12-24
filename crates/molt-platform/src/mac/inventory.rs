//! Installed apps: `.app` bundles and their `Info.plist` files.
//!
//! The fast scan replaces git-updater's `system_profiler` call on the check path (PLAN §5.3)
//! and has to give the same answer. Measured on macOS 27.0.1 with 122 bundles in the
//! Applications folders: the same 93 apps and versions as `system_profiler`, which took
//! 3.8 s. `system_profiler` also listed two iPhone apps from the App Store; those have no
//! `Contents/Info.plist`, are never on GitHub, and are left out here.

use std::path::{Path, PathBuf};

use molt_core::assets::appfilter::is_installed_app_path;
use molt_core::host::Flavor;
use molt_core::inventory::InventoryRecord;

use crate::parse::{js_trim, macos_info_plist_identifier, macos_info_plist_version};

/// What a bundle's `Info.plist` says.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct PlistFacts {
    pub version: Option<String>,
    pub identifier: Option<String>,
}

/// Read an `Info.plist` in either form.
///
/// XML goes through git-updater's pattern, not a plist parser: it reads files a strict
/// parser refuses (one of the 122 measured). The binary form went to `defaults read`; here
/// it is decoded in process.
pub(super) fn plist_facts(bytes: &[u8]) -> PlistFacts {
    if !bytes.starts_with(b"bplist00") {
        let xml = String::from_utf8_lossy(bytes);
        return PlistFacts {
            version: macos_info_plist_version(&xml),
            identifier: macos_info_plist_identifier(&xml),
        };
    }
    let Ok(value) = plist::Value::from_reader(std::io::Cursor::new(bytes)) else {
        return PlistFacts::default();
    };
    let text = |key: &str| {
        value
            .as_dictionary()
            .and_then(|d| d.get(key))
            .and_then(plist::Value::as_string)
            .map(js_trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    PlistFacts {
        version: text("CFBundleShortVersionString").or_else(|| text("CFBundleVersion")),
        identifier: text("CFBundleIdentifier"),
    }
}

/// Updated by a store, not from a GitHub release (`parse::STORE_MANAGED`): an App Store app
/// carries its receipt inside the bundle, and Apple's own apps have Apple's identifier.
fn is_store_managed(app: &Path, facts: &PlistFacts) -> bool {
    app.join("Contents/_MASReceipt/receipt").exists()
        || facts
            .identifier
            .as_deref()
            .is_some_and(|id| id.to_ascii_lowercase().starts_with("com.apple."))
}

/// The `.app` paths under `dirs`: directly inside, or one vendor folder down (the same rule
/// [`is_installed_app_path`] applies to `system_profiler`'s list). Hidden ones are helpers
/// that `system_profiler` doesn't list either.
fn bundles(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let roots: Vec<String> = dirs
        .iter()
        .map(|d| d.to_string_lossy().into_owned())
        .collect();
    let roots: Vec<&str> = roots.iter().map(String::as_str).collect();
    let list = |dir: &Path| -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| !e.file_name().as_encoded_bytes().starts_with(b"."))
                    .map(|e| e.path())
                    .collect()
            })
            .unwrap_or_default();
        found.sort();
        found
    };
    let is_app = |p: &Path| is_installed_app_path(&p.to_string_lossy(), &roots);
    let mut out = Vec::new();
    for dir in dirs {
        for path in list(dir) {
            if is_app(&path) {
                out.push(path);
            } else if path.is_dir() {
                out.extend(list(&path).into_iter().filter(|p| is_app(p)));
            }
        }
    }
    out
}

/// Every installed app under `dirs` whose name passes `wanted`, which is asked before the
/// bundle is opened: polling for one app reads one `Info.plist`.
pub(super) fn scan(dirs: &[PathBuf], wanted: impl Fn(&str) -> bool) -> Vec<InventoryRecord> {
    bundles(dirs)
        .into_iter()
        .filter_map(|app| {
            let name = app.file_stem()?.to_string_lossy().into_owned();
            if !wanted(&name) {
                return None;
            }
            let facts = plist_facts(&std::fs::read(app.join("Contents/Info.plist")).ok()?);
            if is_store_managed(&app, &facts) {
                return None;
            }
            Some(InventoryRecord {
                name,
                version: facts.version?,
                flavor: Some(Flavor::App),
                path: Some(app.to_string_lossy().into_owned()),
                location: None,
            })
        })
        .collect()
}
