//! The mapping: every skip reason, every cleared pattern, the field-by-field table, the
//! merge on a re-run, and git-updater's own `validateConfig` / `validateCategories`
//! fixtures run through the importer.

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use common::{data_dir, read_json};
use molt_core::config::{self, AppDef, Category, Config, InstallerKind};
use molt_core::state::{InstalledRecord, StateFile};
use molt_core::{AppKey, AppType, RepoRef, Timestamp};
use molt_import::{
    ImportPreview, ImportSource, RawSource, SkipReason, apply, check_config, map, parse_raw,
};
use serde_json::{Value, json};

fn raw(config: Value, state: Value) -> RawSource {
    RawSource {
        source: ImportSource {
            config_file: "/example/git-updater/config.json".into(),
            state_file: None,
        },
        config,
        state,
        token_file_present: false,
    }
}

fn preview(config: Value) -> ImportPreview {
    map(&raw(config, json!({})), &Config::default())
}

fn keys(p: &ImportPreview) -> Vec<String> {
    p.apps.iter().map(|a| a.def.key().to_string()).collect()
}

fn the_app(p: &ImportPreview) -> &AppDef {
    assert_eq!(p.apps.len(), 1, "{:?}", p.skipped);
    &p.apps[0].def
}

/// Every variant, once. The match has no wildcard, so a new reason breaks the build here
/// until a fixture file for it is added to `tests/data/skips/`.
fn kind_name(r: &SkipReason) -> &'static str {
    match r {
        SkipReason::NotAnObject => "notAnObject",
        SkipReason::MissingOwnerOrRepo => "missingOwnerOrRepo",
        SkipReason::InvalidOwnerOrRepo => "invalidOwnerOrRepo",
        SkipReason::BadType { .. } => "badType",
        SkipReason::WrongFieldType { .. } => "wrongFieldType",
        SkipReason::UnknownCategory { .. } => "unknownCategory",
        SkipReason::BadInstallerKind { .. } => "badInstallerKind",
        SkipReason::EmptyTagPrefix => "emptyTagPrefix",
        SkipReason::Duplicate { .. } => "duplicate",
        SkipReason::BadCategory { .. } => "badCategory",
    }
}

const ALL_KINDS: [&str; 10] = [
    "notAnObject",
    "missingOwnerOrRepo",
    "invalidOwnerOrRepo",
    "badType",
    "wrongFieldType",
    "unknownCategory",
    "badInstallerKind",
    "emptyTagPrefix",
    "duplicate",
    "badCategory",
];

// ---- one fixture file per skip reason -----------------------------------------------------

/// `expect.skipped` entries are compared on the keys they name (`at`, `label`, `appType`,
/// `reason`); the rest of the skip is not their business.
fn assert_subset(expected: &Value, actual: &Value, what: &str) {
    for (k, v) in expected.as_object().unwrap() {
        assert_eq!(&actual[k], v, "{what}: {k}");
    }
}

#[test]
fn every_skip_reason_has_a_fixture_and_every_fixture_passes() {
    let dir = data_dir().join("skips");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    assert_eq!(files.len(), 12, "files in tests/data/skips: {files:?}");

    let mut seen_kinds = BTreeSet::new();
    let mut total_skips = 0;
    let mut total_cleared = 0;
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let case = read_json(path);
        let p = preview(case["config"].clone());
        let expect = &case["expect"];

        let got_keys: Vec<Value> = keys(&p).into_iter().map(Value::String).collect();
        assert_eq!(
            &Value::Array(got_keys),
            &expect["apps"],
            "{name}: imported apps"
        );

        let want_skips = expect["skipped"].as_array().unwrap();
        assert_eq!(
            p.skipped.len(),
            want_skips.len(),
            "{name}: skips {:?}",
            p.skipped
        );
        for (got, want) in p.skipped.iter().zip(want_skips) {
            assert_subset(want, &serde_json::to_value(got).unwrap(), &name);
            seen_kinds.insert(kind_name(&got.reason));
        }
        total_skips += want_skips.len();

        let want_cleared = expect
            .get("cleared")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        assert_eq!(
            p.cleared_patterns.len(),
            want_cleared.len(),
            "{name}: {:?}",
            p.cleared_patterns
        );
        for (got, want) in p.cleared_patterns.iter().zip(&want_cleared) {
            assert_subset(want, &serde_json::to_value(got).unwrap(), &name);
            assert!(!got.reason.is_empty(), "{name}: a cleared pattern says why");
        }
        total_cleared += want_cleared.len();

        if let Some(assets) = expect.get("assets") {
            for (key, want) in assets.as_object().unwrap() {
                let app = p
                    .apps
                    .iter()
                    .find(|a| a.def.key().to_string() == *key)
                    .unwrap();
                let got = app.def.asset.as_ref().map(|a| Value::String(a.0.clone()));
                assert_eq!(got.unwrap_or(Value::Null), *want, "{name}: asset of {key}");
            }
        }
        if let Some(cats) = expect.get("categories") {
            let got: Vec<_> = p
                .categories
                .iter()
                .map(|c| Value::String(c.name.clone()))
                .collect();
            assert_eq!(&Value::Array(got), cats, "{name}: categories kept");
        }
    }
    assert_eq!(
        seen_kinds,
        BTreeSet::from(ALL_KINDS),
        "a fixture file per skip reason"
    );
    assert_eq!((total_skips, total_cleared), (58, 4));
}

