//! Linux parsers against the golden fixtures (`fixtures/platform/linux/`).

mod common;

use common::*;
use molt_core::host::{Flavor, OsRelease};
use molt_platform::parse::{
    linux_clean_deb_version, linux_desktop_exec, linux_dpkg_query, linux_dpkg_status,
    linux_flatpak, linux_launch_target, linux_parse_exec, linux_pick_launch_path, linux_rpm,
    linux_snap, os_release, unix_ps,
};

const FIXTURES: [&str; 9] = [
    "platform/linux/cleanDebVersion.json",
    "platform/linux/osRelease.json",
    "platform/linux/parseDpkg.json",
    "platform/linux/parseExec.json",
    "platform/linux/parseFlatpak.json",
    "platform/linux/parsePs.json",
    "platform/linux/parseRpm.json",
    "platform/linux/parseSnap.json",
    "platform/linux/pickLaunchPath.json",
];

#[test]
fn every_linux_fixture_is_run() {
    // 23 + 19 + 6 + 20 + 6 + 4 + 6 + 8 + 15
    assert_eq!(assert_directory_covered("platform/linux/", &FIXTURES), 107);
}

/// The shared shape of the dpkg / rpm / flatpak / snap fixtures.
fn run_inventory(
    path: &str,
    parse: fn(&str) -> Vec<molt_core::inventory::InventoryRecord>,
    count: usize,
) {
    let mut rows = 0;
    let ran = run_cases(path, |name, case| {
        let got = parse(case["input"]["text"].as_str().expect("text"));
        assert_eq!(got, records(&case["output"]), "{name}");
        rows += got.len();
    });
    assert_eq!(ran, count);
    // Not vacuous: the cases together do produce records.
    assert!(rows > 0, "{path}: every case was empty");
}

#[test]
fn dpkg_query_fixtures() {
    run_inventory("platform/linux/parseDpkg.json", linux_dpkg_query, 6);
}

#[test]
fn rpm_fixtures() {
    run_inventory("platform/linux/parseRpm.json", linux_rpm, 6);
}

#[test]
fn flatpak_fixtures() {
    run_inventory("platform/linux/parseFlatpak.json", linux_flatpak, 6);
}

#[test]
fn snap_fixtures() {
    run_inventory("platform/linux/parseSnap.json", linux_snap, 8);
}

#[test]
fn ps_fixtures() {
    let ran = run_cases("platform/linux/parsePs.json", |name, case| {
        let got = unix_ps(case["input"]["text"].as_str().expect("text"));
        assert_eq!(got, processes(&case["output"]), "{name}");
    });
    assert_eq!(ran, 4);
}

#[test]
fn clean_deb_version_fixtures() {
    let ran = run_cases("platform/linux/cleanDebVersion.json", |name, case| {
        let got = linux_clean_deb_version(text_or_empty(&case["input"]["version"]));
        assert_eq!(Some(got.as_str()), case["output"].as_str(), "{name}");
    });
    assert_eq!(ran, 23);
}

#[test]
fn parse_exec_fixtures() {
    let ran = run_cases("platform/linux/parseExec.json", |name, case| {
        // `line` is absent or null in a few cases: `String(line || '')`.
        let got = linux_parse_exec(text_or_empty(&case["input"]["line"]));
        let want = case["output"].as_array().map(|_| strings(&case["output"]));
        assert_eq!(got, want, "{name}");
    });
    assert_eq!(ran, 20);
}

#[test]
fn pick_launch_path_fixtures() {
    let mut found = 0;
    let ran = run_cases("platform/linux/pickLaunchPath.json", |name, case| {
        let files = paths_or_empty(&case["input"]["files"]);
        let got = linux_pick_launch_path(&files, text_or_empty(&case["input"]["name"]));
        assert_eq!(got.as_deref(), case["output"].as_str(), "{name}");
        found += usize::from(got.is_some());
    });
    assert_eq!(ran, 15);
    assert!(found > 0 && found < ran, "the fixture has both outcomes");
}

#[test]
fn os_release_fixtures() {
    let mut some = 0;
    let ran = run_cases("platform/linux/osRelease.json", |name, case| {
        let platform = case["input"]["platform"].as_str().expect("platform");
        let text = case["input"]["text"].as_str();
        let want: Option<OsRelease> =
            serde_json::from_value(case["output"].clone()).expect("os release");
        // Reading the file only happens on Linux, and only when it exists: those are the
        // caller's (S10's). The parser itself is given the text.
        let reads_file = platform == "linux" && text.is_some();
        let got = if reads_file {
            os_release(text.unwrap())
        } else {
            None
        };
        assert_eq!(got, want, "{name}");
        if let (false, Some(text)) = (reads_file, text) {
            // The text of the non-Linux cases is a valid os-release: it is the platform that
            // makes git-updater answer null, not the parse.
            assert!(os_release(text).is_some(), "{name}");
        }
        some += usize::from(got.is_some());
    });
    assert_eq!(ran, 19);
    assert_eq!(some, 11);
}

// --- Molt's own input shapes: no git-updater fixtures ---------------------------------

const STATUS: &str = "\
Package: bash
Status: install ok installed
Priority: required
Version: 5.2.21-2ubuntu4
Description: GNU Bourne Again SHell
 Version: not a field
 Status: install ok installed

Package: removed
Status: deinstall ok config-files
Version: 1.0-1

Package: obs-studio
Status: install ok installed
Version: 32.2.2-1~noble1

Package: half
Status: install ok half-configured
Version: 3.0-1

Package: held
Status: hold ok installed
Version: 4.0-1

Package: firefox
Status: install ok installed
Version: 2:140.0-1
";

