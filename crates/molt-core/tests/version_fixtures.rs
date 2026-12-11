//! WP-S1: the golden fixtures in `fixtures/version/`, recorded from git-updater's JS.
//!
//! Every case is executed and counted against `fixtures/index.json`. The fixture files are
//! never edited: where Molt deliberately differs (docs/decisions/D8-parity-deviations.md)
//! the case is overridden here, by name, with the D8 row ID, and the override is checked to
//! really differ from the fixture so a stale one fails.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::PathBuf;

use molt_core::version::{Version, align_installed_version, cmp_version, norm_tag};
use serde_json::Value;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn load(path: &str) -> Value {
    let text = std::fs::read_to_string(fixtures_dir().join(path)).expect("fixture file");
    serde_json::from_str(&text).expect("fixture json")
}

/// The case count `fixtures/index.json` records for a fixture file.
fn indexed_cases(path: &str) -> usize {
    let index = load("index.json");
    let entry = index["fixtures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == path)
        .unwrap_or_else(|| panic!("{path} is not in fixtures/index.json"));
    entry["cases"].as_u64().unwrap() as usize
}

fn cases(path: &str) -> Vec<Value> {
    let cases = load(path)["cases"].as_array().unwrap().clone();
    assert_eq!(
        cases.len(),
        indexed_cases(path),
        "{path}: case count vs index"
    );
    cases
}

/// Applies the D8 overrides for a flat fixture. Returns the number of cases that were
/// compared (all of them) and asserts every override was used and really differs.
struct Overrides<T> {
    map: BTreeMap<&'static str, T>,
    used: std::cell::RefCell<Vec<&'static str>>,
}

impl<T: PartialEq + std::fmt::Debug + Clone> Overrides<T> {
    fn new(rows: &[(&'static str, T)]) -> Self {
        Overrides {
            map: rows.iter().cloned().collect(),
            used: Default::default(),
        }
    }

    /// The value to expect for a case: the override if there is one (which must differ
    /// from the fixture), else the fixture's.
    fn expect(&self, name: &str, fixture: T) -> T {
        match self.map.get_key_value(name) {
            Some((key, v)) => {
                assert_ne!(
                    *v, fixture,
                    "stale override for {name}: it equals the fixture"
                );
                self.used.borrow_mut().push(key);
                v.clone()
            }
            None => fixture,
        }
    }

    fn assert_all_used(&self) {
        let used = self.used.borrow();
        for key in self.map.keys() {
            assert!(used.contains(key), "override never applied: {key}");
        }
    }
}

#[test]
fn norm_tag_fixtures() {
    let cases = cases("version/normTag.json");
    for c in &cases {
        let tag = c["input"]["tag"].as_str().unwrap_or(""); // null reads as ""
        let want = c["output"].as_str().unwrap();
        assert_eq!(norm_tag(tag), want, "{}", c["name"]);
    }
    assert_eq!(cases.len(), 176);
}

/// The fixture's `nums` as decimal strings; `None` where JSON holds a double that lost
/// precision in JS (those cases must be overridden).
fn fixture_nums(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|n| match n.as_u64() {
            Some(u) => u.to_string(),
            None => format!("<inexact {n}>"),
        })
        .collect()
}

#[test]
fn split_ver_fixtures() {
    // D8-F5: JS parseInt rounds to a double; Molt keeps every digit.
    let over = Overrides::new(&[
        (
            r#"splitVer("99999999999999999999.1")"#,
            vec!["99999999999999999999".to_string(), "1".to_string()],
        ),
        (
            r#"splitVer("18446744073709551616")"#,
            vec!["18446744073709551616".to_string()],
        ),
        (
            r#"splitVer("9007199254740993")"#,
            vec!["9007199254740993".to_string()],
        ),
        (
            r#"splitVer("9007199254740993.1")"#,
            vec!["9007199254740993".to_string(), "1".to_string()],
        ),
    ]);
    let cases = cases("version/splitVer.json");
    for c in &cases {
        let name = c["name"].as_str().unwrap();
        let input = c["input"]["version"].as_str().unwrap_or("");
        let v = Version::parse(input);
        let got: Vec<String> = v.nums.iter().map(|n| n.to_string()).collect();
        let want = over.expect(name, fixture_nums(&c["output"]["nums"]));
        assert_eq!(got, want, "{name}: nums");
        assert_eq!(v.pre, c["output"]["pre"].as_str().unwrap(), "{name}: pre");
    }
    over.assert_all_used();
    assert_eq!(cases.len(), 173);
}

fn sign(o: Ordering) -> i64 {
    o as i64
}

#[test]
fn cmp_version_fixtures() {
    // D8-F6: a `.windows.N` rebuild is newer than the plain release and than rebuild N-1.
    // D8-F5: components past 2^53 compare exactly instead of collapsing to one double.
    let over = Overrides::new(&[
        (r#""v2.56.1.windows.2" vs "v2.56.1.windows.1""#, 1),
        (r#""v2.56.1.windows.2" vs "v2.56.1""#, 1),
        (r#""99999999999999999999.1" vs "99999999999999999998.1""#, 1),
        (r#""9007199254740993" vs "9007199254740992""#, 1),
    ]);
    let cases = cases("version/cmpVersion.json");
    for c in &cases {
        let name = c["name"].as_str().unwrap();
        let a = c["input"]["a"].as_str().unwrap_or(""); // null reads as ""
        let b = c["input"]["b"].as_str().unwrap_or("");
        let want = over.expect(name, c["output"].as_i64().unwrap());
        assert_eq!(sign(cmp_version(a, b)), want, "{name}");
    }
    over.assert_all_used();
    assert_eq!(cases.len(), 79);
}

/// Cells of a matrix where Molt's answer differs from the fixture, keyed by the pair.
type CellOverrides<T> = BTreeMap<(&'static str, &'static str), T>;

#[test]
fn cmp_version_matrix() {
    // Every ordered pair of the 172 strings. Cells that differ from JS are exactly the
    // deviations below: pairs that involve a D8-F6 rebuild suffix or a D8-F5 huge number.
    let over: CellOverrides<i64> = [
        // D8-F6
        (("v2.56.1.windows.1", "v2.56.1.windows.2"), -1),
        (("v2.56.1.windows.2", "v2.56.1.windows.1"), 1),
        (("v2.56.1.windows.1", "v2.56.1"), 1),
        (("v2.56.1", "v2.56.1.windows.1"), -1),
        (("v2.56.1.windows.2", "v2.56.1"), 1),
        (("v2.56.1", "v2.56.1.windows.2"), -1),
        // D8-F5: 2^53 and 2^53 + 1 are different numbers.
        (("9007199254740993", "9007199254740992"), 1),
        (("9007199254740992", "9007199254740993"), -1),
    ]
    .into_iter()
    .collect();
    let case = &cases("version/cmpVersion.matrix.json")[0];
    let versions: Vec<&str> = case["input"]["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let table = case["output"].as_array().unwrap();
    assert_eq!(versions.len(), 172);
    assert_eq!(table.len(), versions.len());
    let mut cells = 0;
    let mut nonzero = 0;
    let mut diffs: BTreeMap<(String, String), i64> = BTreeMap::new();
    for (i, a) in versions.iter().enumerate() {
        let row = table[i].as_array().unwrap();
        assert_eq!(row.len(), versions.len());
        for (j, b) in versions.iter().enumerate() {
            let got = sign(cmp_version(a, b));
            assert_eq!(got, -sign(cmp_version(b, a)), "antisymmetry: {a:?} {b:?}");
            nonzero += usize::from(got != 0);
            if got != row[j].as_i64().unwrap() {
                diffs.insert((a.to_string(), b.to_string()), got);
            }
            cells += 1;
        }
    }
    assert_eq!(cells, 172 * 172);
    assert!(nonzero > 20_000, "only {nonzero} ordered cells");
    let want: BTreeMap<(String, String), i64> = over
        .iter()
        .map(|((a, b), v)| ((a.to_string(), b.to_string()), *v))
        .collect();
    assert_eq!(diffs, want);
}

#[test]
fn align_installed_version_fixtures() {
    let cases = cases("version/alignInstalledVersion.json");
    for c in &cases {
        let installed = c["input"]["installed"].as_str().unwrap();
        let latest = c["input"]["latest"].as_str().unwrap();
        let want = c["output"].as_str().map(str::to_owned);
        assert_eq!(
            align_installed_version(installed, latest),
            want,
            "{}",
            c["name"]
        );
    }
    assert_eq!(cases.len(), 20);
}

#[test]
fn align_installed_version_matrix() {
    let case = &cases("version/alignInstalledVersion.matrix.json")[0];
    let versions: Vec<&str> = case["input"]["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let table = case["output"].as_array().unwrap();
    assert_eq!(table.len(), versions.len());
    let mut some = 0;
    let mut diffs: BTreeMap<(String, String), Option<String>> = BTreeMap::new();
    for (i, a) in versions.iter().enumerate() {
        let row = table[i].as_array().unwrap();
        assert_eq!(row.len(), versions.len());
        for (j, b) in versions.iter().enumerate() {
            let got = align_installed_version(a, b);
            let want = row[j].as_str().map(str::to_owned);
            some += usize::from(want.is_some());
            if got != want {
                diffs.insert((a.to_string(), b.to_string()), got);
            }
        }
    }
    // Not vacuous: the matrix has plenty of non-null cells.
    assert!(some > 100, "only {some} non-null cells");
    assert_eq!(diffs, BTreeMap::new());
}