#[test]
fn a_skipped_entry_costs_only_itself() {
    // Each skip fixture also has an importable app (or none, by design): the importable
    // ones carry on with their own values.
    let case = read_json(&data_dir().join("skips/bad-installer-kind.json"));
    let p = preview(case["config"].clone());
    let g = p.apps.iter().find(|a| a.def.repo == "g").unwrap();
    assert_eq!(g.def.app_type, AppType::Portable);
    assert_eq!(g.def.dir.as_deref(), Some("/home/example/Apps/g"));
    assert_eq!(
        g.def.installer_kind, None,
        "a portable entry's invalid kind is dropped"
    );
    let i = p.apps.iter().find(|a| a.def.repo == "i").unwrap();
    assert_eq!(i.def.installer_kind, Some(InstallerKind::Nsis));
}

// ---- the field table ---------------------------------------------------------------------

#[test]
fn every_field_lands_where_the_table_says() {
    let p = preview(json!({
        "portableRoot": "C:/PortableApps",
        "categories": [{"name": "Games", "dir": "D:/Games", "x-note": 1}],
        "checkOnOpen": true,
        "repos": [{
            "owner": "acme", "repo": "widget", "type": "portable", "category": "games",
            "prerelease": true, "tagPrefix": "v", "asset": "*-win64.zip",
            "detect": "Widget", "process": "widget.exe",
            "install": {"dir": "E:/Elsewhere/widget", "strip": 2, "kind": "nsis",
                        "args": ["/S"], "x-hint": "kept"},
            "x-note": {"keep": [1, 2]}
        }]
    }));
    let app = the_app(&p);
    let mut want = AppDef::new(RepoRef::new("acme", "widget"), AppType::Portable);
    want.category = Some("games".into());
    want.prerelease = true;
    want.tag_prefix = Some("v".into());
    want.asset = Some(config::AssetPattern("*-win64.zip".into()));
    want.detect = Some("Widget".into());
    want.process = Some("widget.exe".into());
    want.dir = Some("E:/Elsewhere/widget".into());
    want.strip = Some(2);
    want.installer_kind = Some(InstallerKind::Nsis);
    want.installer_args = vec!["/S".into()];
    want.extra =
        serde_json::from_value(json!({"x-note": {"keep": [1, 2]}, "install": {"x-hint": "kept"}}))
            .unwrap();
    assert_eq!(app, &want);

    assert_eq!(p.portable_root.as_deref(), Some("C:/PortableApps"));
    assert_eq!(p.categories.len(), 1);
    assert_eq!(p.categories[0].extra["x-note"], json!(1));
    assert!(p.check_on_open);
    assert!(!p.self_update_prerelease);

    // The result is a valid v1 file: written out and read back, it's the same config.
    let mut cfg = Config::default();
    apply(&p, &mut cfg, &mut StateFile::default());
    config::validate(&cfg).unwrap();
    let again: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
    assert_eq!(again, cfg);
}

#[test]
fn falsy_and_empty_values_are_absent() {
    let p = preview(json!({"portableRoot": "", "repos": [{
        "owner": "acme", "repo": "widget", "type": "installer",
        "prerelease": 0, "category": null, "tagPrefix": null, "asset": null,
        "detect": "", "process": "", "install": {"dir": "", "kind": "", "strip": null, "args": null}
    }]}));
    assert_eq!(p.portable_root, None, "git-updater's \"\" means unset");
    let app = the_app(&p);
    assert_eq!(
        app,
        &AppDef::new(RepoRef::new("acme", "widget"), AppType::Installer)
    );

    // JavaScript truthiness for the flags.
    for (value, want) in [
        (json!(true), true),
        (json!(1), true),
        (json!("yes"), true),
        (json!(false), false),
        (json!(null), false),
        (json!(""), false),
    ] {
        let p = preview(
            json!({"repos": [{"owner": "o", "repo": "r", "type": "installer", "prerelease": value.clone()}]}),
        );
        assert_eq!(the_app(&p).prerelease, want, "prerelease {value}");
        let p = preview(
            json!({"checkOnOpen": value.clone(), "selfUpdatePrerelease": value.clone(), "repos": []}),
        );
        assert_eq!(
            (p.check_on_open, p.self_update_prerelease),
            (want, want),
            "flags {value}"
        );
    }
}

#[test]
fn install_details_that_a_typed_app_cannot_hold_are_dropped() {
    let one = |install: Value| {
        let p = preview(
            json!({"repos": [{"owner": "o", "repo": "r", "type": "installer", "install": install}]}),
        );
        the_app(&p).clone()
    };
    // args: a list of strings or nothing.
    assert_eq!(
        one(json!({"args": ["/S", "/D=x"]})).installer_args,
        ["/S", "/D=x"]
    );
    assert!(
        one(json!({"args": "not-an-array"}))
            .installer_args
            .is_empty()
    );
    assert!(one(json!({"args": ["/S", 5]})).installer_args.is_empty());
    // strip: a whole number that fits.
    assert_eq!(one(json!({"strip": 0})).strip, Some(0));
    assert_eq!(one(json!({"strip": 3})).strip, Some(3));
    for odd in [json!(-1), json!(1.5), json!("2"), json!(4_294_967_296_u64)] {
        assert_eq!(one(json!({"strip": odd.clone()})).strip, None, "{odd}");
    }
    // Every kind of the closed set, and only those.
    for (text, kind) in [
        ("msi", InstallerKind::Msi),
        ("nsis", InstallerKind::Nsis),
        ("inno", InstallerKind::Inno),
        ("pkg", InstallerKind::Pkg),
        ("deb", InstallerKind::Deb),
        ("rpm", InstallerKind::Rpm),
    ] {
        assert_eq!(one(json!({"kind": text})).installer_kind, Some(kind));
    }
}

