//! WP-S1: assertions ported from git-updater `test/core.test.js` (version section), plus
//! the D8 departures and the kept quirks stated directly. The fixtures cover the same
//! ground by recording; these say it in words so a failure explains itself.

use std::cmp::Ordering::{Equal, Greater, Less};

use molt_core::version::{
    Version, align_installed_version as align, cmp_version as cmp, is_numeric_tag, norm_tag,
};

// ---- core.test.js ----------------------------------------------------------------

#[test]
fn basic_ordering() {
    assert_eq!(cmp("1.2.1", "1.2.0"), Greater);
    assert_eq!(cmp("1.2.0", "1.2.1"), Less);
    assert_eq!(cmp("1.2.0", "1.2.0"), Equal);
}

#[test]
fn leading_v_is_stripped() {
    assert_eq!(cmp("v1.2.0", "1.2.0"), Equal);
    assert_eq!(cmp("v2.0.0", "v1.9.9"), Greater);
}

#[test]
fn one_two_equals_one_two_zero() {
    assert_eq!(cmp("1.2", "1.2.0"), Equal);
}

#[test]
fn prerelease_is_older_than_release() {
    assert_eq!(cmp("1.2.0-rc1", "1.2.0"), Less);
    assert_eq!(cmp("1.2.0", "1.2.0-rc1"), Greater);
    assert_eq!(cmp("1.2.0-rc2", "1.2.0-rc1"), Greater);
}

#[test]
fn unseen_empty_is_always_older() {
    assert_eq!(cmp("0.0.1", ""), Greater);
}

#[test]
fn trailing_build_number_in_parentheses_is_metadata() {
    assert_eq!(cmp("7.1.5 (84650)", "7.1.5"), Equal, "no phantom update");
    assert_eq!(cmp("7.1.5 (84650)", "v7.1.5"), Equal);
    assert_eq!(
        cmp("7.1.5 (84650)", "7.1.6"),
        Less,
        "a real update is still offered"
    );
    assert_eq!(cmp("7.1.6 (84651)", "7.1.5"), Greater);
    assert_eq!(cmp("7.1.5 (84650)", "99.0.0 (1)"), Less);
}

#[test]
fn prerelease_survives_a_parenthesised_build_suffix() {
    assert_eq!(cmp("1.2.3-rc1 (build 5)", "1.2.2"), Greater);
    assert_eq!(cmp("1.2.3-rc1 (build 5)", "1.2.3"), Less);
    assert_eq!(cmp("1.2.3-rc2 (build 9)", "1.2.3-rc1 (build 5)"), Greater);
    let v = Version::parse("1.2.3-rc1 (build 5)");
    assert_eq!(v.pre, "rc1");
}

#[test]
fn unparseable_tail_falls_back_to_the_leading_run() {
    assert_eq!(cmp("1.2.3 build 9", "1.2.3"), Equal);
    assert_eq!(cmp("1.2.3 build 9", "1.2.4"), Less);
    assert_eq!(cmp("nightly", "nightly"), Equal);
    // Nothing numeric at all is version zero, not an error.
    assert_eq!(Version::parse("nightly").nums.len(), 1);
    assert_eq!(cmp("nightly", "0.0.0"), Equal);
}

#[test]
fn shapes_that_already_worked_still_work() {
    assert_eq!(cmp("26246.1702.5102.8942", "26246.1702.5102.8942"), Equal);
    assert_eq!(cmp("26.032.0217", "26.032.0217"), Equal);
    assert_eq!(cmp("1.2", "1.2.0"), Equal);
    assert_eq!(cmp("1.2.0-rc1", "1.2.0"), Less);
    assert_eq!(cmp("1.2.0+abc", "1.2.0"), Equal);
    assert_eq!(align("5.5.3.20260724", "5.5.3").as_deref(), Some("5.5.3"));
    assert_eq!(
        align("152.1.94.117", "1.94.117").as_deref(),
        Some("1.94.117")
    );
}

