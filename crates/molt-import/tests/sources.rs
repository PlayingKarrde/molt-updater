//! Finding and reading a git-updater folder, and the proof that it is never written.

mod common;

use std::collections::BTreeMap;
use std::fs;

use common::{TempDir, copy_dir, data_dir, env, fnv, snapshot};
use molt_core::MoltError;
use molt_core::config::Config;
use molt_core::host::Os;
use molt_core::state::StateFile;
use molt_import::{
    ImportSource, ReadError, apply, check_config, default_config_dir, find_sources,
    find_sources_for, map, parse_raw, read_source, read_source_typed, source_from_file,
};

fn touch(dir: &TempDir, rel: &str) -> std::path::PathBuf {
    dir.write(rel, "{\"repos\": []}")
}

// ---- find_sources ------------------------------------------------------------------------

#[test]
fn default_folders_per_os_come_from_the_env_passed_in() {
    let home = TempDir::new("home");
    let h = home.path();
    let e = |pairs: &[(&str, &std::path::Path)]| env(pairs);

    let linux = default_config_dir(Os::Linux, &e(&[("HOME", h)])).unwrap();
    assert_eq!(linux, h.join(".config").join("git-updater"));
    let xdg = home.join("xdg");
    let linux_xdg = default_config_dir(Os::Linux, &e(&[("HOME", h), ("XDG_CONFIG_HOME", &xdg)]));
    assert_eq!(linux_xdg.unwrap(), xdg.join("git-updater"));

    let mac = default_config_dir(Os::Macos, &e(&[("HOME", h)])).unwrap();
    assert_eq!(
        mac,
        h.join("Library")
            .join("Application Support")
            .join("git-updater")
    );
    // macOS ignores XDG_CONFIG_HOME, as paths.js does.
    let mac_xdg = default_config_dir(Os::Macos, &e(&[("HOME", h), ("XDG_CONFIG_HOME", &xdg)]));
    assert_eq!(mac_xdg.unwrap(), mac);

    let appdata = home.join("roaming");
    let win = default_config_dir(Os::Windows, &e(&[("APPDATA", &appdata)])).unwrap();
    assert_eq!(win, appdata.join("git-updater"));
    let win_profile = default_config_dir(Os::Windows, &e(&[("USERPROFILE", h)])).unwrap();
    assert_eq!(
        win_profile,
        h.join("AppData").join("Roaming").join("git-updater")
    );

    // Nothing to go on.
    for os in [Os::Windows, Os::Macos, Os::Linux] {
        assert_eq!(default_config_dir(os, &BTreeMap::new()), None, "{os:?}");
    }
    // An empty variable is unset (`process.env.X || fallback`).
    let empty: BTreeMap<String, String> = [("XDG_CONFIG_HOME", ""), ("HOME", h.to_str().unwrap())]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    assert_eq!(default_config_dir(Os::Linux, &empty).unwrap(), linux);
}

#[test]
fn finds_the_default_location_on_each_os_and_only_existing_files() {
    for (os, rel) in [
        (Os::Linux, ".config/git-updater"),
        (Os::Macos, "Library/Application Support/git-updater"),
        (Os::Windows, "AppData/Roaming/git-updater"),
    ] {
        let home = TempDir::new("find");
        let var = if os == Os::Windows {
            "USERPROFILE"
        } else {
            "HOME"
        };
        let e = env(&[(var, home.path())]);
        assert!(
            find_sources_for(os, &e).is_empty(),
            "{os:?}: nothing there yet"
        );

        // A folder without a config.json is not a source.
        home.write(&format!("{rel}/config.json.bak"), "x");
        assert!(find_sources_for(os, &e).is_empty(), "{os:?}: only a backup");

        let config = touch(&home, &format!("{rel}/config.json"));
        let found = find_sources_for(os, &e);
        assert_eq!(
            found,
            vec![ImportSource {
                config_file: config.clone(),
                state_file: None
            }],
            "{os:?}"
        );

        let state = home.write(&format!("{rel}/state.json"), "{}");
        assert_eq!(
            find_sources_for(os, &e)[0].state_file,
            Some(state),
            "{os:?}"
        );
    }
}

