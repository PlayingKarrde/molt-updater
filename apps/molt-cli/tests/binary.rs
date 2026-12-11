//! The real `molt` binary, for what needs no engine: `--version`, `--help` and usage errors.
//! (Anything that starts the engine waits for WP-O5; `cli.rs` covers it with a stand-in.)

use std::process::{Command, Output};

fn molt(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_molt"))
        .args(args)
        // Never the host's folders: nothing here may start an engine, but pin them anyway.
        .env("MOLT_CONFIG_DIR", "/scratch/config")
        .env("MOLT_DATA_DIR", "/scratch/data")
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[test]
fn version() {
    for flag in ["--version", "-V"] {
        let out = molt(&[flag]);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(text(&out.stdout), "molt 0.0.0 (event protocol 1)\n");
        assert_eq!(text(&out.stderr), "");
    }
}

#[test]
fn help_lists_the_verbs_flags_and_exit_codes() {
    let out = molt(&["--help"]);
    assert_eq!(out.status.code(), Some(0));
    let help = text(&out.stdout);
    for needle in [
        "check",
        "update",
        "list-assets",
        "--json",
        "--config",
        "--config-dir",
        "--data-dir",
        "Exit codes:",
        "130",
    ] {
        assert!(help.contains(needle), "{needle}: {help}");
    }
    let update = text(&molt(&["update", "--help"]).stdout);
    for needle in ["--dry-run", "--force", "--only", "--install-missing"] {
        assert!(update.contains(needle), "{needle}: {update}");
    }
    assert!(
        !help.contains("--state"),
        "the explanatory flag stays hidden"
    );
}

#[test]
fn usage_errors_exit_2() {
    for args in [
        &[][..],
        &["frobnicate"],
        &["check", "--nope"],
        &["list-assets"],
        &["list-assets", "noslash"],
        &["check", "--state", "s.json"],
    ] {
        let out = molt(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(text(&out.stdout), "", "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
}