/// The status file lists the same packages, with the same versions, as dpkg-query's `ii`.
#[test]
fn dpkg_status_file_gives_what_dpkg_query_gives() {
    let from_file = linux_dpkg_status(STATUS);
    let query = "ii \tbash\t5.2.21-2ubuntu4\nrc \tremoved\t1.0-1\nii \tobs-studio\t32.2.2-1~noble1\n\
                 iU \thalf\t3.0-1\nhi \theld\t4.0-1\nii \tfirefox\t2:140.0-1\n";
    assert_eq!(from_file, linux_dpkg_query(query));
    let named: Vec<(&str, &str)> = from_file
        .iter()
        .map(|r| (r.name.as_str(), r.version.as_str()))
        .collect();
    assert_eq!(
        named,
        [
            ("bash", "5.2.21"),
            ("obs-studio", "32.2.2"),
            ("firefox", "140.0")
        ]
    );
    assert!(from_file.iter().all(|r| r.flavor == Some(Flavor::Deb)));
}

#[test]
fn dpkg_status_file_edge_cases() {
    assert!(linux_dpkg_status("").is_empty());
    // The last stanza has no trailing blank line, and CRLF is tolerated.
    let got = linux_dpkg_status("Package: a\r\nStatus: install ok installed\r\nVersion: 1.0\r\n");
    assert_eq!(got.len(), 1);
    // A stanza missing a field is not a record.
    assert!(linux_dpkg_status("Package: a\nStatus: install ok installed\n").is_empty());
    assert!(linux_dpkg_status("Package: a\nVersion: 1\n").is_empty());
    assert!(linux_dpkg_status("Status: install ok installed\nVersion: 1\n").is_empty());
}

#[test]
fn desktop_entry_exec_reads_only_the_desktop_entry_group() {
    let text = "[Desktop Action new-window]\nExec=app --new-window\n\n[Desktop Entry]\nName=App\nExec=app --flag %U\n\n[Desktop Action other]\nExec=app --other\n";
    assert_eq!(
        linux_desktop_exec(text),
        Some(vec!["app".to_owned(), "--flag".to_owned()])
    );
    // The group is found wherever it is, and CRLF files work.
    assert_eq!(
        linux_desktop_exec("[Desktop Entry]\r\nExec=\"/opt/my app/run\" %f\r\n"),
        Some(vec!["/opt/my app/run".to_owned()])
    );
    // No group at all: the whole text is searched.
    assert_eq!(
        linux_desktop_exec("Exec=plain\n"),
        Some(vec!["plain".to_owned()])
    );
    // A group with no Exec= has none, even if another group does.
    assert_eq!(
        linux_desktop_exec("[Desktop Entry]\nName=x\n[Other]\nExec=y\n"),
        None
    );
    // `Exec=` must start the line, and its case matters.
    assert_eq!(
        linux_desktop_exec("[Desktop Entry]\n Exec=x\nexec=y\nTryExec=z\n"),
        None
    );
    assert_eq!(linux_desktop_exec(""), None);
}

#[test]
fn launch_target_is_the_file_and_its_directory() {
    let files: Vec<String> = [
        "/usr/bin/obs",
        "/usr/share/applications/com.obsproject.Studio.desktop",
        "/usr/lib/libobs.so.0",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    let target = linux_launch_target(&files, "obs-studio").expect("a target");
    assert_eq!(
        target.path.as_deref(),
        Some("/usr/share/applications/com.obsproject.Studio.desktop")
    );
    assert_eq!(target.location.as_deref(), Some("/usr/share/applications"));
    assert_eq!(
        linux_launch_target(&["/usr/lib/libobs.so.0".to_owned()], "libobs"),
        None
    );
    assert_eq!(linux_launch_target(&[], "x"), None);
}

#[test]
fn os_release_only_reads_keys_at_the_start_of_a_line() {
    let got = os_release("ID_LIKE=debian\nOS_ID=wrong\nID=ubuntu\nVERSION_ID=\"24.04\"\n");
    assert_eq!(
        got,
        Some(OsRelease {
            id: "ubuntu".into(),
            version_id: "24.04".into()
        })
    );
    assert_eq!(os_release("ID=ubuntu\n"), None);
    assert_eq!(os_release("VERSION_ID=1\n"), None);
}

/// Every field code is removed, and only those (`%%` is left alone).
#[test]
fn every_desktop_field_code_is_removed() {
    for code in "fFuUdDnNickvm".chars() {
        let got = linux_parse_exec(&format!("app %{code} --x"));
        assert_eq!(
            got,
            Some(vec!["app".to_owned(), "--x".to_owned()]),
            "%{code}"
        );
    }
    assert_eq!(
        linux_parse_exec("app %z %"),
        Some(vec!["app".into(), "%z".into(), "%".into()])
    );
}

/// R1 gate: `split(/^\[/m)` starts a group after ANY JavaScript line terminator, so a file
/// with bare `\r` line ends still has its `[Desktop Entry]` group found.
/// git-updater's `readDesktopExec` logic on this text gives "right".
#[test]
fn desktop_groups_start_after_any_line_terminator() {
    let text = "[Other]\rExec=wrong\r[Desktop Entry]\rExec=right";
    assert_eq!(linux_desktop_exec(text), Some(vec!["right".to_owned()]));
}

/// R1 gate: `Exec=` words are split on JavaScript white space, not only spaces.
/// git-updater: `parseExec("foo\tbar　baz")` is `["foo","bar","baz"]`.
#[test]
fn exec_words_split_on_any_js_whitespace() {
    assert_eq!(
        linux_parse_exec("foo\tbar\u{3000}baz"),
        Some(vec!["foo".to_owned(), "bar".to_owned(), "baz".to_owned()])
    );
}
