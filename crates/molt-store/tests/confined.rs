//! No file is written outside Molt's folders.
//!
//! One temp root holds Molt's two folders plus neighbours that must never change: a fake
//! home with the folders other programs use, and an unrelated folder. The whole root is
//! snapshotted (every path, with its content) before and after a run through every store
//! operation, and the difference must lie inside the two Molt folders.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use molt_core::Timestamp;
use molt_core::activity::{ActivityEntry, ActivityKind};
use molt_core::config::Config;
use molt_core::state::{CheckCache, StateFile};
use molt_store::{Env, MoltPaths, Store, WindowState};

/// Every file and folder under `root`, relative, with the file's bytes.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let rel = entry.path().strip_prefix(root).unwrap().to_path_buf();
            if entry.file_type().unwrap().is_dir() {
                out.insert(rel, None);
                walk(root, &entry.path(), out);
            } else {
                out.insert(rel, Some(std::fs::read(entry.path()).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// Paths that differ between two snapshots: added, removed or changed.
fn differences(
    before: &BTreeMap<PathBuf, Option<Vec<u8>>>,
    after: &BTreeMap<PathBuf, Option<Vec<u8>>>,
) -> Vec<PathBuf> {
    let mut all: Vec<&PathBuf> = before.keys().chain(after.keys()).collect();
    all.sort();
    all.dedup();
    all.into_iter()
        .filter(|p| before.get(*p) != after.get(*p))
        .cloned()
        .collect()
}

/// Everything the store can do, including the failure and recovery paths.
fn exercise(store: &Store) {
    let mut config = Config {
        portable_root: Some("/apps".into()),
        ..Config::default()
    };
    store.load_config().unwrap();
    for i in 0..13 {
        config.portable_root = Some(format!("/apps-{i}"));
        store.save_config(&config).unwrap();
    }
    std::fs::write(&store.paths().config_file, "{ broken").unwrap();
    assert!(store.load_config().is_err());
    store.restore_config_backup(Timestamp(1_000)).unwrap();

    store.save_state(&StateFile::default()).unwrap();
    store.load_state().unwrap();
    std::fs::write(store.paths().state_file(), "{ broken").unwrap();
    store.load_state().unwrap();

    store.save_check_cache(&CheckCache::default()).unwrap();
    store.load_check_cache().unwrap();

    for id in 0..520 {
        store
            .append_activity(&ActivityEntry {
                id,
                at: Timestamp(id as i64),
                kind: ActivityKind::Imported {
                    apps: 1,
                    skipped: 0,
                },
            })
            .unwrap();
    }
    store.load_activity().unwrap();

    store.save_window_state(&WindowState::default()).unwrap();
    store.load_window_state();

    let lock = store.acquire_update_lock().unwrap();
    assert!(store.acquire_update_lock().is_err());
    store.update_lock_holder();
    drop(lock);
}

fn root_with_neighbours() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for (dir, file) in [
        ("home/.config/git-updater", "config.json"),
        ("home/.config/other-app", "settings.json"),
        ("home/.local/share/git-updater", "state.json"),
        ("home", ".bashrc"),
        ("elsewhere", "notes.txt"),
    ] {
        std::fs::create_dir_all(root.path().join(dir)).unwrap();
        std::fs::write(root.path().join(dir).join(file), "untouched").unwrap();
    }
    root
}

fn assert_confined(root: &Path, before: &BTreeMap<PathBuf, Option<Vec<u8>>>, allowed: &[&str]) {
    let after = snapshot(root);
    let changed = differences(before, &after);
    assert!(
        !changed.is_empty(),
        "the run wrote nothing; the test is blind"
    );
    let outside: Vec<_> = changed
        .iter()
        .filter(|p| {
            // Inside a Molt folder, or the empty parent folders made on the way to one.
            let is_dir = after.get(*p).is_some_and(Option::is_none);
            !allowed
                .iter()
                .any(|a| p.starts_with(a) || (is_dir && Path::new(a).starts_with(p)))
        })
        .collect();
    assert!(
        outside.is_empty(),
        "files touched outside Molt's folders: {outside:?}"
    );
    // Nothing was left half-written.
    let temp: Vec<_> = after
        .keys()
        .filter(|p| p.to_string_lossy().contains(".tmp-"))
        .collect();
    assert!(temp.is_empty(), "temp files left behind: {temp:?}");
}

#[test]
fn explicit_folders_confine_every_write() {
    let root = root_with_neighbours();
    let paths = MoltPaths::at(
        root.path().join("molt-config"),
        root.path().join("molt-data"),
    );
    let before = snapshot(root.path());
    exercise(&Store::new(paths));
    assert_confined(root.path(), &before, &["molt-config", "molt-data"]);
}

#[test]
fn folders_resolved_from_the_environment_confine_every_write() {
    let root = root_with_neighbours();
    let env = Env {
        vars: [
            ("HOME", root.path().join("home")),
            ("MOLT_CONFIG_DIR", root.path().join("m/c")),
            ("MOLT_DATA_DIR", root.path().join("m/d")),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string_lossy().into_owned()))
        .collect(),
    };
    let paths = MoltPaths::resolve(&env).unwrap();
    assert_eq!(paths.config_dir, root.path().join("m/c"));
    let before = snapshot(root.path());
    exercise(&Store::new(paths));
    assert_confined(root.path(), &before, &["m"]);
}

#[test]
fn default_folders_under_a_fake_home_confine_every_write() {
    let root = root_with_neighbours();
    let env = Env {
        vars: [(
            "HOME".to_string(),
            root.path().join("home/fake").to_string_lossy().into_owned(),
        )]
        .into_iter()
        .collect(),
    };
    let paths = MoltPaths::resolve_for(&env, molt_core::host::Os::Linux).unwrap();
    let before = snapshot(root.path());
    exercise(&Store::new(paths));
    assert_confined(
        root.path(),
        &before,
        &[
            "home/fake/.config/molt-updater",
            "home/fake/.local/share/molt-updater",
        ],
    );
}

#[test]
fn a_config_file_override_adds_only_its_own_folder() {
    let root = root_with_neighbours();
    let mut paths = MoltPaths::at(
        root.path().join("molt-config"),
        root.path().join("molt-data"),
    );
    paths.config_file = root.path().join("portable/molt.json");
    let before = snapshot(root.path());
    exercise(&Store::new(paths));
    assert_confined(
        root.path(),
        &before,
        &["molt-config", "molt-data", "portable"],
    );
}