// ---- natural order of prerelease labels ------------------------------------------

#[test]
fn prerelease_labels_compare_naturally() {
    assert_eq!(cmp("1.0.0-rc10", "1.0.0-rc2"), Greater);
    assert_eq!(cmp("1.0.0-beta.10", "1.0.0-beta.9"), Greater);
    assert_eq!(cmp("1.0.0-alpha", "1.0.0-beta"), Less);
    // A label that is a prefix of another sorts first.
    assert_eq!(cmp("1.0.0-alpha", "1.0.0-alpha.1"), Less);
    // Upper case sorts before lower case (code unit order).
    assert_eq!(cmp("1.0.0-RC1", "1.0.0-rc1"), Less);
    // Equal numerically, different text: equal.
    assert_eq!(cmp("1.0.0-rc01", "1.0.0-rc1"), Equal);
}

#[test]
fn prerelease_label_order_is_by_utf16_code_unit_like_js() {
    // U+FF5E (BMP, code unit 0xFF5E) vs U+1F600 (surrogate pair 0xD83D..): JS puts the
    // astral character first; a byte-wise or code-point comparison would not.
    assert_eq!(cmp("1.0-\u{FF5E}", "1.0-\u{1F600}"), Greater);
}

// ---- kept quirks (D8-K1) ---------------------------------------------------------

#[test]
fn d8_k1_date_tags_and_stable_suffix_order_exactly_as_js() {
    // ISO date tags parse as `2026` with prerelease `12-06`.
    assert_eq!(cmp("2026-12-06", "2026"), Less);
    assert_eq!(cmp("2026-12-07", "2026-12-06"), Greater);
    // `-stable` is a prerelease label.
    assert_eq!(cmp("4.8-stable", "4.8"), Less);
    assert_eq!(cmp("4.8-stable", "4.7.2-stable"), Greater);
}

// ---- D8-F5: exact huge numbers ---------------------------------------------------

#[test]
fn d8_f5_components_past_two_to_the_53_compare_exactly() {
    assert_eq!(
        cmp("99999999999999999999.1", "99999999999999999998.1"),
        Greater
    );
    assert_eq!(cmp("9007199254740993", "9007199254740992"), Greater);
    assert_eq!(cmp("18446744073709551616", "18446744073709551615"), Greater);
    // Far past u64 and f64 range.
    let big = format!("1{}", "0".repeat(400));
    let bigger = format!("1{}1", "0".repeat(399));
    assert_eq!(cmp(&big, &bigger), Less);
    // Leading zeros are not significant at any size.
    assert_eq!(cmp("0001.02", "1.2"), Equal);
    assert_eq!(cmp("00000000000000000000000000000001", "1"), Equal);
    // Longer numbers are bigger even when the shorter one starts with a larger digit.
    assert_eq!(cmp("9.0", "10.0"), Less);
    // The numbers survive into alignment as written, not as an exponent.
    assert_eq!(
        align("1.99999999999999999999.7", "5.99999999999999999999").as_deref(),
        Some("99999999999999999999.7")
    );
}

#[test]
fn d8_f5_digit_runs_inside_prerelease_labels_are_exact_too() {
    assert_eq!(
        cmp("1.0-rc99999999999999999999", "1.0-rc99999999999999999998"),
        Greater
    );
}

// ---- D8-F6: rebuild counters -----------------------------------------------------

#[test]
fn d8_f6_git_for_windows_rebuilds_are_ordered() {
    assert_eq!(cmp("v2.56.1.windows.2", "v2.56.1.windows.1"), Greater);
    assert_eq!(cmp("v2.56.1.windows.1", "v2.56.1"), Greater);
    assert_eq!(cmp("v2.56.1.windows.2", "v2.56.1"), Greater);
    assert_eq!(cmp("v2.56.1.windows.1", "v2.56.1.windows.1"), Equal);
    // The main version still decides first.
    assert_eq!(cmp("v2.56.2", "v2.56.1.windows.9"), Greater);
    assert_eq!(cmp("v2.56.1.windows.9", "v2.56.2"), Less);
    assert_eq!(cmp("2.47.0.windows.2", "2.47.0.windows.10"), Less);
    // Counters are exact, too.
    assert_eq!(
        cmp(
            "1.0.windows.99999999999999999999",
            "1.0.windows.99999999999999999998"
        ),
        Greater
    );
}