#[test]
fn unknown_fields_are_kept_and_molts_own_names_are_not_doubled() {
    let p = preview(json!({"repos": [{
        "owner": "o", "repo": "r", "type": "installer",
        "x-a": 1, "x-b": [true], "dir": "stray", "paused": true, "skipVersion": "v1",
        "installerKind": "msi", "installerArgs": ["/x"], "strip": 2
    }]}));
    let app = the_app(&p);
    assert_eq!(
        app.extra.keys().map(String::as_str).collect::<Vec<_>>(),
        ["x-a", "x-b"]
    );
    assert!(!app.paused && app.skip_version.is_none() && app.dir.is_none() && app.strip.is_none());
    // So the saved entry has each key once.
    let text = serde_json::to_string(app).unwrap();
    assert_eq!(
        text.matches("\"paused\"").count() + text.matches("\"dir\"").count(),
        0,
        "{text}"
    );
}

#[test]
fn a_pin_that_repeats_the_derived_folder_is_dropped() {
    let cfg = |pin: &str, category: Option<&str>, owner_root: &str| {
        let mut app =
            json!({"owner": "o", "repo": "tool", "type": "portable", "install": {"dir": pin}});
        if let Some(c) = category {
            app["category"] = json!(c);
        }
        preview(json!({"portableRoot": owner_root,
            "categories": [{"name": "Games", "dir": "D:\\Games"}], "repos": [app]}))
    };
    // The derived folder, written however git-updater wrote it.
    for pin in [
        "D:\\Games\\tool",
        "D:/Games/tool",
        "D:/Games/tool/",
        "D:\\Games/tool",
    ] {
        assert_eq!(
            the_app(&cfg(pin, Some("Games"), "C:/Apps")).dir,
            None,
            "{pin}"
        );
    }
    assert_eq!(
        the_app(&cfg("C:/Apps/tool", None, "C:/Apps")).dir,
        None,
        "the root's own default"
    );
    assert_eq!(
        the_app(&cfg("C:/Apps/tool", None, "C:/Apps/")).dir,
        None,
        "trailing slash on the root"
    );
    // A real choice stays: another folder, another app folder name, or a case difference.
    for (pin, cat) in [
        ("E:/Other/tool", Some("Games")),
        ("D:/Games/other", Some("Games")),
        ("d:/games/tool", Some("Games")),
        ("C:/Apps/tool", Some("Games")),
    ] {
        assert_eq!(
            the_app(&cfg(pin, cat, "C:/Apps")).dir.as_deref(),
            Some(pin),
            "{pin}"
        );
    }
    // With no folder to derive, nothing is "the default".
    let p = preview(
        json!({"repos": [{"owner": "o", "repo": "tool", "type": "portable", "install": {"dir": "C:/Apps/tool"}}]}),
    );
    assert_eq!(the_app(&p).dir.as_deref(), Some("C:/Apps/tool"));
}

#[test]
fn a_portable_app_with_no_folder_is_imported_not_skipped() {
    // git-updater only demands a folder at check/update time, and Molt shows the banner
    // (B5), so the entry is kept. Reported: validateConfig threw here.
    let p = preview(json!({"repos": [{"owner": "o", "repo": "r", "type": "portable"}]}));
    let app = the_app(&p);
    assert_eq!(config::effective_dir(&Config::default(), app), None);
    assert!(p.skipped.is_empty());
}

// ---- state.json --------------------------------------------------------------------------

fn with_state(state: Value, repos: Value) -> ImportPreview {
    map(
        &raw(
            json!({"portableRoot": "/home/example/Apps", "repos": repos}),
            state,
        ),
        &Config::default(),
    )
}

#[test]
fn portable_apps_bring_their_installed_version_and_tag() {
    let p = with_state(
        json!({"acme/widget#portable": {
            "repo": "acme/widget", "type": "portable", "tag": "v2.4.1", "version": "2.4.1",
            "assetName": "widget-2.4.1.zip", "installedAt": "2026-11-02T09:14:07.512Z",
            "files": ["widget", "lang/en.json", 7], "x-extra": true}}),
        json!([{"owner": "acme", "repo": "widget", "type": "portable"}]),
    );
    assert_eq!(
        p.apps[0].installed,
        Some(InstalledRecord {
            tag: "v2.4.1".into(),
            version: "2.4.1".into(),
            asset_name: Some("widget-2.4.1.zip".into()),
            installed_at: Some(Timestamp(1_793_610_847_512)),
            files: vec!["widget".into(), "lang/en.json".into()],
            extra: serde_json::from_value(json!({"x-extra": true})).unwrap(),
        })
    );
}

#[test]
fn state_is_matched_ignoring_case_and_by_exact_key_first() {
    // D8-F9: the config says Acme/Widget, the state was written as acme/widget.
    let p = with_state(
        json!({"acme/widget#portable": {"tag": "v1.0.0"}}),
        json!([{"owner": "Acme", "repo": "Widget", "type": "portable"}]),
    );
    assert_eq!(p.apps[0].installed.as_ref().unwrap().tag, "v1.0.0");
    // Both spellings in the state: the exact one wins.
    let p = with_state(
        json!({"acme/widget#portable": {"tag": "v1.0.0"}, "Acme/Widget#portable": {"tag": "v2.0.0"}}),
        json!([{"owner": "Acme", "repo": "Widget", "type": "portable"}]),
    );
    assert_eq!(p.apps[0].installed.as_ref().unwrap().tag, "v2.0.0");
    // The type is part of the key.
    let p = with_state(
        json!({"acme/widget#installer": {"tag": "v9.0.0"}}),
        json!([{"owner": "acme", "repo": "widget", "type": "portable"}]),
    );
    assert_eq!(p.apps[0].installed, None);
}

