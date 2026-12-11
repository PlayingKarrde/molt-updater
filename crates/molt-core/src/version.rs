//! Version comparison without semver.
//!
//! Release tags are not semver: `v1.2.3`, `Audacity-3.7.8`, `release/v2.6.2`,
//! `1.2.3-rc10`, `7.1.5 (84650)`, `release-2026-08`. git-updater's rules (`normTag`,
//! `splitVer`, `cmpVersion`, `naturalCmp`, `alignInstalledVersion` in `src/core.js`) are
//! the spec, pinned by F1's fixtures.
//!
//! Departures from git-updater (`docs/decisions/D8-parity-deviations.md`):
//!
//! - **D8-F5**: numeric components compare exactly, however long. JS `parseInt`s them into
//!   doubles, so `99999999999999999999.1` equalled `99999999999999999998.1`.
//! - **D8-F6**: a trailing `.windows.<n>` rebuild counter (git-for-windows,
//!   `v2.56.1.windows.2`; `windows` matches ASCII case-insensitively) is compared after the
//!   main version, so `2.56.1.windows.2 > 2.56.1.windows.1 > 2.56.1`. Any other word
//!   (`1.2.3.beta.2`) is not a rebuild and stays as JS has it: equal to `1.2.3`.
//!
//! Everything else, including the ordering of date tags (`2026-12-06 < 2026`) and of
//! `-stable` suffixes (`4.8-stable < 4.8`), is reproduced as is (D8-K1).

use std::cmp::Ordering;
use std::fmt;