#[test]
fn d8_f6_other_words_are_not_rebuilds_and_never_outrank_their_release() {
    // As JS: the suffix is dropped, so these equal the plain release.
    assert_eq!(cmp("1.2.3.beta.2", "1.2.3"), Equal);
    assert_eq!(cmp("1.2.3", "1.2.3.beta.2"), Equal);
    assert_eq!(cmp("1.2.3.beta.2", "1.2.3.beta.1"), Equal);
    assert_eq!(cmp("1.2.3.rc.1", "1.2.3"), Equal);
    assert_eq!(cmp("1.2.3.linux.9", "1.2.3"), Equal);
    // The word is case-insensitive for windows only.
    assert_eq!(cmp("1.2.3.Windows.2", "1.2.3.windows.1"), Greater);
}

#[test]
fn d8_f6_only_the_exact_dot_word_dot_number_shape_counts() {
    let rebuild = |s: &str| Version::parse(s).rebuild.map(|n| n.to_string());
    assert_eq!(rebuild("v2.56.1.windows.2").as_deref(), Some("2"));
    assert_eq!(rebuild("2.56.1.windows.0").as_deref(), Some("0"));
    assert_eq!(rebuild("2.56.1.Windows.3").as_deref(), Some("3"));
    assert_eq!(rebuild("2.56.1.WINDOWS.4").as_deref(), Some("4"));
    for other in [
        "2.56.1",
        "2.56.1.windows",
        "2.56.1.windows.",
        "2.56.1.windows.x",
        "2.56.1.2.3",
        "2.56.1.win32.2",
        "2.56.1.beta.2",
        "2.56.1.rc.1",
        "2.56.1.linux.3",
        "2.56.1windows.2",
        "2.56.1 windows 2",
        "2.56.1-windows.2",
        "2.56.1-rc1.windows.2",
        "2.56.1.windows.2.3",
        "2.56.1.windows.2-rc1",
    ] {
        assert_eq!(rebuild(other), None, "{other}");
    }
    // Everything else about those strings is unchanged from JS: they equal the plain
    // release (or are a prerelease of it).
    assert_eq!(cmp("2.56.1.windows", "2.56.1"), Equal);
    assert_eq!(cmp("2.56.1.windows.x", "2.56.1"), Equal);
    assert_eq!(
        cmp("2.56.1.2.3", "2.56.1"),
        Greater,
        "the numbers keep counting"
    );
    assert_eq!(cmp("2.56.1-windows.2", "2.56.1"), Less);
    // A counter does not leak into the numbers, so alignment is as before.
    assert_eq!(Version::parse("v2.56.1.windows.2").nums.len(), 3);
    assert_eq!(align("1.2.3.4.windows.1", "3.4").as_deref(), Some("3.4"));
}

// ---- normTag / splitVer edge cases -----------------------------------------------

#[test]
fn norm_tag_uses_js_whitespace_and_ascii_digits() {
    assert_eq!(norm_tag("\u{FEFF} v1.2 \u{00A0}"), "1.2"); // JS trims U+FEFF and NBSP
    assert_eq!(norm_tag("\u{0085}v1"), "1"); // U+0085 is not JS whitespace, and "v" goes anyway
    assert_eq!(norm_tag("\u{0085}nodigits"), "\u{0085}nodigits");
    assert_eq!(norm_tag("\u{FF11}.\u{FF12}"), "\u{FF11}.\u{FF12}"); // fullwidth digits are not \d
    assert_eq!(norm_tag("Audacity-3.7.8"), "3.7.8");
    assert_eq!(norm_tag("release/v2.6.2"), "2.6.2");
    assert_eq!(norm_tag("release-candidate"), "release-candidate");
    assert_eq!(norm_tag("jdk-21.0.13.1+2"), "21.0.13.1+2");
}