#[test]
fn either_tag_or_version_is_enough_and_junk_is_nothing() {
    let rec = |state: Value| {
        with_state(
            json!({"acme/w#portable": state}),
            json!([{"owner": "acme", "repo": "w", "type": "portable"}]),
        )
        .apps[0]
            .installed
            .clone()
    };
    let tag_only = rec(json!({"tag": "release/v3.1"})).unwrap();
    assert_eq!(
        (tag_only.tag.as_str(), tag_only.version.as_str()),
        ("release/v3.1", "3.1")
    );
    let version_only = rec(json!({"version": "3.1"})).unwrap();
    assert_eq!(
        (version_only.tag.as_str(), version_only.version.as_str()),
        ("3.1", "3.1")
    );
    for junk in [
        json!(null),
        json!("v1"),
        json!([1]),
        json!({}),
        json!({"assetName": "x.zip"}),
        json!({"tag": "", "version": ""}),
        json!({"tag": 5}),
    ] {
        assert_eq!(rec(junk.clone()), None, "{junk}");
    }
    // installedAt: unreadable is no time, not a failure.
    assert_eq!(
        rec(json!({"tag": "v1", "installedAt": "yesterday"}))
            .unwrap()
            .installed_at,
        None
    );
    assert_eq!(
        rec(json!({"tag": "v1", "installedAt": 1_700_000_000_000_u64}))
            .unwrap()
            .installed_at,
        None
    );
    assert_eq!(
        rec(json!({"tag": "v1", "files": "nope"})).unwrap().files,
        Vec::<String>::new()
    );
}

#[test]
fn installers_carry_no_install_record() {
    // Their version comes from the OS inventory, not from state.json.
    let p = with_state(
        json!({"acme/w#installer": {"tag": "v1.0.0", "version": "1.0.0"}}),
        json!([{"owner": "acme", "repo": "w", "type": "installer"}]),
    );
    assert_eq!(p.apps[0].installed, None);
}

// ---- merging into what Molt already has --------------------------------------------------

fn molt_with(
    apps: &[(&str, &str, AppType)],
    categories: &[(&str, &str)],
    root: Option<&str>,
) -> Config {
    Config {
        portable_root: root.map(str::to_owned),
        categories: categories
            .iter()
            .map(|(n, d)| Category {
                name: (*n).into(),
                dir: (*d).into(),
                extra: Default::default(),
            })
            .collect(),
        apps: apps
            .iter()
            .map(|(o, r, t)| AppDef::new(RepoRef::new(*o, *r), *t))
            .collect(),
        ..Config::default()
    }
}

fn source_json() -> Value {
    json!({
        "portableRoot": "C:/Apps", "checkOnOpen": true, "selfUpdatePrerelease": true,
        "categories": [{"name": "Games", "dir": "D:/Games"}, {"name": "Dev", "dir": "D:/Dev"}],
        "repos": [
            {"owner": "acme", "repo": "alpha", "type": "portable", "category": "Games"},
            {"owner": "acme", "repo": "beta", "type": "installer"},
            {"owner": "acme", "repo": "gamma", "type": "portable", "category": "Dev"},
        ]
    })
}

#[test]
fn a_rerun_merges_by_key_ignoring_case() {
    let existing = molt_with(
        &[
            ("ACME", "Alpha", AppType::Portable),
            ("acme", "beta", AppType::Portable),
        ],
        &[],
        None,
    );
    let raw = raw(source_json(), json!({"acme/alpha#portable": {"tag": "v1"}}));
    let p = map(&raw, &existing);
    let present: Vec<_> = p.apps.iter().map(|a| a.already_present).collect();
    // alpha matches ACME/Alpha#portable; beta is installer here and portable there.
    assert_eq!(present, [true, false, false]);

    let mut cfg = existing.clone();
    let mut state = StateFile::default();
    let report = apply(&p, &mut cfg, &mut state);
    assert_eq!(
        (
            report.apps_added,
            report.apps_already_present,
            report.categories_added,
            report.skipped
        ),
        (2, 1, 2, 0)
    );
    assert_eq!(cfg.apps.len(), 4);
    assert_eq!(
        cfg.apps[0], existing.apps[0],
        "an app already in Molt is untouched"
    );
    assert!(
        state.apps.is_empty(),
        "and so is its state: alpha's record was not taken"
    );

    // Importing the same thing again adds nothing.
    let again = map(&raw, &cfg);
    assert!(again.apps.iter().all(|a| a.already_present));
    let before = (cfg.clone(), state.clone());
    let report = apply(&again, &mut cfg, &mut state);
    assert_eq!(
        (
            report.apps_added,
            report.apps_already_present,
            report.categories_added
        ),
        (0, 3, 0)
    );
    assert_eq!((cfg, state), before);
}

#[test]
fn apply_checks_the_config_it_is_given_not_the_flag_in_the_preview() {
    // The preview was made, then the user added alpha by hand before pressing Import.
    let p = map(&raw(source_json(), json!({})), &Config::default());
    assert!(!p.apps[0].already_present);
    let mut cfg = molt_with(&[("acme", "alpha", AppType::Portable)], &[], None);
    let report = apply(&p, &mut cfg, &mut StateFile::default());
    assert_eq!((report.apps_added, report.apps_already_present), (2, 1));
    assert_eq!(cfg.apps.iter().filter(|a| a.repo == "alpha").count(), 1);
}