#[test]
fn the_overrides_come_first_and_each_file_appears_once() {
    let home = TempDir::new("override");
    let default = touch(&home, ".config/git-updater/config.json");
    home.write(".config/git-updater/state.json", "{}");
    let custom_dir = touch(&home, "custom/config.json");
    let state_in_custom = home.write("custom/state.json", "{}");
    let picked = touch(&home, "elsewhere/mine.json");
    let state_beside_picked = home.write("elsewhere/state.json", "{}");

    let base = env(&[("HOME", home.path())]);
    let mut with_dir = base.clone();
    with_dir.insert(
        "GITUPDATER_CONFIG_DIR".into(),
        home.join("custom").display().to_string(),
    );
    let mut with_file = with_dir.clone();
    with_file.insert("GITUPDATER_CONFIG".into(), picked.display().to_string());

    let files = |e: &BTreeMap<String, String>| -> Vec<_> {
        find_sources_for(Os::Linux, e)
            .into_iter()
            .map(|s| s.config_file)
            .collect()
    };
    assert_eq!(files(&base), vec![default.clone()]);
    assert_eq!(files(&with_dir), vec![custom_dir.clone(), default.clone()]);
    assert_eq!(
        files(&with_file),
        vec![picked.clone(), custom_dir.clone(), default.clone()]
    );

    // git-updater reads state.json from its config folder, not from beside GITUPDATER_CONFIG.
    let sources = find_sources_for(Os::Linux, &with_file);
    assert_eq!(sources[0].state_file, Some(state_in_custom.clone()));
    // With no state in that folder, one beside the file is the best guess.
    fs::remove_file(&state_in_custom).unwrap();
    let sources = find_sources_for(Os::Linux, &with_file);
    assert_eq!(sources[0].state_file, Some(state_beside_picked));

    // The same file named twice is one source.
    let mut twice = with_dir.clone();
    twice.insert("GITUPDATER_CONFIG".into(), custom_dir.display().to_string());
    assert_eq!(files(&twice), vec![custom_dir, default]);
}

#[test]
fn find_sources_uses_the_env_it_is_given() {
    let dir = TempDir::new("public");
    let config = touch(&dir, "gu/config.json");
    let e = env(&[("GITUPDATER_CONFIG_DIR", &dir.join("gu"))]);
    let found = find_sources(&e);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].config_file, config);
    // An env with nothing in it finds nothing, whatever the host has.
    assert!(find_sources(&BTreeMap::new()).is_empty());
}

#[test]
fn a_picked_file_brings_the_state_beside_it() {
    let dir = TempDir::new("picked");
    let config = touch(&dir, "a/anything.json");
    assert_eq!(source_from_file(&config).state_file, None);
    let state = dir.write("a/state.json", "{}");
    assert_eq!(source_from_file(&config).state_file, Some(state));
    // A bare file name has no folder to look in.
    assert_eq!(source_from_file("config.json").state_file, None);
}

// ---- reading -----------------------------------------------------------------------------

#[test]
fn the_sample_reads_with_its_state_and_notices_the_token() {
    let source = source_from_file(data_dir().join("sample/config.json"));
    assert!(source.state_file.is_some());
    let raw = read_source(&source).unwrap();
    assert_eq!(raw.config["repos"].as_array().unwrap().len(), 28);
    assert!(raw.state.as_object().unwrap().len() > 10);
    assert!(raw.token_file_present);
}

#[test]
fn every_kind_of_bad_file_is_told_apart() {
    let dir = data_dir().join("bad-files");
    let read = |name: &str| read_source_typed(&source_from_file(dir.join(name)));
    let detail = |name: &str| read(name).unwrap_err();

    // D8-F11: a git-updater file with no `repos` is import.badFile.
    for name in ["no-repos.json", "repos-null.json", "molt-v1-config.json"] {
        assert_eq!(
            detail(name),
            ReadError::NotAConfig {
                detail: "it has no \"repos\" list".into()
            },
            "{name}"
        );
    }
    assert_eq!(
        detail("repos-not-a-list.json"),
        ReadError::NotAConfig {
            detail: "\"repos\" isn't a list".into()
        }
    );
    assert_eq!(
        detail("categories-not-a-list.json"),
        ReadError::NotAConfig {
            detail: "\"categories\" isn't a list".into()
        }
    );
    assert_eq!(
        detail("not-an-object.json"),
        ReadError::NotAConfig {
            detail: "it isn't a JSON object".into()
        }
    );

    for name in ["not-json.json", "empty.json"] {
        match detail(name) {
            ReadError::NotJson { detail } => assert!(detail.contains("line"), "{name}: {detail}"),
            other => panic!("{name}: {other:?}"),
        }
    }
    let missing = read_source_typed(&source_from_file(dir.join("nothing-here.json")));
    assert!(matches!(missing, Err(ReadError::Unreadable { .. })));
}

#[test]
fn read_source_reports_through_molt_error() {
    let dir = data_dir().join("bad-files");
    let err = read_source(&source_from_file(dir.join("no-repos.json"))).unwrap_err();
    assert_eq!(
        err,
        MoltError::Import {
            detail: "it has no \"repos\" list".into()
        }
    );
    assert!(matches!(
        read_source(&source_from_file(dir.join("not-json.json"))),
        Err(MoltError::Import { .. })
    ));
}

#[test]
fn a_byte_order_mark_and_invalid_utf8() {
    let dir = TempDir::new("bom");
    let bom = dir.write("bom/config.json", b"\xef\xbb\xbf{\"repos\": []}");
    assert!(read_source(&source_from_file(&bom)).is_ok());
    let latin1 = dir.write("latin1/config.json", b"{\"repos\": [], \"x\": \"caf\xe9\"}");
    let err = read_source_typed(&source_from_file(&latin1)).unwrap_err();
    assert_eq!(
        err,
        ReadError::Unreadable {
            detail: "it isn't UTF-8 text".into()
        }
    );
}

