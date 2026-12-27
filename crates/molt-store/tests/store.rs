//! `Store`: config, state, check cache, activity, window state. Real files in temp folders.

mod common;

use common::{names, temp_store};
use molt_core::MoltError;
use molt_core::Timestamp;
use molt_core::activity::{ACTIVITY_KEPT, ActivityEntry, ActivityKind};
use molt_core::config::{Config, ConfigProblem};
use molt_core::state::{CheckCache, STATE_SCHEMA_VERSION, StateFile};
use molt_store::{BACKUPS_KEPT, WindowState};
use serde_json::{Value, json};

/// A config using every field kind, plus fields Molt 1 knows nothing about at every level.
const CONFIG_WITH_UNKNOWNS: &str = r#"{
  "version": 1,
  "portableRoot": "/apps",
  "categories": [
    { "name": "Games", "dir": "/games", "color": "teal" }
  ],
  "apps": [
    {
      "owner": "acme",
      "repo": "widget",
      "type": "portable",
      "category": "Games",
      "prerelease": true,
      "asset": "widget-*-linux.tar.gz",
      "skipVersion": "v1.0.0",
      "paused": true,
      "notes": "hand written",
      "futureThing": { "nested": [1, 2, { "deep": null }], "flag": true }
    },
    { "owner": "acme", "repo": "tool", "type": "installer", "installerKind": "nsis", "installerArgs": ["/S"] }
  ],
  "checkOnOpen": true,
  "theme": "dark",
  "experimental": { "a": [1, 2, 3] }
}"#;

fn write_config(store: &molt_store::Store, text: &str) {
    std::fs::create_dir_all(&store.paths().config_dir).unwrap();
    std::fs::write(&store.paths().config_file, text).unwrap();
}