#[test]
fn a_category_molt_has_keeps_molts_folder() {
    let existing = molt_with(
        &[],
        &[("GAMES", "E:/Molt/Games"), ("Dev", "D:/Dev/")],
        Some("E:/Molt"),
    );
    let p = map(&raw(source_json(), json!({})), &existing);
    // Games differs; Dev is the same folder up to a trailing slash.
    assert_eq!(p.category_conflicts.len(), 1);
    let c = &p.category_conflicts[0];
    assert_eq!(
        (
            c.name.as_str(),
            c.molt_dir.as_str(),
            c.git_updater_dir.as_str()
        ),
        ("GAMES", "E:/Molt/Games", "D:/Games")
    );
    let root = p.portable_root_conflict.as_ref().unwrap();
    assert_eq!(
        (root.molt.as_str(), root.git_updater.as_str()),
        ("E:/Molt", "C:/Apps")
    );

    let mut cfg = existing.clone();
    let report = apply(&p, &mut cfg, &mut StateFile::default());
    assert_eq!(report.categories_added, 0);
    assert_eq!(
        cfg.categories, existing.categories,
        "Molt's names and folders win"
    );
    assert_eq!(cfg.portable_root.as_deref(), Some("E:/Molt"));

    // New categories go at the end, in the source's order; an unset root is taken.
    let existing = molt_with(&[], &[("Media", "E:/Media")], None);
    let p = map(&raw(source_json(), json!({})), &existing);
    assert!(p.category_conflicts.is_empty() && p.portable_root_conflict.is_none());
    let mut cfg = existing;
    let report = apply(&p, &mut cfg, &mut StateFile::default());
    assert_eq!(report.categories_added, 2);
    let names: Vec<_> = cfg.categories.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Media", "Games", "Dev"]);
    assert_eq!(cfg.portable_root.as_deref(), Some("C:/Apps"));
    config::validate(&cfg).unwrap();
}

#[test]
fn an_imported_app_keeps_its_folder_when_molt_has_another_root_or_category_folder() {
    // Molt already has a root and a Games folder; git-updater's differ. The imported
    // install records say "installed", so each app must still resolve to the folder it
    // is really in, or the next update installs elsewhere and orphans the user's files.
    let existing = molt_with(
        &[],
        &[("GAMES", "E:/Molt/Games"), ("Dev", "D:/Dev/")],
        Some("E:/Molt"),
    );
    let source = json!({
        "portableRoot": "C:/Apps",
        "categories": [{"name": "Games", "dir": "D:/Games"}, {"name": "Dev", "dir": "D:/Dev"}],
        "repos": [
            {"owner": "acme", "repo": "alpha", "type": "portable", "category": "Games"},
            {"owner": "acme", "repo": "gamma", "type": "portable", "category": "Dev"},
            {"owner": "acme", "repo": "delta", "type": "portable"},
            {"owner": "acme", "repo": "pinned", "type": "portable", "category": "Games",
             "install": {"dir": "F:/Elsewhere/pinned"}},
            {"owner": "acme", "repo": "beta", "type": "installer"},
        ]
    });
    let state = json!({
        "acme/alpha#portable": {"tag": "v1", "version": "1"},
        "acme/delta#portable": {"tag": "v1", "version": "1"},
    });
    let p = map(&raw(source, state), &existing);
    let dirs: Vec<_> = p
        .apps
        .iter()
        .map(|a| a.source_dir.as_deref().map(|d| d.to_str().unwrap()))
        .collect();
    assert_eq!(
        dirs,
        [
            Some("D:/Games/alpha"),
            Some("D:/Dev/gamma"),
            Some("C:/Apps/delta"),
            Some("F:/Elsewhere/pinned"),
            None,
        ]
    );

    let mut cfg = existing.clone();
    let mut state = StateFile::default();
    apply(&p, &mut cfg, &mut state);
    let dir_of = |repo: &str| {
        let app = cfg.apps.iter().find(|a| a.repo == repo).unwrap();
        config::effective_dir(&cfg, app)
    };
    // Molt's folders differ, so these two are pinned to where the apps really are.
    assert_eq!(dir_of("alpha").as_deref(), Some("D:/Games/alpha"));
    assert_eq!(dir_of("delta").as_deref(), Some("C:/Apps/delta"));
    // The same folder either way: no pin, so the app still follows its category.
    assert_eq!(dir_of("gamma").as_deref(), Some("D:/Dev/gamma"));
    assert_eq!(
        cfg.apps.iter().find(|a| a.repo == "gamma").unwrap().dir,
        None
    );
    assert_eq!(dir_of("pinned").as_deref(), Some("F:/Elsewhere/pinned"));
    // An installer has no folder to keep.
    assert_eq!(
        cfg.apps.iter().find(|a| a.repo == "beta").unwrap().dir,
        None
    );
    assert!(state.apps.contains_key(&AppKey::new(
        RepoRef::new("acme", "alpha"),
        AppType::Portable
    )));
    config::validate(&cfg).unwrap();

    // When Molt has nothing of its own, nothing needs pinning.
    let mut fresh = Config::default();
    apply(
        &map(&raw(source_json(), json!({})), &Config::default()),
        &mut fresh,
        &mut StateFile::default(),
    );
    assert!(fresh.apps.iter().all(|a| a.dir.is_none()));
}

#[test]
fn preferences_are_only_switched_on_and_only_on_a_first_import() {
    let p = map(&raw(source_json(), json!({})), &Config::default());
    let mut fresh = Config::default();
    apply(&p, &mut fresh, &mut StateFile::default());
    assert!(fresh.check_on_open && fresh.self_update_prerelease);

    // Molt already tracks apps: its settings are left alone.
    let mut later = molt_with(&[("x", "y", AppType::Installer)], &[], None);
    apply(&p, &mut later, &mut StateFile::default());
    assert!(!later.check_on_open && !later.self_update_prerelease);

    // A first import never switches a setting off.
    let off = map(
        &raw(json!({"checkOnOpen": false, "repos": []}), json!({})),
        &Config::default(),
    );
    let mut chosen = Config {
        check_on_open: true,
        ..Config::default()
    };
    apply(&off, &mut chosen, &mut StateFile::default());
    assert!(chosen.check_on_open);
}

