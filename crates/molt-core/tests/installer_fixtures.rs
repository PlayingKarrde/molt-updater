//! Golden-fixture tests for WP-S8's pure half: `fixtures/installer/guessKind.json` and
//! `fixtures/installer/installerCmd.json` against `molt_core::assets::{guess_kind,
//! installer_command}`. (`detectInstallerKind` reads bytes and is tested in `molt-install`.)
//!
//! Every fixture case is executed and the count is asserted against `fixtures/index.json`.
//! Nothing is read from the machine running the tests.

mod common;

use common::*;
use molt_core::assets::{InstallerCommand, guess_kind, installer_command};
use molt_core::config::InstallerKind;
use serde_json::{Value, json};

fn kind_of(v: &Value) -> Result<InstallerKind, serde_json::Error> {
    serde_json::from_value(v.clone())
}

#[test]
fn guess_kind_fixtures() {
    const REL: &str = "installer/guessKind.json";
    let fixture = load(REL);
    let mut executed = 0;
    for case in cases(&fixture) {
        let name = case["input"]["name"].as_str().expect("input.name");
        let got = guess_kind(name);
        assert_eq!(
            serde_json::to_value(got).unwrap(),
            case["output"],
            "{REL}: {}",
            case["name"]
        );
        executed += 1;
    }
    assert_count(REL, &fixture, executed);
}

#[test]
fn installer_command_fixtures() {
    const REL: &str = "installer/installerCmd.json";
    let fixture = load(REL);
    let (mut ok, mut refused) = (0, 0);
    for case in cases(&fixture) {
        let label = case["name"].as_str().expect("name");
        let input = &case["input"];
        let file = input["file"].as_str().expect("input.file");

        if let Some(error) = case.get("error") {
            // git-updater throws for a kind outside its table. A Molt kind is the closed
            // `InstallerKind` enum: serde refuses the value before this function can be
            // called (D8-F1, which also covers `toString`, `__proto__` and `constructor`:
            // the JS looked them up on a plain object and died with a raw TypeError).
            assert!(
                kind_of(&input["kind"]).is_err(),
                "{REL}: {label}: kind {} must not be representable",
                input["kind"]
            );
            let message = error["message"].as_str().expect("error.message");
            let is_inherited = ["toString", "__proto__", "constructor"]
                .contains(&input["kind"].as_str().unwrap_or_default());
            if !is_inherited {
                // The ordinary "unknown installer kind" case names the offending value
                // and the known set, in the order the Rust enum declares them.
                assert!(
                    message.starts_with("unknown installer kind \""),
                    "{REL}: {label}: {message}"
                );
                assert!(
                    message.ends_with("(known: msi, nsis, inno, pkg, deb, rpm)"),
                    "{REL}: {label}: {message}"
                );
            }
            refused += 1;
            continue;
        }

        let kind = kind_of(&input["kind"]).unwrap_or_else(|e| panic!("{REL}: {label}: {e}"));
        // Only a non-empty ARRAY overrides the switches. null, a string, an object and a
        // missing field fall back to the defaults, exactly as `Array.isArray(x) && x.length`.
        let override_args: Vec<String> = match input.get("args") {
            Some(Value::Array(items)) => items
                .iter()
                .map(|a| a.as_str().expect("string arg").to_owned())
                .collect(),
            _ => Vec::new(),
        };
        let got = installer_command(kind, file, &override_args);
        let want = InstallerCommand {
            program: case["output"]["exe"].as_str().unwrap().to_owned(),
            args: case["output"]["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a.as_str().unwrap().to_owned())
                .collect(),
        };
        assert_eq!(got, want, "{REL}: {label}");
        ok += 1;
    }
    // 382 commands + the 8 kinds Molt cannot represent.
    assert_eq!((ok, refused), (382, 8));
    assert_count(REL, &fixture, ok + refused);
}

#[test]
fn the_closed_kind_set_matches_the_fixtures_known_list() {
    // The "(known: ...)" list in the fixtures is the JS table's keys; the enum must be
    // exactly that set, so nothing the JS accepts is unrepresentable.
    for k in ["msi", "nsis", "inno", "pkg", "deb", "rpm"] {
        assert!(kind_of(&json!(k)).is_ok(), "{k}");
    }
    for k in ["MSI", "exe", "wix", ""] {
        assert!(kind_of(&json!(k)).is_err(), "{k}");
    }
}