fn json_of(path: &std::path::Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn config_error(e: MoltError) -> ConfigProblem {
    match e {
        MoltError::Config(c) => c.problem,
        other => panic!("expected a config error, got {other:?}"),
    }
}

// ---- config ---------------------------------------------------------------------------

#[test]
fn config_round_trip_keeps_unknown_fields_at_every_level() {
    let (_root, store) = temp_store();
    write_config(&store, CONFIG_WITH_UNKNOWNS);
    let original: Value = serde_json::from_str(CONFIG_WITH_UNKNOWNS).unwrap();

    let config = store.load_config().unwrap();
    assert_eq!(config.apps.len(), 2);
    assert_eq!(config.extra["theme"], "dark");
    assert_eq!(config.categories[0].extra["color"], "teal");
    assert_eq!(config.apps[0].extra["notes"], "hand written");

    store.save_config(&config).unwrap();
    // Same data, unknown fields included, after a save and a second load.
    assert_eq!(json_of(&store.paths().config_file), original);
    assert_eq!(store.load_config().unwrap(), config);
}

#[test]
fn a_missing_config_is_the_default_and_a_first_save_makes_no_backup() {
    let (_root, store) = temp_store();
    assert_eq!(store.load_config().unwrap(), Config::default());
    store.save_config(&Config::default()).unwrap();
    assert_eq!(names(&store.paths().config_dir), ["config.json"]);
    assert_eq!(store.load_config().unwrap(), Config::default());
}

#[test]
fn saving_what_is_already_on_disk_changes_nothing_and_makes_no_backup() {
    let (_root, store) = temp_store();
    let config: Config = serde_json::from_str(CONFIG_WITH_UNKNOWNS).unwrap();
    store.save_config(&config).unwrap();
    store.save_config(&config).unwrap();
    store.save_config(&config).unwrap();
    assert_eq!(names(&store.paths().config_dir), ["config.json"]);
}

fn config_numbered(i: usize) -> Config {
    Config {
        portable_root: Some(format!("root-{i}")),
        ..Config::default()
    }
}

fn backup_roots(store: &molt_store::Store) -> Vec<String> {
    // Oldest first, by file name (the stamps sort by time).
    names(&store.paths().config_dir)
        .into_iter()
        .filter(|n| {
            n.strip_prefix("config.json.")
                .and_then(|r| r.strip_suffix(".bak"))
                .is_some_and(|stamp| stamp.len() == 19 && stamp.ends_with('Z'))
        })
        .map(|n| {
            let v = json_of(&store.paths().config_dir.join(n));
            v["portableRoot"].as_str().unwrap().to_string()
        })
        .collect()
}

#[test]
fn backups_are_rotated_and_the_newest_ten_stay() {
    let (_root, store) = temp_store();
    assert_eq!(BACKUPS_KEPT, 10);
    // 15 saves back up configs 0..=13 (the first save has nothing to back up).
    for i in 0..15 {
        store.save_config(&config_numbered(i)).unwrap();
    }
    let kept = backup_roots(&store);
    let want: Vec<String> = (4..14).map(|i| format!("root-{i}")).collect();
    assert_eq!(kept, want);
    assert_eq!(store.load_config().unwrap(), config_numbered(14));
}

#[test]
fn rotation_leaves_files_it_did_not_make_alone() {
    let (_root, store) = temp_store();
    let dir = &store.paths().config_dir;
    std::fs::create_dir_all(dir).unwrap();
    for keep in [
        "config.json.mine.bak",
        "config.json.20200101T000000000Z.bak.txt",
        "other.json.20200101T000000000Z.bak",
        "notes.txt",
    ] {
        std::fs::write(dir.join(keep), "x").unwrap();
    }
    for i in 0..14 {
        store.save_config(&config_numbered(i)).unwrap();
    }
    let n = names(dir);
    for keep in [
        "config.json.mine.bak",
        "config.json.20200101T000000000Z.bak.txt",
        "other.json.20200101T000000000Z.bak",
        "notes.txt",
    ] {
        assert!(n.contains(&keep.to_string()), "{keep} was removed: {n:?}");
    }
    assert_eq!(backup_roots(&store).len(), BACKUPS_KEPT);
}

#[test]
fn a_config_file_elsewhere_keeps_its_backups_beside_it() {
    let root = tempfile::tempdir().unwrap();
    let mut paths = molt_store::MoltPaths::at(root.path().join("cfg"), root.path().join("data"));
    paths.config_file = root.path().join("portable").join("my.json");
    let store = molt_store::Store::new(paths);
    store.save_config(&config_numbered(1)).unwrap();
    store.save_config(&config_numbered(2)).unwrap();
    let n = names(&root.path().join("portable"));
    assert_eq!(n.len(), 2);
    assert!(n.contains(&"my.json".to_string()));
    assert!(
        n.iter()
            .any(|x| x.starts_with("my.json.") && x.ends_with(".bak"))
    );
    assert!(!root.path().join("cfg").exists());
}

#[test]
fn a_syntax_error_says_where() {
    let (_root, store) = temp_store();
    write_config(&store, "{\n  \"version\": 1,\n  \"apps\": [,\n}\n");
    match config_error(store.load_config().unwrap_err()) {
        ConfigProblem::Syntax { line, column, .. } => {
            assert_eq!(line, 3);
            assert!(column >= 1);
        }
        other => panic!("{other:?}"),
    }
    // A field of the wrong type is a syntax error too (D8-F11), located.
    write_config(
        &store,
        "{\n \"version\": 1,\n \"apps\": [{\"owner\":\"a\",\"repo\":\"b\",\"type\":\"zip\"}]\n}",
    );
    assert!(matches!(
        config_error(store.load_config().unwrap_err()),
        ConfigProblem::Syntax { line: 3, .. }
    ));
}

#[test]
fn a_newer_config_is_refused_and_never_overwritten() {
    let (_root, store) = temp_store();
    // Shaped nothing like v1: it must still be reported as "newer", not as a syntax error.
    let newer = r#"{ "version": 2, "profiles": { "work": [] } }"#;
    write_config(&store, newer);
    assert_eq!(
        config_error(store.load_config().unwrap_err()),
        ConfigProblem::NewerVersion {
            found: 2,
            supported: 1
        }
    );
    // A newer shape that v1 cannot even parse (apps as a map) is "newer", not a syntax error.
    write_config(&store, r#"{ "version": 3, "apps": { "acme/widget": {} } }"#);
    assert_eq!(
        config_error(store.load_config().unwrap_err()),
        ConfigProblem::NewerVersion {
            found: 3,
            supported: 1
        }
    );
    write_config(&store, newer);
    let before = std::fs::read(&store.paths().config_file).unwrap();
    assert!(matches!(
        store.save_config(&Config::default()),
        Err(MoltError::Config(_))
    ));
    assert_eq!(std::fs::read(&store.paths().config_file).unwrap(), before);
    assert_eq!(names(&store.paths().config_dir), ["config.json"]);
}

#[test]
fn a_config_the_engine_would_flag_still_loads_and_saves() {
    let (_root, store) = temp_store();
    // A portable app with no folder (no dir, category or portableRoot): a designed row
    // state, shown by the engine, so the store must not refuse it.
    let no_folder = r#"{ "version": 1, "apps": [
        { "owner": "a", "repo": "b", "type": "portable" } ] }"#;
    write_config(&store, no_folder);
    let config = store.load_config().unwrap();
    assert_eq!(config.apps.len(), 1);
    assert!(molt_core::config::validate(&config).is_err());
    let mut changed = config.clone();
    changed.check_on_open = true;
    store.save_config(&changed).unwrap();
    assert_eq!(store.load_config().unwrap(), changed);

    // Duplicates and an unknown category are the engine's to report too.
    let dup = r#"{ "version": 1, "apps": [
        { "owner": "a", "repo": "b", "type": "installer" },
        { "owner": "A", "repo": "B", "type": "installer" } ] }"#;
    write_config(&store, dup);
    assert_eq!(store.load_config().unwrap().apps.len(), 2);
}