#[test]
fn the_state_a_new_app_arrives_with_is_stored_unless_molt_has_one() {
    let state_json = json!({"acme/alpha#portable": {"tag": "v1.0.0", "version": "1.0.0"}});
    let p = map(&raw(source_json(), state_json), &Config::default());
    let mut state = StateFile::default();
    apply(&p, &mut Config::default(), &mut state);
    let key: AppKey = "acme/alpha#portable".parse().unwrap();
    assert_eq!(state.apps[&key].tag, "v1.0.0");

    let mut state = StateFile::default();
    let newer = InstalledRecord {
        tag: "v9".into(),
        version: "9".into(),
        asset_name: None,
        installed_at: None,
        files: vec![],
        extra: Default::default(),
    };
    state.apps.insert(key.clone(), newer.clone());
    apply(&p, &mut Config::default(), &mut state);
    assert_eq!(state.apps[&key], newer, "Molt's own record wins");
}

#[test]
fn tokens_are_noticed_not_carried() {
    let mut r = raw(source_json(), json!({}));
    assert!(!map(&r, &Config::default()).token_reentry_needed);
    r.token_file_present = true;
    assert!(map(&r, &Config::default()).token_reentry_needed);
}

#[test]
fn the_preview_survives_json() {
    let p = map(
        &raw(source_json(), json!({"acme/alpha#portable": {"tag": "v1"}})),
        &Config::default(),
    );
    let text = serde_json::to_string(&p).unwrap();
    assert_eq!(serde_json::from_str::<ImportPreview>(&text).unwrap(), p);
    // Fields added after O1 are optional on the way in.
    let mut v: Value = serde_json::from_str(&text).unwrap();
    for k in [
        "clearedPatterns",
        "categoryConflicts",
        "portableRootConflict",
        "tokenReentryNeeded",
    ] {
        v.as_object_mut().unwrap().remove(k);
    }
    assert!(serde_json::from_value::<ImportPreview>(v).is_ok());
}

// ---- the realistic sample ----------------------------------------------------------------

#[test]
fn the_realistic_sample_imports_cleanly() {
    let dir = data_dir().join("sample");
    let source = molt_import::source_from_file(dir.join("config.json"));
    let raw = molt_import::read_source(&source).unwrap();
    let p = map(&raw, &Config::default());

    // 28 entries: 23 import and 5 are skipped.
    assert_eq!(p.apps.len() + p.skipped.len(), 28);
    assert_eq!(p.apps.len(), 23);
    let skips: Vec<_> = p
        .skipped
        .iter()
        .map(|s| (s.at.as_str(), kind_name(&s.reason)))
        .collect();
    assert_eq!(
        skips,
        [
            ("repos[17]", "badInstallerKind"),
            ("repos[18]", "unknownCategory"),
            ("repos[19]", "duplicate"),
            ("repos[20]", "badType"),
            ("repos[24]", "notAnObject"),
        ]
        .map(|(a, k)| (a, k))
    );
    assert_eq!(p.skipped[2].label.as_deref(), Some("LumenWorks/QuillNote"));

    // The one bad pattern is cleared and its app imported on auto-pick.
    assert_eq!(p.cleared_patterns.len(), 1);
    assert_eq!(
        p.cleared_patterns[0].label.as_deref(),
        Some("pixelhaus/palette-pop")
    );
    let palette = p.apps.iter().find(|a| a.def.repo == "palette-pop").unwrap();
    assert!(palette.def.asset.is_none());

    // Categories keep git-updater's order and spelling.
    let cats: Vec<_> = p
        .categories
        .iter()
        .map(|c| (c.name.as_str(), c.dir.as_str()))
        .collect();
    assert_eq!(
        cats,
        [
            ("Games", "D:\\Games"),
            ("Media", "D:/Media/"),
            ("Dev", "C:/PortableApps/Dev")
        ]
    );
    assert_eq!(p.portable_root.as_deref(), Some("C:/PortableApps"));
    assert!(p.check_on_open && !p.self_update_prerelease && p.token_reentry_needed);
    assert!(p.category_conflicts.is_empty() && p.portable_root_conflict.is_none());

    // Portable versions: 12 records are usable (installer records and a junk one are not).
    let with_version: Vec<_> = p
        .apps
        .iter()
        .filter(|a| a.installed.is_some())
        .map(|a| a.def.repo.as_str())
        .collect();
    assert_eq!(with_version.len(), 12, "{with_version:?}");
    assert!(
        p.apps
            .iter()
            .filter(|a| a.def.app_type == AppType::Installer)
            .all(|a| a.installed.is_none())
    );
    let find = |repo: &str, t: AppType| {
        p.apps
            .iter()
            .find(|a| a.def.repo == repo && a.def.app_type == t)
            .unwrap()
    };
    let ripple = find("ripplebar", AppType::Portable);
    assert!(ripple.def.prerelease);
    let rec = ripple.installed.as_ref().unwrap();
    assert_eq!(
        (rec.tag.as_str(), rec.version.as_str()),
        ("v0.9.0-beta.2", "0.9.0-beta.2")
    );
    assert_eq!(rec.installed_at, Some(Timestamp(1_795_197_764_001)));
    assert_eq!(
        find("quillnote", AppType::Portable)
            .installed
            .as_ref()
            .unwrap()
            .files
            .len(),
        3
    );
    assert_eq!(
        find("hushdrop", AppType::Portable)
            .installed
            .as_ref()
            .unwrap()
            .tag,
        "v0.5.0",
        "found despite the case"
    );
    assert!(
        find("stackwatch", AppType::Portable).installed.is_none(),
        "its record says nothing usable"
    );
    assert!(
        find("lightbox-lite", AppType::Portable).installed.is_none(),
        "no record"
    );
    // The same repo as both types stays two apps, and only the portable one has a record.
    assert!(find("gearbox", AppType::Portable).installed.is_some());
    assert!(find("gearbox", AppType::Installer).installed.is_none());

    // Mapping details.
    assert_eq!(
        find("glowtone", AppType::Portable).def.dir,
        None,
        "a pin that repeats the category folder"
    );
    assert_eq!(
        find("lightbox-lite", AppType::Portable).def.dir,
        None,
        "even with a trailing slash"
    );
    assert_eq!(
        find("loglantern", AppType::Portable).def.dir.as_deref(),
        Some("D:\\Tools\\loglantern")
    );
    let quest = &find("cobblestone-quest", AppType::Portable).def;
    assert_eq!(
        (quest.dir.as_deref(), quest.strip),
        (Some("E:/Archive/cobblestone"), Some(1))
    );
    let gearbox = &find("gearbox", AppType::Installer).def;
    assert_eq!(gearbox.installer_kind, Some(InstallerKind::Inno));
    assert_eq!(gearbox.installer_args, ["/VERYSILENT", "/NORESTART"]);
    assert_eq!(gearbox.detect.as_deref(), Some("Gearbox Studio"));
    let vault = &find("vaultkeeper", AppType::Installer).def;
    assert_eq!(
        (
            vault.tag_prefix.as_deref(),
            vault.asset.as_ref().map(|a| a.0.as_str())
        ),
        (Some("desktop-v"), Some("*-setup.exe"))
    );
    assert_eq!(
        find("nodepad", AppType::Portable).def.extra["x-notes"],
        "tracked since the beta"
    );
    assert_eq!(find("mothership", AppType::Installer).def.extra.len(), 2);

    // Applied to an empty Molt: all 23 apps, 3 categories, and a config that validates.
    let mut cfg = Config::default();
    let mut state = StateFile::default();
    let report = apply(&p, &mut cfg, &mut state);
    assert_eq!(
        (
            report.apps_added,
            report.apps_already_present,
            report.categories_added,
            report.skipped
        ),
        (23, 0, 3, 5)
    );
    assert_eq!(state.apps.len(), 12);
    config::validate(&cfg).unwrap();
    assert_eq!(
        cfg.apps
            .iter()
            .map(|a| a.repo.as_str())
            .take(4)
            .collect::<Vec<_>>(),
        ["quillnote", "ripplebar", "mosaic-viewer", "glowtone"],
        "list order is display order"
    );
    let text = serde_json::to_string_pretty(&cfg).unwrap();
    assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), cfg);
    let state_text = serde_json::to_string_pretty(&state).unwrap();
    assert_eq!(
        serde_json::from_str::<StateFile>(&state_text).unwrap(),
        state
    );
}