/// JavaScript's `WhiteSpace` + `LineTerminator` set, which is what `String.prototype.trim`
/// and the regex class `\s` use. It differs from Rust's `char::is_whitespace` (JS has
/// U+FEFF, Rust has U+0085).
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{000B}' | '\u{000C}' | '\r' | ' ' | '\u{00A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// JavaScript's `.` does not match these.
fn is_js_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Strips a leading `v` and any word prefix before the first digit
/// (`release/v2.6.2` → `2.6.2`). A tag with no digits is returned unchanged (apart from
/// trimming surrounding whitespace).
pub fn norm_tag(tag: &str) -> &str {
    let s = tag.trim_matches(is_js_space);
    match s.find(|c: char| c.is_ascii_digit()) {
        Some(i) => &s[i..],
        None => s,
    }
}

/// One numeric version component, exact for any length: canonical decimal digits without
/// leading zeros (`"0"` for zero). Ordering is numeric.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Num(String);

impl Num {
    /// `digits` must be a non-empty run of ASCII digits.
    fn from_digits(digits: &str) -> Num {
        debug_assert!(!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
        let t = digits.trim_start_matches('0');
        Num(if t.is_empty() { "0" } else { t }.to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_zero(&self) -> bool {
        self.0 == "0"
    }
}

impl Ord for Num {
    fn cmp(&self, other: &Num) -> Ordering {
        self.0
            .len()
            .cmp(&other.0.len())
            .then_with(|| self.0.cmp(&other.0))
    }
}

impl PartialOrd for Num {
    fn partial_cmp(&self, other: &Num) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Num {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A parsed version: numeric parts plus an optional prerelease label. Build metadata
/// (`+abc`) and Apple's trailing ` (build)` are dropped. Unparseable input becomes its
/// leading numeric run, or `[0]` (git-updater `splitVer`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// Exact numeric components (D8-F5). Never empty.
    pub nums: Vec<Num>,
    /// Empty for a release.
    pub pre: String,
    /// The `<n>` of a trailing `.windows.<n>` git-for-windows rebuild suffix (D8-F6).
    pub rebuild: Option<Num>,
}

/// The length of the longest `\d+(\.\d+)*` prefix of `s` (ASCII digits only, like JS `\d`).
fn dotted_run_len(s: &str) -> usize {
    let b = s.as_bytes();
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let first = digits(0);
    if first == 0 {
        return 0;
    }
    let mut end = first;
    while b.get(end) == Some(&b'.') {
        let n = digits(end + 1);
        if n == 0 {
            break;
        }
        end += 1 + n;
    }
    end
}

fn parse_nums(run: &str) -> Vec<Num> {
    run.split('.').map(Num::from_digits).collect()
}

/// `s.replace(/\s*\([^)]*\)\s*$/, '')`.
fn strip_trailing_paren(s: &str) -> &str {
    let t = s.trim_end_matches(is_js_space);
    if !t.ends_with(')') {
        return s;
    }
    let close = t.len() - 1;
    // The group may not contain `)`, so only the stretch after the previous `)` counts.
    let from = t[..close].rfind(')').map_or(0, |i| i + 1);
    match t[from..close].find('(') {
        Some(i) => t[..from + i].trim_end_matches(is_js_space),
        None => s,
    }
}

/// `/^\.windows\.(\d+)$/i`, returning the counter. Only git-for-windows uses this shape
/// for rebuilds; `.beta.2` and friends must never outrank their release.
fn rebuild_counter(rest: &str) -> Option<Num> {
    let rest = rest.strip_prefix('.')?;
    let (word, n) = rest.split_once('.')?;
    let word_ok = word.eq_ignore_ascii_case("windows");
    let n_ok = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    (word_ok && n_ok).then(|| Num::from_digits(n))
}

impl Version {
    pub fn parse(tag: &str) -> Version {
        let mut s = norm_tag(tag);
        if let Some(plus) = s.find('+') {
            s = &s[..plus];
        }
        // Apple's "7.1.5 (84650)": metadata, stripped before the match so a prerelease
        // survives ("1.2.3-rc1 (build 5)").
        s = strip_trailing_paren(s);

        // ^(\d+(?:\.\d+)*)(?:-(.*))?$
        let run = dotted_run_len(s);
        if run > 0 {
            let rest = &s[run..];
            if rest.is_empty() {
                return Version {
                    nums: parse_nums(&s[..run]),
                    pre: String::new(),
                    rebuild: None,
                };
            }
            // `.` in `(.*)` does not match a line terminator.
            let pre = rest
                .strip_prefix('-')
                .filter(|p| !p.contains(is_js_line_terminator));
            if let Some(pre) = pre {
                return Version {
                    nums: parse_nums(&s[..run]),
                    pre: pre.to_owned(),
                    rebuild: None,
                };
            }
            // Still unparseable: the leading numeric run beats zero ("1.2.3 build 9").
            return Version {
                nums: parse_nums(&s[..run]),
                pre: String::new(),
                rebuild: rebuild_counter(rest),
            };
        }
        Version {
            nums: vec![Num::from_digits("0")],
            pre: String::new(),
            rebuild: None,
        }
    }
}

fn cmp_nums(a: &[Num], b: &[Num]) -> Ordering {
    let zero = Num::from_digits("0");
    (0..a.len().max(b.len()))
        .map(|i| a.get(i).unwrap_or(&zero).cmp(b.get(i).unwrap_or(&zero)))
        .find(|o| o.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// Splits into the runs `/\d+|\D+/g` matches.
fn natural_chunks(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut prev_digit = None;
    for (i, c) in s.char_indices() {
        let d = c.is_ascii_digit();
        if prev_digit.is_some_and(|p| p != d) {
            out.push(&s[start..i]);
            start = i;
        }
        prev_digit = Some(d);
    }
    if prev_digit.is_some() {
        out.push(&s[start..]);
    }
    out
}

/// JS compares strings by UTF-16 code unit, which differs from Rust's byte order for
/// characters beyond the BMP.
fn cmp_utf16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Natural compare so `rc10` > `rc2`: digit runs compare numerically, not lexically.
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (ax, bx) = (natural_chunks(a), natural_chunks(b));
    for i in 0..ax.len().max(bx.len()) {
        let (Some(&x), Some(&y)) = (ax.get(i), bx.get(i)) else {
            // The side that ran out is the smaller one.
            return if ax.get(i).is_none() {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        };
        let numeric = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
        if numeric(x) && numeric(y) {
            let d = Num::from_digits(x).cmp(&Num::from_digits(y));
            if d.is_ne() {
                return d;
            }
        } else if x != y {
            return cmp_utf16(x, y);
        }
    }
    Ordering::Equal
}

/// `Greater` if `a` is newer than `b`. `1.2` == `1.2.0`; a prerelease sorts before its
/// release; prerelease labels compare naturally (`rc10` > `rc2`).
pub fn cmp_version(a: &str, b: &str) -> Ordering {
    let (va, vb) = (Version::parse(a), Version::parse(b));
    cmp_nums(&va.nums, &vb.nums)
        .then_with(|| match (va.pre.is_empty(), vb.pre.is_empty()) {
            (false, true) => Ordering::Less,
            (true, false) => Ordering::Greater,
            _ if va.pre == vb.pre => Ordering::Equal,
            _ => natural_cmp(&va.pre, &vb.pre),
        })
        .then_with(|| cmp_nums(va.rebuild.as_slice(), vb.rebuild.as_slice()))
}

/// When the installed version has more numeric parts than the tag scheme (Brave
/// `152.1.94.117` vs tag `1.94.117`; Tesseract `5.5.3.20260724` vs `5.5.3`), the leading or
/// trailing parts in the tag's scheme that best match it. `None` if not applicable.
pub fn align_installed_version(installed: &str, latest: &str) -> Option<String> {
    let (i, l) = (Version::parse(installed), Version::parse(latest));
    if l.nums.len() < 2 || i.nums.len() <= l.nums.len() {
        return None;
    }
    let leading = &i.nums[..l.nums.len()];
    let trailing = &i.nums[i.nums.len() - l.nums.len()..];
    let shared = |nums: &[Num]| nums.iter().zip(&l.nums).take_while(|(x, y)| x == y).count();
    let best = if shared(leading) > shared(trailing) {
        leading
    } else {
        trailing
    };
    Some(best.iter().map(Num::as_str).collect::<Vec<_>>().join("."))
}

/// Whether a tag is numeric after `norm_tag`. Non-numeric tags (`release-2026-08`) fall
/// back to tag identity when deciding whether a release is new (runner.js `handleRepo`).
pub fn is_numeric_tag(tag: &str) -> bool {
    norm_tag(tag).starts_with(|c: char| c.is_ascii_digit())
}