#[test]
fn version_zero_is_not_a_schema_version() {
    let (_root, store) = temp_store();
    write_config(&store, r#"{ "version": 0 }"#);
    assert!(matches!(
        config_error(store.load_config().unwrap_err()),
        ConfigProblem::UnsupportedVersion { .. }
    ));
    let zero = Config {
        version: 0,
        ..Config::default()
    };
    assert!(store.save_config(&zero).is_err());
}

#[test]
fn one_leading_bom_is_ignored() {
    let (_root, store) = temp_store();
    write_config(&store, &format!("\u{FEFF}{CONFIG_WITH_UNKNOWNS}"));
    let config = store.load_config().unwrap();
    assert_eq!(config.apps.len(), 2);
    // Saving writes it back without the BOM, keeping the old file as a backup.
    let mut changed = config.clone();
    changed.check_on_open = false;
    store.save_config(&changed).unwrap();
    let bytes = std::fs::read(&store.paths().config_file).unwrap();
    assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert_eq!(store.load_config().unwrap(), changed);
    // A newer-version file with a BOM is still recognised as newer.
    write_config(&store, "\u{FEFF}{ \"version\": 2, \"x\": [] }");
    assert!(matches!(
        config_error(store.load_config().unwrap_err()),
        ConfigProblem::NewerVersion { found: 2, .. }
    ));
    assert!(store.save_config(&Config::default()).is_err());
    // Two BOMs are not one: that stays a syntax error.
    write_config(&store, "\u{FEFF}\u{FEFF}{ \"version\": 1 }");
    assert!(matches!(
        config_error(store.load_config().unwrap_err()),
        ConfigProblem::Syntax { .. }
    ));
}

#[test]
fn restore_takes_the_newest_backup_that_parses_and_keeps_the_broken_file() {
    let (_root, store) = temp_store();
    for i in 0..4 {
        store.save_config(&config_numbered(i)).unwrap();
    }
    // Backups hold root-0, root-1, root-2. Break the newest backup and the live file.
    let dir = store.paths().config_dir.clone();
    let mut backups: Vec<String> = names(&dir)
        .into_iter()
        .filter(|n| n.ends_with(".bak"))
        .collect();
    backups.sort();
    assert_eq!(backups.len(), 3);
    std::fs::write(dir.join(&backups[2]), "{ not json").unwrap();
    std::fs::write(&store.paths().config_file, "{ also broken").unwrap();

    // 2026-12-11T10:15:30.123Z
    let now = Timestamp(1_796_984_130_123);
    let restored = store.restore_config_backup(now).unwrap();
    assert_eq!(restored, config_numbered(1));
    assert_eq!(store.load_config().unwrap(), config_numbered(1));
    let broken = dir.join("config.broken-20261211T101530123Z.json");
    assert_eq!(std::fs::read_to_string(broken).unwrap(), "{ also broken");
    // The backup used stays.
    assert!(names(&dir).contains(&backups[1]));
    // No leftovers from the atomic write.
    assert!(!names(&dir).iter().any(|n| n.contains(".tmp-")));
}

#[test]
fn restore_without_a_usable_backup_is_no_config_backup() {
    let (_root, store) = temp_store();
    assert_eq!(
        store.restore_config_backup(Timestamp(0)).unwrap_err(),
        MoltError::NoConfigBackup
    );
    store.save_config(&config_numbered(0)).unwrap();
    store.save_config(&config_numbered(1)).unwrap();
    let dir = store.paths().config_dir.clone();
    let backup = names(&dir)
        .into_iter()
        .find(|n| n.ends_with(".bak"))
        .unwrap();
    // A backup that doesn't parse (here: a newer version) doesn't count.
    std::fs::write(dir.join(backup), r#"{"version":2}"#).unwrap();
    let live = std::fs::read(&store.paths().config_file).unwrap();
    assert_eq!(
        store.restore_config_backup(Timestamp(0)).unwrap_err(),
        MoltError::NoConfigBackup
    );
    // A failed restore leaves everything as it was.
    assert_eq!(std::fs::read(&store.paths().config_file).unwrap(), live);
    assert!(!names(&dir).iter().any(|n| n.contains("broken")));
}

#[test]
fn restore_works_with_no_live_config() {
    let (_root, store) = temp_store();
    store.save_config(&config_numbered(0)).unwrap();
    store.save_config(&config_numbered(1)).unwrap();
    std::fs::remove_file(&store.paths().config_file).unwrap();
    let restored = store.restore_config_backup(Timestamp(5)).unwrap();
    assert_eq!(restored, config_numbered(0));
    assert!(
        !names(&store.paths().config_dir)
            .iter()
            .any(|n| n.contains("broken"))
    );
}

/// R2: a save replaces the file (temp file, then rename) rather than rewriting it in place,
/// so a crash mid-write can't leave a truncated config or state. A hard link to the old
/// file still holds the old bytes only if the new ones went to a new file.
#[cfg(unix)]
#[test]
fn saves_replace_the_file_rather_than_rewrite_it_in_place() {
    let (_root, store) = temp_store();
    let first = Config {
        portable_root: Some("/one".into()),
        ..Config::default()
    };
    store.save_config(&first).unwrap();
    store.save_state(&StateFile::default()).unwrap();
    let config_link = store.paths().config_dir.join("config-link");
    let state_link = store.paths().config_dir.join("state-link");
    std::fs::hard_link(&store.paths().config_file, &config_link).unwrap();
    std::fs::hard_link(store.paths().state_file(), &state_link).unwrap();
    let config_before = std::fs::read(&config_link).unwrap();
    let state_before = std::fs::read(&state_link).unwrap();

    store
        .save_config(&Config {
            portable_root: Some("/two".into()),
            ..Config::default()
        })
        .unwrap();
    let mut state = StateFile::default();
    state.extra.insert("marker".into(), json!(true));
    store.save_state(&state).unwrap();

    assert_eq!(std::fs::read(&config_link).unwrap(), config_before);
    assert_eq!(std::fs::read(&state_link).unwrap(), state_before);
    assert_ne!(
        std::fs::read(&store.paths().config_file).unwrap(),
        config_before
    );
    assert_ne!(
        std::fs::read(store.paths().state_file()).unwrap(),
        state_before
    );
}

// ---- state ----------------------------------------------------------------------------

#[test]
fn state_round_trip_keeps_unknown_fields() {
    let (_root, store) = temp_store();
    assert_eq!(store.load_state().unwrap(), StateFile::default());
    let text = json!({
        "version": 1,
        "apps": {
            "acme/widget#portable": {
                "tag": "v1.2.0", "version": "1.2.0", "assetName": "widget.zip",
                "installedAt": 1_700_000_000_000_i64, "files": ["widget.exe", "data/a.dat"],
                "signedBy": "someone"
            }
        },
        "lastRun": { "ok": true }
    });
    std::fs::create_dir_all(&store.paths().config_dir).unwrap();
    std::fs::write(store.paths().state_file(), text.to_string()).unwrap();
    let state = store.load_state().unwrap();
    assert_eq!(state.extra["lastRun"], json!({ "ok": true }));
    store.save_state(&state).unwrap();
    assert_eq!(json_of(&store.paths().state_file()), text);
    assert_eq!(store.load_state().unwrap(), state);
}

#[test]
fn a_corrupt_state_file_is_moved_aside_and_state_starts_empty() {
    let (_root, store) = temp_store();
    std::fs::create_dir_all(&store.paths().config_dir).unwrap();
    std::fs::write(store.paths().state_file(), "{ truncated").unwrap();
    assert_eq!(store.load_state().unwrap(), StateFile::default());
    let n = names(&store.paths().config_dir);
    assert_eq!(n.len(), 1, "{n:?}");
    assert!(n[0].starts_with("state.corrupt-") && n[0].ends_with(".json"));
    assert_eq!(
        std::fs::read_to_string(store.paths().config_dir.join(&n[0])).unwrap(),
        "{ truncated"
    );
    // A second corrupt file doesn't overwrite the first one.
    std::fs::write(store.paths().state_file(), "{ again").unwrap();
    assert_eq!(store.load_state().unwrap(), StateFile::default());
    assert_eq!(names(&store.paths().config_dir).len(), 2);
}

#[test]
fn one_unreadable_state_entry_is_dropped_and_the_rest_are_kept() {
    // D8-F19: a key that can't be parsed (or a record of the wrong shape) costs only itself.
    let (_root, store) = temp_store();
    std::fs::create_dir_all(&store.paths().config_dir).unwrap();
    let good = |tag: &str| json!({ "tag": tag, "version": tag.trim_start_matches('v') });
    let text = json!({
        "version": 1,
        "apps": {
            "acme/widget#portable": good("v1.2.0"),
            "a/b/c#portable": good("v9.9.9"),
            "no-type-at-all": good("v3.0.0"),
            "acme/broken#portable": { "tag": 7 },
            "acme/tool#installer": good("v2.0.0"),
        },
        "lastRun": { "ok": true }
    });
    std::fs::write(store.paths().state_file(), text.to_string()).unwrap();
    let state = store.load_state().unwrap();
    let keys: Vec<String> = state.apps.keys().map(ToString::to_string).collect();
    assert_eq!(keys, ["acme/tool#installer", "acme/widget#portable"]);
    assert_eq!(
        state
            .apps
            .values()
            .map(|r| r.tag.as_str())
            .collect::<Vec<_>>(),
        ["v2.0.0", "v1.2.0"]
    );
    assert_eq!(state.extra["lastRun"], json!({ "ok": true }));
    // The file itself was not moved aside.
    assert_eq!(names(&store.paths().config_dir), ["state.json"]);
}

#[test]
fn a_state_file_from_a_newer_molt_is_refused_and_left_alone() {
    let (_root, store) = temp_store();
    std::fs::create_dir_all(&store.paths().config_dir).unwrap();
    let text = format!(
        r#"{{ "version": {}, "apps": {{}} }}"#,
        STATE_SCHEMA_VERSION + 1
    );
    std::fs::write(store.paths().state_file(), &text).unwrap();
    assert!(matches!(
        config_error(store.load_state().unwrap_err()),
        ConfigProblem::NewerVersion { .. }
    ));
    assert_eq!(names(&store.paths().config_dir), ["state.json"]);
}

// ---- check cache ----------------------------------------------------------------------

#[test]
fn check_cache_round_trips_with_unknown_fields_and_survives_corruption() {
    let (_root, store) = temp_store();
    assert_eq!(store.load_check_cache().unwrap(), CheckCache::default());
    let text = json!({
        "apps": {
            "acme/widget#installer": {
                "checkedAt": 1_700_000_123_456_i64,
                "latest": { "tag": "v2.0.0", "version": "2.0.0", "name": "Two", "notes": "- fixes" },
                "asset": "widget-setup.exe"
            }
        },
        "schemaHint": 3
    });
    std::fs::create_dir_all(&store.paths().data_dir).unwrap();
    std::fs::write(store.paths().check_cache_file(), text.to_string()).unwrap();
    let cache = store.load_check_cache().unwrap();
    assert_eq!(cache.apps.len(), 1);
    store.save_check_cache(&cache).unwrap();
    assert_eq!(json_of(&store.paths().check_cache_file()), text);

    std::fs::write(store.paths().check_cache_file(), "garbage").unwrap();
    assert_eq!(store.load_check_cache().unwrap(), CheckCache::default());
    store.save_check_cache(&cache).unwrap();
    assert_eq!(store.load_check_cache().unwrap(), cache);
    // The cache lives in the data folder, not the config folder.
    assert!(!store.paths().config_dir.join("check-cache.json").exists());
}

// ---- activity -------------------------------------------------------------------------

fn entry(id: u64) -> ActivityEntry {
    ActivityEntry {
        id,
        at: Timestamp(1_700_000_000_000 + id as i64),
        kind: ActivityKind::Imported {
            apps: id as u32,
            skipped: 0,
        },
    }
}

#[test]
fn activity_appends_in_order_and_is_a_ring_of_500() {
    let (_root, store) = temp_store();
    assert_eq!(ACTIVITY_KEPT, 500);
    assert!(store.load_activity().unwrap().is_empty());
    for id in 0..ACTIVITY_KEPT as u64 {
        store.append_activity(&entry(id)).unwrap();
    }
    let all = store.load_activity().unwrap();
    assert_eq!(all.len(), 500);
    assert_eq!(all.first().unwrap().id, 0);
    assert_eq!(all.last().unwrap().id, 499);

    for id in 500..520 {
        store.append_activity(&entry(id)).unwrap();
    }
    let all = store.load_activity().unwrap();
    assert_eq!(all.len(), 500);
    assert_eq!(all.first().unwrap().id, 20);
    assert_eq!(all.last().unwrap().id, 519);
    // On disk too, not only in what load returns.
    let lines = std::fs::read_to_string(store.paths().activity_file())
        .unwrap()
        .lines()
        .count();
    assert_eq!(lines, 500);
    assert_eq!(names(&store.paths().config_dir), ["activity.jsonl"]);
}

#[test]
fn the_activity_file_never_holds_more_than_500_lines() {
    // R2: every append past the limit trims, not only every other one.
    let (_root, store) = temp_store();
    for id in 0..=ACTIVITY_KEPT as u64 {
        store.append_activity(&entry(id)).unwrap();
        let lines = std::fs::read_to_string(store.paths().activity_file())
            .unwrap()
            .lines()
            .count();
        assert!(lines <= ACTIVITY_KEPT, "{lines} lines after entry {id}");
    }
    let all = store.load_activity().unwrap();
    assert_eq!((all.first().unwrap().id, all.last().unwrap().id), (1, 500));
}

#[test]
fn activity_skips_a_torn_line_and_recovers_on_the_next_append() {
    let (_root, store) = temp_store();
    store.append_activity(&entry(1)).unwrap();
    // A crash mid-append: the last line is cut short and has no newline.
    let path = store.paths().activity_file();
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("{\"id\":2,\"at\":17");
    std::fs::write(&path, text).unwrap();
    assert_eq!(store.load_activity().unwrap(), vec![entry(1)]);
    store.append_activity(&entry(3)).unwrap();
    assert_eq!(store.load_activity().unwrap(), vec![entry(1), entry(3)]);
}

// ---- window state ---------------------------------------------------------------------

#[test]
fn window_state_round_trips_and_ignores_a_useless_file() {
    let (_root, store) = temp_store();
    assert_eq!(store.load_window_state(), None);
    let mut state = WindowState {
        x: Some(-20),
        y: Some(40),
        width: Some(1100),
        height: Some(700),
        maximized: true,
        collapsed_categories: vec!["Games".into()],
        sort: Some("status".into()),
        sort_reversed: true,
        details_hidden: true,
        activity_seen: Some(1_700_000_000_000),
        ..WindowState::default()
    };
    state.extra.insert("sidebarWidth".into(), json!(240));
    store.save_window_state(&state).unwrap();
    assert_eq!(store.load_window_state(), Some(state.clone()));
    assert_eq!(names(&store.paths().config_dir), ["window-state.json"]);

    std::fs::write(store.paths().window_state_file(), "nope").unwrap();
    assert_eq!(store.load_window_state(), None);

    // A zero size is no size; the rest is kept.
    std::fs::write(
        store.paths().window_state_file(),
        r#"{"x":5,"y":6,"width":0,"height":0,"collapsedCategories":["A"]}"#,
    )
    .unwrap();
    let loaded = store.load_window_state().unwrap();
    assert_eq!((loaded.width, loaded.height), (None, None));
    assert_eq!(loaded.x, Some(5));
    assert_eq!(loaded.collapsed_categories, ["A"]);
}

/// R2: the in-memory store is public, so its `Debug` must not print the token.
#[test]
fn the_memory_secret_store_never_prints_its_token() {
    let held = molt_store::MemorySecretStore::with_token("ghp_r2secretvalue");
    let shown = format!("{held:?}");
    assert!(!shown.contains("r2secretvalue"), "{shown}");
    assert!(shown.contains("<redacted>"), "{shown}");
    let empty = format!("{:?}", molt_store::MemorySecretStore::new());
    assert!(
        empty.contains("None") && !empty.contains("<redacted>"),
        "{empty}"
    );
}
