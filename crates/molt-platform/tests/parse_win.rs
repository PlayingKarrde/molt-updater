//! Windows parsers against the golden fixtures (`fixtures/platform/win/`) and the
//! `winreg`-values path.

mod common;

use common::*;
use molt_core::host::Flavor;
use molt_core::inventory::InventoryRecord;
use molt_platform::parse::{
    RegistryValues, windows_clean_icon_path, windows_reg_query, windows_tasklist,
    windows_uninstall_entry,
};

const FIXTURES: [&str; 3] = [
    "platform/win/cleanIconPath.json",
    "platform/win/parseHive.json",
    "platform/win/parseTasklist.json",
];

#[test]
fn every_windows_fixture_is_run() {
    // 24 + 9 + 4, asserted against index.json rather than trusted.
    assert_eq!(assert_directory_covered("platform/win/", &FIXTURES), 37);
}

#[test]
fn parse_hive_fixtures() {
    let ran = run_cases("platform/win/parseHive.json", |name, case| {
        let got = windows_reg_query(case["input"]["text"].as_str().expect("text"));
        assert_eq!(got, records(&case["output"]), "{name}");
    });
    assert_eq!(ran, 9);
}

#[test]
fn clean_icon_path_fixtures() {
    let ran = run_cases("platform/win/cleanIconPath.json", |name, case| {
        let got = windows_clean_icon_path(text_or_empty(&case["input"]["value"]));
        assert_eq!(got.as_deref(), case["output"].as_str(), "{name}");
    });
    assert_eq!(ran, 24);
}

#[test]
fn tasklist_fixtures() {
    let ran = run_cases("platform/win/parseTasklist.json", |name, case| {
        let got = windows_tasklist(case["input"]["text"].as_str().expect("text"));
        assert_eq!(got, processes(&case["output"]), "{name}");
    });
    assert_eq!(ran, 4);
}

/// A tasklist row whose pid is not a number cannot be a `ProcessRecord`; it is dropped
/// rather than invented (git-updater kept the text).
#[test]
fn tasklist_drops_rows_without_a_numeric_pid() {
    let got = windows_tasklist(
        "\"a.exe\",\"x\",\"Console\"\r\n\"b.exe\",\"4294967296\"\r\n\"c.exe\",\"7\"\r\n",
    );
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].name.as_str(), got[0].pid), ("c.exe", 7));
}

/// JS `Number("0x1A")` is 26; Molt takes decimal pids only and drops the row. `tasklist`
/// never prints hex, so this is a documented narrowing, not a behaviour change in practice.
#[test]
fn tasklist_pid_is_decimal_only() {
    let got = windows_tasklist("\"a.exe\",\"0x1A\"\r\n\"b.exe\",\" 26 \"\r\n");
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].name.as_str(), got[0].pid), ("b.exe", 26));
}

// --- the winreg path ----------------------------------------------------------------

fn values(pairs: &[(&str, &str)]) -> RegistryValues {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn uninstall_entry_maps_values_to_a_record() {
    let rec = windows_uninstall_entry(&values(&[
        ("DisplayName", "ShareX"),
        ("DisplayVersion", "16.0.1"),
        ("DisplayIcon", "\"C:\\Program Files\\ShareX\\ShareX.exe\",0"),
        ("InstallLocation", "C:\\Program Files\\ShareX\\"),
        (
            "UninstallString",
            "\"C:\\Program Files\\ShareX\\unins000.exe\"",
        ),
        ("EstimatedSize", "8000"),
    ]))
    .expect("a record");
    assert_eq!(
        rec,
        InventoryRecord {
            name: "ShareX".into(),
            version: "16.0.1".into(),
            flavor: Some(Flavor::Exe),
            path: Some("C:\\Program Files\\ShareX\\ShareX.exe".into()),
            location: Some("C:\\Program Files\\ShareX".into()),
        }
    );
}

#[test]
fn uninstall_entry_flavor_follows_msiexec_in_any_case() {
    let msi = |uninstall: &str| {
        windows_uninstall_entry(&values(&[
            ("DisplayName", "A"),
            ("DisplayVersion", "1"),
            ("UninstallString", uninstall),
        ]))
        .and_then(|r| r.flavor)
    };
    assert_eq!(msi("MsiExec.exe /X{GUID}"), Some(Flavor::Msi));
    assert_eq!(
        msi("C:\\Windows\\System32\\MSIEXEC.EXE /I{GUID}"),
        Some(Flavor::Msi)
    );
    assert_eq!(
        msi("C:\\Program Files\\A\\uninstall.exe"),
        Some(Flavor::Exe)
    );
    assert_eq!(msi(""), Some(Flavor::Exe));
}

#[test]
fn uninstall_entry_needs_a_name_and_a_version() {
    assert_eq!(windows_uninstall_entry(&values(&[])), None);
    assert_eq!(
        windows_uninstall_entry(&values(&[("DisplayName", "A")])),
        None
    );
    assert_eq!(
        windows_uninstall_entry(&values(&[("DisplayVersion", "1")])),
        None
    );
    assert_eq!(
        windows_uninstall_entry(&values(&[("DisplayName", "  "), ("DisplayVersion", "1")])),
        None
    );
}

/// The uninstall icon is never a launch path, and neither is a non-exe.
#[test]
fn uninstall_entry_takes_only_a_real_exe_icon() {
    let path = |icon: &str| {
        windows_uninstall_entry(&values(&[
            ("DisplayName", "A"),
            ("DisplayVersion", "1"),
            ("DisplayIcon", icon),
        ]))
        .and_then(|r| r.path)
    };
    assert_eq!(path("C:\\A\\a.exe,0").as_deref(), Some("C:\\A\\a.exe"));
    assert_eq!(path("C:\\A\\APP.EXE").as_deref(), Some("C:\\A\\APP.EXE"));
    assert_eq!(path("C:\\A\\unins000.exe,0"), None);
    assert_eq!(path("C:\\A\\a.ico"), None);
    assert_eq!(path(""), None);
}

/// Splits `reg query` text into the per-key values a `winreg` read would give, using only
/// the shape of well-formed output. Test-side, deliberately naive.
fn naive_hive(text: &str) -> Vec<RegistryValues> {
    let mut keys: Vec<RegistryValues> = Vec::new();
    for line in text.lines() {
        if line.starts_with("HK") {
            keys.push(RegistryValues::new());
        } else if let Some(cur) = keys.last_mut() {
            let mut parts = line.trim().splitn(3, "    ");
            if let (Some(name), Some(ty), Some(value)) = (parts.next(), parts.next(), parts.next())
            {
                if ty.starts_with("REG_") {
                    cur.insert(name.to_owned(), value.trim().to_owned());
                }
            }
        }
    }
    keys
}

/// S9 acceptance: the `winreg` path and the `reg query` path give the same inventory.
#[test]
fn winreg_values_and_reg_query_text_agree_on_real_hives() {
    let fixture = read_json("platform/win/parseHive.json");
    let mut compared = 0;
    for case in fixture["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        if !["corpus: hklm-typical", "corpus: hklm-wow6432-and-hkcu"].contains(&name) {
            continue;
        }
        let text = case["input"]["text"].as_str().unwrap();
        let from_values: Vec<InventoryRecord> = naive_hive(text)
            .iter()
            .filter_map(windows_uninstall_entry)
            .collect();
        assert_eq!(from_values, windows_reg_query(text), "{name}");
        assert!(!from_values.is_empty(), "{name}: compared nothing");
        compared += from_values.len();
    }
    assert_eq!(compared, 3 + 4);
}
