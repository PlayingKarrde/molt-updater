//! `fixtures/install/renameWithRetry.json` (git-updater `install.renameWithRetry`).

use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use molt_install::swap::retry_rename;
use serde_json::Value;

const FIXTURE: &str = "install/renameWithRetry.json";

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn load(rel: &str) -> Value {
    let text = std::fs::read_to_string(fixtures_dir().join(rel)).expect("fixture");
    serde_json::from_str(&text).expect("json")
}

fn index_cases(rel: &str) -> usize {
    let index = load("index.json");
    index["fixtures"]
        .as_array()
        .expect("fixtures")
        .iter()
        .find(|f| f["path"] == rel)
        .and_then(|f| f["cases"].as_u64())
        .expect("listed") as usize
}

/// The error a Node `rename` throws for a code, as Rust sees the same condition. The code
/// rides along as the message so the test can check the *last* error is returned unchanged.
fn error_for(code: &Value) -> io::Error {
    let (kind, msg) = match code.as_str() {
        Some("EPERM") | Some("EACCES") => (io::ErrorKind::PermissionDenied, code.as_str()),
        Some("EBUSY") => (io::ErrorKind::ResourceBusy, code.as_str()),
        Some("ENOTEMPTY") => (io::ErrorKind::DirectoryNotEmpty, code.as_str()),
        Some("ENOENT") => (io::ErrorKind::NotFound, code.as_str()),
        Some("EXDEV") => (io::ErrorKind::CrossesDevices, code.as_str()),
        Some(other) => panic!("unmapped code {other}"),
        None => (io::ErrorKind::Other, None),
    };
    io::Error::new(kind, msg.unwrap_or("ERR"))
}

#[test]
fn rename_with_retry_matches_the_fixture() {
    let fixture = load(FIXTURE);
    let cases = fixture["cases"].as_array().expect("cases");
    let mut executed = 0;
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let script = case["input"]["script"].as_array().expect("script");
        let waits: Vec<Duration> = match case["input"]["waits"].as_array() {
            Some(w) => w
                .iter()
                .map(|v| Duration::from_millis(v.as_u64().expect("ms")))
                .collect(),
            None => molt_install::RetryPolicy::default().waits,
        };
        let calls = RefCell::new(0usize);
        let mut sleeps: Vec<u64> = Vec::new();
        let result = retry_rename(
            || {
                let i = *calls.borrow();
                *calls.borrow_mut() += 1;
                let step = &script[i];
                if step == "ok" {
                    Ok(())
                } else {
                    Err(error_for(step))
                }
            },
            &waits,
            |d| sleeps.push(d.as_millis() as u64),
        );

        let (expected, expected_err) = if let Some(out) = case.get("output") {
            assert_eq!(out["result"], "renamed", "{name}");
            (out, None)
        } else {
            (&case["observed"], Some(&case["error"]))
        };
        let want_sleeps: Vec<u64> = expected["sleeps"]
            .as_array()
            .expect("sleeps")
            .iter()
            .map(|v| v.as_u64().expect("ms"))
            .collect();
        assert_eq!(
            *calls.borrow() as u64,
            expected["calls"].as_u64().expect("calls"),
            "{name}: calls"
        );
        assert_eq!(sleeps, want_sleeps, "{name}: sleeps");
        match (result, expected_err) {
            (Ok(()), None) => {}
            (Err(e), Some(err)) => {
                let want = err["code"].as_str().unwrap_or("ERR");
                assert_eq!(e.to_string(), want, "{name}: the last error, unchanged");
            }
            (r, want) => panic!("{name}: got {r:?}, wanted error {want:?}"),
        }
        executed += 1;
    }
    assert_eq!(cases.len(), index_cases(FIXTURE), "file vs index.json");
    assert_eq!(executed, index_cases(FIXTURE), "executed vs index.json");
    assert_eq!(executed, 13);
}