#[test]
fn a_corrupt_or_odd_state_is_empty_not_an_error() {
    let dir = TempDir::new("state");
    let config = dir.write("config.json", "{\"repos\": []}");
    for state in ["", "{ not json", "[1, 2]", "null", "\"text\""] {
        dir.write("state.json", state);
        let raw = read_source(&source_from_file(&config)).unwrap();
        assert_eq!(raw.state, serde_json::json!({}), "{state:?}");
    }
    // No state file at all.
    fs::remove_file(dir.join("state.json")).unwrap();
    assert_eq!(
        read_source(&source_from_file(&config)).unwrap().state,
        serde_json::json!({})
    );
    // A state file that is named but unreadable is the same as none.
    let gone = ImportSource {
        config_file: config,
        state_file: Some(dir.join("vanished.json")),
    };
    assert_eq!(read_source(&gone).unwrap().state, serde_json::json!({}));
}

#[test]
fn check_config_is_the_whole_file_test_only() {
    use serde_json::json;
    assert!(check_config(&json!({"repos": []})).is_ok());
    assert!(check_config(&json!({"repos": [], "categories": null})).is_ok());
    // Entries are not its business: they are skipped one by one later.
    assert!(check_config(&json!({"repos": [null, 5, {"type": "weird"}]})).is_ok());
    assert!(check_config(&json!({"repos": "x"})).is_err());
    assert!(check_config(&json!(null)).is_err());
    let raw = parse_raw(
        ImportSource {
            config_file: "c.json".into(),
            state_file: None,
        },
        "{\"repos\":[]}",
        None,
        false,
    );
    assert!(raw.is_ok());
}

#[test]
fn the_token_is_noticed_beside_either_file_and_never_opened() {
    let dir = TempDir::new("token");
    let config = dir.write("gu/config.json", "{\"repos\": []}");
    assert!(
        !read_source(&source_from_file(&config))
            .unwrap()
            .token_file_present
    );
    dir.write("gu/github-token.bin", b"\x01\x02\x03");
    assert!(
        read_source(&source_from_file(&config))
            .unwrap()
            .token_file_present
    );

    // GITUPDATER_CONFIG pointing elsewhere, with the token in the folder state.json is in.
    let other = dir.write("other/mine.json", "{\"repos\": []}");
    let source = ImportSource {
        config_file: other,
        state_file: Some(dir.write("gu/state.json", "{}")),
    };
    assert!(read_source(&source).unwrap().token_file_present);
}

// ---- never written -----------------------------------------------------------------------

/// Copies the sample, locks it as hard as the OS allows, runs the whole pipeline (find,
/// read, map, apply, twice), and compares every path, byte, mtime and permission bit.
#[test]
fn the_source_folder_is_byte_identical_afterwards() {
    let dir = TempDir::new("readonly");
    let gu = dir.join("config/git-updater");
    copy_dir(&data_dir().join("sample"), &gu);

    // Read-only files, and on Unix a read-only folder: a write of any kind (a lock file, a
    // temp file, a rewrite) would fail the run, not just the comparison.
    for e in fs::read_dir(&gu).unwrap() {
        let p = e.unwrap().path();
        let mut perms = fs::metadata(&p).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&p, perms).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&gu, fs::Permissions::from_mode(0o555)).unwrap();
    }

    let before = snapshot(dir.path());
    let hashes: BTreeMap<_, _> = before
        .iter()
        .filter_map(|(p, (bytes, ..))| bytes.as_ref().map(|b| (p.clone(), fnv(b))))
        .collect();
    assert_eq!(
        hashes.len(),
        4,
        "config, state, backup and token blob: {hashes:?}"
    );

    let e = env(&[("GITUPDATER_CONFIG_DIR", &gu)]);
    let sources = find_sources(&e);
    assert_eq!(sources.len(), 1);

    let mut config = Config::default();
    let mut state = StateFile::default();
    for run in 0..2 {
        let raw = read_source(&sources[0]).unwrap();
        let preview = map(&raw, &config);
        let report = apply(&preview, &mut config, &mut state);
        assert_eq!(
            report.apps_added,
            if run == 0 { 23 } else { 0 },
            "run {run}"
        );
    }
    // The picked-file route reads the same files.
    let picked = source_from_file(gu.join("config.json"));
    read_source(&picked).unwrap();

    let after = snapshot(dir.path());
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>(),
        "paths"
    );
    for (path, was) in &before {
        let now = &after[path];
        assert_eq!(was.0, now.0, "bytes of {}", path.display());
        assert_eq!(was.1, now.1, "mtime of {}", path.display());
        assert_eq!(was.2, now.2, "permissions of {}", path.display());
    }
}