// ---- git-updater's own validateConfig / validateCategories cases -------------------------

fn fixture_cases(name: &str, expected: usize) -> Vec<Value> {
    let rel = format!("config/{name}.json");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let index = read_json(&fixtures.join("index.json"));
    let entry = index["fixtures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == rel.as_str())
        .unwrap_or_else(|| panic!("{rel} is not in index.json"));
    let in_index = entry["cases"].as_u64().unwrap() as usize;
    let cases = read_json(&fixtures.join(&rel))["cases"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(cases.len(), in_index, "{rel}: file vs index.json");
    assert_eq!(in_index, expected, "{rel}: index.json vs this test");
    cases
}

/// What the importer must do with one fixture case, judged from git-updater's recorded
/// result: where JavaScript refused the config, the importer skips (or clears) exactly
/// that, and where it accepted it the importer imports everything except what D8 turns
/// away. Returns how many entries were checked.
fn check_fixture_case(label: &str, case: &Value) {
    let config = &case["input"]["config"];
    let message = case["error"]["message"].as_str();

    // Whole-file errors: the file is not a git-updater config (D8-F11).
    if message.is_some_and(|m| m.starts_with("config: ")) {
        assert!(
            matches!(
                check_config(config),
                Err(molt_import::ReadError::NotAConfig { .. })
            ),
            "{label}"
        );
        return;
    }
    check_config(config).unwrap_or_else(|e| panic!("{label}: {e:?}"));
    let p = preview(config.clone());
    let repos = config["repos"].as_array().unwrap();
    let skip_at = |at: &str| p.skipped.iter().find(|s| s.at == at).map(|s| &s.reason);

    let Some(message) = message else {
        // JavaScript accepted it. D8 adds three refusals: numeric owner/repo, a
        // whitespace-only tagPrefix (F2), and a repeat of an earlier entry (F2).
        let mut seen = BTreeSet::new();
        let mut want_skips = 0;
        for (i, r) in repos.iter().enumerate() {
            let at = format!("repos[{i}]");
            let numeric = ["owner", "repo"].iter().any(|k| r[k].is_number());
            let blank_prefix = r["tagPrefix"].as_str().is_some_and(|t| t.trim().is_empty());
            if numeric {
                assert!(
                    matches!(skip_at(&at), Some(SkipReason::WrongFieldType { .. })),
                    "{label}: {at} numeric owner/repo (D8-F2)"
                );
            } else if blank_prefix {
                assert_eq!(
                    skip_at(&at),
                    Some(&SkipReason::EmptyTagPrefix),
                    "{label}: {at} (D8-F2)"
                );
            } else if !seen
                .insert(format!("{}/{}#{}", r["owner"], r["repo"], r["type"]).to_lowercase())
            {
                assert!(
                    matches!(skip_at(&at), Some(SkipReason::Duplicate { .. })),
                    "{label}: {at} duplicate (D8-F2)"
                );
            } else {
                assert_eq!(
                    skip_at(&at),
                    None,
                    "{label}: {at} was accepted by git-updater"
                );
                continue;
            }
            want_skips += 1;
        }
        assert_eq!(p.skipped.len(), want_skips, "{label}: {:?}", p.skipped);
        assert_eq!(p.apps.len() + want_skips, repos.len(), "{label}");
        assert!(p.cleared_patterns.is_empty(), "{label}");
        return;
    };

    // JavaScript refused it: the importer skips or clears the entry it named.
    if let Some(rest) = message.strip_prefix("repos[") {
        let (n, text) = rest.split_once("]: ").unwrap();
        let at = format!("repos[{n}]");
        let entry = &repos[n.parse::<usize>().unwrap()];
        let reason = skip_at(&at);
        match text {
            t if t.starts_with("\"type\" must be") => assert!(
                matches!(reason, Some(SkipReason::BadType { .. })),
                "{label}: {reason:?}"
            ),
            t if t.starts_with("\"owner\" and \"repo\"") => {
                assert_eq!(reason, Some(&SkipReason::MissingOwnerOrRepo), "{label}")
            }
            t if t.starts_with("category ") => match &entry["category"] {
                // D8-F11: a number is not a string.
                Value::String(name) => assert_eq!(
                    reason,
                    Some(&SkipReason::UnknownCategory { name: name.clone() }),
                    "{label}"
                ),
                _ => assert!(
                    matches!(reason, Some(SkipReason::WrongFieldType { field }) if field == "category"),
                    "{label}: {reason:?} (D8-F11)"
                ),
            },
            t if t.starts_with("\"tagPrefix\" must be") => match &entry["tagPrefix"] {
                Value::String(_) => {
                    assert_eq!(reason, Some(&SkipReason::EmptyTagPrefix), "{label}")
                }
                _ => assert!(
                    matches!(reason, Some(SkipReason::WrongFieldType { field }) if field == "tagPrefix"),
                    "{label}: {reason:?} (D8-F11)"
                ),
            },
            t if t.starts_with("\"asset\" is not a valid pattern") => match &entry["asset"] {
                // D8-F12: cleared, and the app is imported.
                Value::String(pattern) => {
                    assert_eq!(reason, None, "{label}: cleared, not skipped");
                    let cleared = p
                        .cleared_patterns
                        .iter()
                        .find(|c| c.at == at)
                        .unwrap_or_else(|| panic!("{label}: not cleared"));
                    assert_eq!(&cleared.pattern, pattern, "{label}");
                    assert!(p.apps.iter().any(|a| a.def.asset.is_none()), "{label}");
                }
                _ => assert!(
                    matches!(reason, Some(SkipReason::WrongFieldType { field }) if field == "asset"),
                    "{label}: {reason:?} (D8-F11)"
                ),
            },
            t if t.starts_with("install.kind must be") => assert!(
                matches!(reason, Some(SkipReason::BadInstallerKind { .. })),
                "{label}: {reason:?}"
            ),
            // git-updater needs a folder only at check/update time; the importer keeps
            // the app and Molt's banner (B5) asks for one. Not a D8 row: reported.
            t if t.starts_with("portable requires install.dir") => {
                assert_eq!(reason, None, "{label}");
                assert!(
                    p.apps.len() == repos.len() && p.skipped.is_empty(),
                    "{label}"
                );
            }
            other => panic!("{label}: unhandled git-updater message {other:?}"),
        }
        return;
    }
    if message.starts_with("Cannot read properties of null") {
        // D8-F1: the TypeError is a skipped null entry.
        let i = repos.iter().position(Value::is_null).unwrap();
        assert_eq!(
            skip_at(&format!("repos[{i}]")),
            Some(&SkipReason::NotAnObject),
            "{label}"
        );
        return;
    }
    // A category error. git-updater stops at the first; the importer skips that category
    // and carries on.
    let bad_category = |detail: &str| {
        p.skipped.iter().any(|s| {
            s.at.starts_with("categories[")
                && matches!(&s.reason, SkipReason::BadCategory { detail: d } if d == detail)
        })
    };
    if message.contains("\"name\" is required") {
        assert!(bad_category("it has no name"), "{label}: {:?}", p.skipped);
    } else if message.contains("needs a folder") {
        assert!(bad_category("it has no folder"), "{label}: {:?}", p.skipped);
    } else if message.contains("is defined twice") {
        assert!(
            bad_category("it is defined twice"),
            "{label}: {:?}",
            p.skipped
        );
    } else {
        panic!("{label}: unhandled git-updater message {message:?}");
    }
}

#[test]
fn git_updaters_validate_config_cases_through_the_importer() {
    let cases = fixture_cases("validateConfig", 85);
    let mut ran = 0;
    for case in &cases {
        check_fixture_case(
            &format!("validateConfig: {}", case["name"].as_str().unwrap_or("?")),
            case,
        );
        ran += 1;
    }
    assert_eq!(ran, 85);
}

#[test]
fn git_updaters_validate_categories_cases_through_the_importer() {
    let cases = fixture_cases("validateCategories", 22);
    let mut ran = 0;
    for case in &cases {
        check_fixture_case(
            &format!(
                "validateCategories: {}",
                case["name"].as_str().unwrap_or("?")
            ),
            case,
        );
        ran += 1;
    }
    assert_eq!(ran, 22);
}

#[test]
fn parse_raw_builds_the_same_source_as_reading_files() {
    let source = ImportSource {
        config_file: "c.json".into(),
        state_file: None,
    };
    let from_text = parse_raw(
        source,
        &fs::read_to_string(data_dir().join("sample/config.json")).unwrap(),
        None,
        true,
    )
    .unwrap();
    assert_eq!(from_text.config["repos"].as_array().unwrap().len(), 28);
    assert_eq!(from_text.state, json!({}));
}
