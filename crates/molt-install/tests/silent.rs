//! `install_silent` and the exit-code mapping (git-updater `installInstaller`). Nothing is
//! executed: the fake platform records the argv it was asked to run and answers with the exit
//! the test configures. The OS is always pinned by the test.

#[path = "common_archive/mod.rs"]
mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use molt_core::MoltError;
use molt_core::config::InstallerKind;
use molt_core::error::{InstallerExit, WindowReason};
use molt_core::host::Os;
use molt_platform::ProcessExit;

const TIMEOUT: Duration = Duration::from_secs(600);

fn run(
    os: Os,
    kind: InstallerKind,
    args: &[&str],
    exit: ProcessExit,
) -> (Result<(), MoltError>, FakePlatform) {
    let platform = FakePlatform::new(os);
    *platform.exit.lock().unwrap() = exit;
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let result = block_on(molt_install::install_silent(
        &platform,
        Path::new("/dl/setup.bin"),
        kind,
        &args,
        TIMEOUT,
    ));
    (result, platform)
}

fn needs_window(r: &Result<(), MoltError>) -> bool {
    matches!(
        r,
        Err(MoltError::InstallerNeedsWindow { why: WindowReason::NeedsElevation, file }) if file == "/dl/setup.bin"
    )
}

#[test]
fn the_argv_comes_from_the_kind_and_the_timeout_is_passed_through() {
    let (result, platform) = run(Os::Windows, InstallerKind::Inno, &[], exit_code(0));
    assert!(result.is_ok());
    let ran = platform.ran.lock().unwrap();
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].0.program, "/dl/setup.bin");
    assert_eq!(
        ran[0].0.args,
        ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]
    );
    assert_eq!(ran[0].1, TIMEOUT);
}

#[test]
fn user_switches_replace_the_defaults() {
    let (_, platform) = run(
        Os::Windows,
        InstallerKind::Msi,
        &["/qb", "ALLUSERS=1"],
        exit_code(0),
    );
    let ran = platform.ran.lock().unwrap();
    assert_eq!(ran[0].0.program, "msiexec");
    assert_eq!(ran[0].0.args, ["/i", "/dl/setup.bin", "/qb", "ALLUSERS=1"]);
    let (_, platform) = run(
        Os::Linux,
        InstallerKind::Deb,
        &["--force-confold", "-i"],
        exit_code(0),
    );
    assert_eq!(
        platform.ran.lock().unwrap()[0].0.args,
        ["--force-confold", "-i", "/dl/setup.bin"]
    );
}

#[test]
fn windows_success_codes_are_zero_and_reboot_required() {
    for code in [0, 3010] {
        let (result, _) = run(Os::Windows, InstallerKind::Nsis, &[], exit_code(code));
        assert!(result.is_ok(), "exit {code}");
    }
}

#[test]
fn windows_1603_needs_the_installers_own_window() {
    let (result, _) = run(Os::Windows, InstallerKind::Msi, &[], exit_code(1603));
    assert!(needs_window(&result), "{result:?}");
}

#[test]
fn windows_named_codes_have_their_own_classification() {
    for (code, want) in [
        (1602, InstallerExit::Cancelled),
        (1618, InstallerExit::AnotherRunning),
        (1619, InstallerExit::CantOpen),
        (1620, InstallerExit::Invalid),
        (1, InstallerExit::Other),
        (5, InstallerExit::Other),
    ] {
        let (result, _) = run(Os::Windows, InstallerKind::Msi, &[], exit_code(code));
        match result {
            Err(MoltError::InstallerFailed {
                exit_code,
                exit,
                message,
            }) => {
                assert_eq!((exit_code, exit), (Some(code), want), "exit {code}");
                assert!(!message.is_empty());
            }
            other => panic!("exit {code}: {other:?}"),
        }
    }
}

#[test]
fn windows_exit_code_3010_is_only_success_on_windows() {
    // git-updater: `isWin && status === 3010`.
    for os in [Os::Macos, Os::Linux] {
        let (result, _) = run(os, InstallerKind::Deb, &[], exit_code(3010));
        assert!(needs_window(&result), "{os:?}");
    }
}

#[test]
fn on_mac_and_linux_any_non_zero_exit_asks_for_the_installers_window() {
    for (os, kind) in [
        (Os::Macos, InstallerKind::Pkg),
        (Os::Linux, InstallerKind::Deb),
        (Os::Linux, InstallerKind::Rpm),
    ] {
        for code in [1, 2, 100, 255] {
            let (result, _) = run(os, kind, &[], exit_code(code));
            assert!(needs_window(&result), "{os:?} {kind:?} exit {code}");
        }
        let (result, _) = run(os, kind, &[], exit_code(0));
        assert!(result.is_ok());
    }
}

#[test]
fn killed_by_a_signal_is_a_failure_everywhere() {
    let signalled = ProcessExit {
        code: None,
        timed_out: false,
        needs_elevation: false,
    };
    let (win, _) = run(Os::Windows, InstallerKind::Nsis, &[], signalled.clone());
    assert!(matches!(
        win,
        Err(MoltError::InstallerFailed {
            exit_code: None,
            exit: InstallerExit::Other,
            ..
        })
    ));
    let (lin, _) = run(Os::Linux, InstallerKind::Deb, &[], signalled);
    assert!(needs_window(&lin));
}

#[test]
fn a_refused_spawn_asks_for_the_window_on_every_os() {
    let refused = ProcessExit {
        code: None,
        timed_out: false,
        needs_elevation: true,
    };
    for os in [Os::Windows, Os::Macos, Os::Linux] {
        let (result, _) = run(os, InstallerKind::Nsis, &[], refused.clone());
        assert!(needs_window(&result), "{os:?}");
    }
}

#[test]
fn a_timeout_is_a_failure_that_says_so_never_success() {
    let timed_out = ProcessExit {
        code: None,
        timed_out: true,
        needs_elevation: false,
    };
    for os in [Os::Windows, Os::Linux] {
        let (result, _) = run(os, InstallerKind::Nsis, &[], timed_out.clone());
        match result {
            Err(MoltError::InstallerFailed {
                exit_code: None,
                exit: InstallerExit::Other,
                message,
            }) => {
                assert!(message.contains("600 seconds"), "{message}");
            }
            other => panic!("{os:?}: {other:?}"),
        }
    }
}