#[test]
fn split_ver_drops_metadata_and_keeps_the_prerelease() {
    let v = Version::parse("1.2.0-rc1+build.5");
    assert_eq!((v.nums.len(), v.pre.as_str()), (3, "rc1"));
    let v = Version::parse("7.1.5 (84650)");
    assert_eq!((v.nums.len(), v.pre.as_str()), (3, ""));
    // `(.*)` in the JS regex does not cross a line break, so the label is dropped.
    let v = Version::parse("1.2-rc\n1");
    assert_eq!((v.nums.len(), v.pre.as_str()), (2, ""));
    // An empty label after the dash is a release.
    assert_eq!(Version::parse("1.0.0-").pre, "");
    // Fullwidth and Arabic-Indic digits are not `\d`.
    assert_eq!(cmp("\u{FF11}.\u{FF12}.\u{FF13}", "0"), Equal);
    assert_eq!(cmp("1.\u{0662}.3", "1"), Equal);
}

#[test]
fn a_paren_group_may_contain_an_open_paren_but_not_a_close_paren() {
    // JS: /\s*\([^)]*\)\s*$/ finds the first `(` after the previous `)`.
    assert_eq!(Version::parse("1.2.3 (a (b)").nums.len(), 3);
    assert_eq!(Version::parse("1.2.3 (a (b)").pre, "");
    assert_eq!(cmp("1.2.3 (x) (y)", "1.2.3"), Equal);
    assert_eq!(cmp("1.2.3-rc1 (x) (y)", "1.2.3"), Less);
}

// ---- alignInstalledVersion -------------------------------------------------------

#[test]
fn align_prefers_the_better_match_and_ties_go_to_trailing() {
    assert_eq!(
        align("152.1.94.117", "1.95.20").as_deref(),
        Some("1.94.117")
    );
    assert_eq!(align("1.2.3.4", "9.9").as_deref(), Some("3.4"));
    assert_eq!(align("1.2.3.4", "1.2").as_deref(), Some("1.2"));
    assert_eq!(
        align("1.2.3.4", "1"),
        None,
        "a one-part tag has no scheme to align to"
    );
    assert_eq!(align("1.2.3", "1.2.3"), None);
    assert_eq!(align("1.2", "1.2.3"), None);
    // Normalised: leading zeros go, as parseInt does.
    assert_eq!(align("1.02.003.4", "9.9").as_deref(), Some("3.4"));
}

// ---- tag identity ----------------------------------------------------------------

#[test]
fn numeric_tag_is_decided_after_norm_tag() {
    for t in [
        "v1.2.3",
        "Audacity-3.7.8",
        "release/v2.6.2",
        "release-2026-08",
        "1",
        " 7 ",
        "r5",
    ] {
        assert!(is_numeric_tag(t), "{t}");
    }
    for t in [
        "",
        " ",
        "nightly",
        "latest",
        "release-candidate",
        "v",
        "stable",
        "\u{FF11}",
    ] {
        assert!(!is_numeric_tag(t), "{t}");
    }
}

// ---- R1 gate: gaps found by spot-reverting -----------------------------------------

/// JavaScript's `trim` strips U+FEFF; Rust's `char::is_whitespace` does not. Only visible
/// after the last digit or in a tag with no digits, because `normTag` drops everything
/// before the first digit anyway. git-updater: `normTag("1.2﻿")` is `"1.2"`.
#[test]
fn norm_tag_trims_a_trailing_byte_order_mark_like_js() {
    assert_eq!(norm_tag("1.2\u{FEFF}"), "1.2");
    assert_eq!(norm_tag("\u{FEFF}abc\u{FEFF}"), "abc");
}
