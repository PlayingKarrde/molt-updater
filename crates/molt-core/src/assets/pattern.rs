//! Asset patterns: a glob (`*-win-x64.zip`) or a `/regex/` (git-updater `compilePattern`).
//!
//! Globs: anchored, case-insensitive, only `*` and `?` are special. They are matched by a
//! small matcher over UTF-16 code units rather than a regex, because JavaScript's `.`
//! (which is what `*` and `?` became in git-updater) is a UTF-16 code unit that is not a
//! line terminator, and `i` without `u` folds case with `toUpperCase` rules. Both are cheap
//! to reproduce exactly and awkward to get from a Unicode regex engine.
//!
//! `/regex/`: JavaScript semantics (D8-K3): unanchored, case-sensitive, lookaround allowed.
//! The JS source is translated to the `regex` crate's syntax; only a pattern that needs
//! lookaround is compiled by `fancy-regex`. Differences that the translation handles:
//!
//! * `.` excludes `\n`, `\r`, U+2028 and U+2029 (the `regex` crate's `.` excludes only `\n`).
//! * `\d`, `\w`, `\b` are ASCII; `\s` is JavaScript's whitespace set.
//! * `\/`, `\-` and other identity escapes, a `{` that does not start a quantifier, a stray
//!   `}` or `]`, `[]` and `[^]` mean what they mean in JavaScript.
//! * `(?i)`-style inline flags are a JavaScript syntax error, so they are rejected.
//!
//! What JavaScript accepts that Molt does not, each reported as an error naming the feature
//! rather than silently matching differently: back-references (`\1`, `\k<name>`), and a
//! lookbehind that `fancy-regex` cannot compile. A regex also sees a character outside the
//! Basic Multilingual Plane as one character, where JavaScript (without the `u` flag) sees
//! two UTF-16 units; asset names are practically always BMP text.

use std::fmt::Write as _;

/// A compiled [`AssetPattern`](crate::config::AssetPattern). Opaque so the matcher can
/// change without changing the API.
#[derive(Debug, Clone)]
pub struct PatternMatcher {
    kind: Kind,
}

#[derive(Debug, Clone)]
enum Kind {
    Glob(Vec<Tok>),
    Regex(regex::Regex),
    Fancy(Box<fancy_regex::Regex>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tok {
    /// `*`: any run of code units that are not line terminators.
    Star,
    /// `?`: one such code unit.
    Any,
    /// A literal, already case-canonicalised.
    Lit(u16),
}

impl PatternMatcher {
    /// Whether `asset_name` matches. A `fancy-regex` pattern that exceeds its backtracking
    /// limit counts as not matching (D8-K3): JS would run to the end and might match, so
    /// this is a possible silent mismatch, accepted because asset names are short.
    pub fn is_match(&self, asset_name: &str) -> bool {
        match &self.kind {
            Kind::Glob(toks) => glob_match(toks, asset_name),
            Kind::Regex(re) => re.is_match(asset_name),
            Kind::Fancy(re) => re.is_match(asset_name).unwrap_or(false),
        }
    }
}

/// Compiles a glob or a `/regex/` (git-updater `compilePattern`). `Err` carries a reason for
/// `ConfigProblem::BadAssetPattern` and the chooser's live validation. An empty pattern is
/// `"asset pattern is required"`; an invalid or unsupported regex is a message naming the
/// problem (the text is the engine's, so compare errors by kind, never by text).
pub fn compile(pattern: &str) -> Result<PatternMatcher, String> {
    if pattern.is_empty() {
        return Err("asset pattern is required".to_owned());
    }
    // `pattern.length > 1 && [0] === '/' && [last] === '/'`: at least two characters.
    if pattern.len() > 1 && pattern.starts_with('/') && pattern.ends_with('/') {
        let source = &pattern[1..pattern.len() - 1];
        return compile_regex(source);
    }
    let toks = pattern
        .encode_utf16()
        .map(|u| match u {
            0x2A => Tok::Star,
            0x3F => Tok::Any,
            u => Tok::Lit(canon(u)),
        })
        .collect();
    Ok(PatternMatcher {
        kind: Kind::Glob(toks),
    })
}

// ---------------------------------------------------------------------------------------
// Glob
// ---------------------------------------------------------------------------------------

const fn is_line_terminator(u: u16) -> bool {
    matches!(u, 0x0A | 0x0D | 0x2028 | 0x2029)
}

/// ECMAScript `Canonicalize` for a case-insensitive RegExp without the `u` flag: the
/// single-unit upper-case form, except that a non-ASCII unit never folds to ASCII.
pub(crate) fn canon(u: u16) -> u16 {
    if u < 128 {
        return (u as u8).to_ascii_uppercase() as u16;
    }
    let Some(c) = char::from_u32(u as u32) else {
        return u; // a lone surrogate
    };
    let mut up = c.to_uppercase();
    match (up.next(), up.next()) {
        (Some(cu), None) if (cu as u32) >= 128 && (cu as u32) <= 0xFFFF => cu as u16,
        _ => u,
    }
}

fn glob_match(toks: &[Tok], name: &str) -> bool {
    let units: Vec<u16> = name.encode_utf16().collect();
    // reach[j]: the first i tokens can consume exactly the first j units.
    let mut reach = vec![false; units.len() + 1];
    reach[0] = true;
    for tok in toks {
        let mut next = vec![false; units.len() + 1];
        match tok {
            Tok::Star => {
                // next[j] if reach[j] (consume nothing) or next[j-1] and unit j-1 is
                // not a line terminator (consume one more).
                for j in 0..=units.len() {
                    next[j] =
                        reach[j] || (j > 0 && next[j - 1] && !is_line_terminator(units[j - 1]));
                }
            }
            Tok::Any => {
                for j in 1..=units.len() {
                    next[j] = reach[j - 1] && !is_line_terminator(units[j - 1]);
                }
            }
            Tok::Lit(l) => {
                for j in 1..=units.len() {
                    next[j] = reach[j - 1] && canon(units[j - 1]) == *l;
                }
            }
        }
        reach = next;
    }
    reach[units.len()]
}

/// The positions at which `needle` occurs in `hay` (UTF-16 units, case-insensitive the
/// JavaScript way), left to right without overlap: `String.replace(/needle/gi, ...)`.
pub(crate) fn replace_all_ci(hay: &str, needle: &str, with: &str) -> String {
    let h: Vec<u16> = hay.encode_utf16().collect();
    let n: Vec<u16> = needle.encode_utf16().map(canon).collect();
    let w: Vec<u16> = with.encode_utf16().collect();
    if n.is_empty() {
        return hay.to_owned();
    }
    let mut out: Vec<u16> = Vec::with_capacity(h.len());
    let mut i = 0;
    while i < h.len() {
        if i + n.len() <= h.len()
            && h[i..i + n.len()]
                .iter()
                .zip(&n)
                .all(|(a, b)| canon(*a) == *b)
        {
            out.extend_from_slice(&w);
            i += n.len();
        } else {
            out.push(h[i]);
            i += 1;
        }
    }
    String::from_utf16_lossy(&out)
}

// ---------------------------------------------------------------------------------------
// Regex
// ---------------------------------------------------------------------------------------

fn compile_regex(source: &str) -> Result<PatternMatcher, String> {
    let invalid = |why: String| format!("Invalid regular expression: /{source}/: {why}");
    let first = translate(source, false).map_err(&invalid)?;
    if !first.needs_fancy {
        let re = regex::RegexBuilder::new(&first.out)
            .build()
            .map_err(|e| invalid(e.to_string()))?;
        return Ok(PatternMatcher {
            kind: Kind::Regex(re),
        });
    }
    let second = translate(source, true).map_err(&invalid)?;
    let re = fancy_regex::Regex::new(&second.out).map_err(|e| invalid(e.to_string()))?;
    Ok(PatternMatcher {
        kind: Kind::Fancy(Box::new(re)),
    })
}

struct Translated {
    out: String,
    needs_fancy: bool,
}

/// JavaScript's `\s`, as the body of a class.
const WS_BODY: &str = r"\x{9}-\x{d}\x{20}\x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}";
const WORD_BODY: &str = "A-Za-z0-9_";
const NOT_LT: &str = r"[^\x{a}\x{d}\x{2028}\x{2029}]";
// ASCII word boundaries as lookarounds, for the fancy engine (which has no `(?-u:\b)`).
const WORD_B: &str = "(?:(?<=[A-Za-z0-9_])(?![A-Za-z0-9_])|(?<![A-Za-z0-9_])(?=[A-Za-z0-9_]))";
const WORD_NB: &str = "(?:(?<=[A-Za-z0-9_])(?=[A-Za-z0-9_])|(?<![A-Za-z0-9_])(?![A-Za-z0-9_]))";

fn hex(c: char) -> String {
    format!("\\x{{{:x}}}", c as u32)
}

fn is_hex(c: char) -> bool {
    c.is_ascii_hexdigit()
}

/// What an escape resolves to.
enum Esc {
    /// A single character.
    Char(char),
    /// A class escape (`\d \D \w \W \s \S`), the letter.
    Class(char),
    /// `\b`, `\B`.
    Boundary(char),
}

/// Parses the escape after a backslash at `chars[*i]` (the char after `\`), advancing `*i`
/// past it. `in_class` selects the class-only meanings (`\b` is backspace).
fn escape(chars: &[char], i: &mut usize, in_class: bool) -> Result<Esc, String> {
    let Some(&c) = chars.get(*i) else {
        return Err("\\ at end of pattern".to_owned());
    };
    *i += 1;
    Ok(match c {
        'd' | 'D' | 'w' | 'W' | 's' | 'S' => Esc::Class(c),
        'b' if in_class => Esc::Char('\u{8}'),
        'b' | 'B' if !in_class => Esc::Boundary(c),
        'n' => Esc::Char('\n'),
        'r' => Esc::Char('\r'),
        't' => Esc::Char('\t'),
        'f' => Esc::Char('\u{c}'),
        'v' => Esc::Char('\u{b}'),
        '0' if !chars.get(*i).is_some_and(char::is_ascii_digit) => Esc::Char('\0'),
        '0'..='9' => {
            return Err("back-references and octal escapes are not supported".to_owned());
        }
        'k' if chars.get(*i) == Some(&'<') => {
            return Err("named back-references are not supported".to_owned());
        }
        'x' => {
            if chars.len() >= *i + 2 && is_hex(chars[*i]) && is_hex(chars[*i + 1]) {
                let v = u32::from_str_radix(&chars[*i..*i + 2].iter().collect::<String>(), 16)
                    .map_err(|e| e.to_string())?;
                *i += 2;
                Esc::Char(char::from_u32(v).unwrap_or('\u{fffd}'))
            } else {
                Esc::Char('x')
            }
        }
        'u' => {
            let unit = |at: usize| -> Option<u32> {
                if chars.len() >= at + 4 && chars[at..at + 4].iter().all(|c| is_hex(*c)) {
                    u32::from_str_radix(&chars[at..at + 4].iter().collect::<String>(), 16).ok()
                } else {
                    None
                }
            };
            match unit(*i) {
                None => Esc::Char('u'),
                Some(hi) if (0xD800..0xDC00).contains(&hi) => {
                    // A surrogate pair written as two \u escapes is one character.
                    let lo = (chars.get(*i + 4) == Some(&'\\') && chars.get(*i + 5) == Some(&'u'))
                        .then(|| unit(*i + 6))
                        .flatten()
                        .filter(|lo| (0xDC00..0xE000).contains(lo));
                    match lo {
                        Some(lo) => {
                            *i += 10;
                            let cp = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                            Esc::Char(char::from_u32(cp).unwrap_or('\u{fffd}'))
                        }
                        None => return Err("a lone surrogate escape is not supported".to_owned()),
                    }
                }
                Some(v) if (0xDC00..0xE000).contains(&v) => {
                    return Err("a lone surrogate escape is not supported".to_owned());
                }
                Some(v) => {
                    *i += 4;
                    Esc::Char(char::from_u32(v).unwrap_or('\u{fffd}'))
                }
            }
        }
        'c' => match chars.get(*i) {
            Some(l) if l.is_ascii_alphabetic() => {
                *i += 1;
                Esc::Char(char::from_u32(*l as u32 % 32).unwrap_or('\0'))
            }
            // Annex B: `\c` not followed by a letter is a literal backslash, then `c`.
            _ => {
                *i -= 1;
                Esc::Char('\\')
            }
        },
        // Identity escape of anything else (JavaScript without `u`).
        other => Esc::Char(other),
    })
}

fn class_escape_body(letter: char) -> (String, bool) {
    match letter {
        'd' => ("0-9".to_owned(), false),
        'D' => ("0-9".to_owned(), true),
        'w' => (WORD_BODY.to_owned(), false),
        'W' => (WORD_BODY.to_owned(), true),
        's' => (WS_BODY.to_owned(), false),
        _ => (WS_BODY.to_owned(), true),
    }
}

fn translate(source: &str, fancy: bool) -> Result<Translated, String> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::new();
    let mut needs_fancy = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            '\\' => match escape(&chars, &mut i, false)? {
                Esc::Char(c) => out.push_str(&hex(c)),
                Esc::Class(l) => {
                    let (body, neg) = class_escape_body(l);
                    let _ = write!(out, "[{}{body}]", if neg { "^" } else { "" });
                }
                Esc::Boundary(b) => {
                    if fancy {
                        out.push_str(if b == 'b' { WORD_B } else { WORD_NB });
                    } else {
                        out.push_str(if b == 'b' { r"(?-u:\b)" } else { r"(?-u:\B)" });
                    }
                }
            },
            '.' => out.push_str(NOT_LT),
            '[' => translate_class(&chars, &mut i, &mut out)?,
            ']' => out.push_str(r"\]"),
            '}' => out.push_str(r"\}"),
            '{' => {
                // A quantifier only when it is `{n}`, `{n,}` or `{n,m}`; else a literal.
                let mut j = i;
                let digits = |j: &mut usize| {
                    let s = *j;
                    while chars.get(*j).is_some_and(char::is_ascii_digit) {
                        *j += 1;
                    }
                    *j > s
                };
                let mut ok = digits(&mut j);
                if ok && chars.get(j) == Some(&',') {
                    j += 1;
                    digits(&mut j);
                }
                ok = ok && chars.get(j) == Some(&'}');
                if ok {
                    out.extend(&chars[i - 1..=j]);
                    i = j + 1;
                } else {
                    out.push_str(r"\{");
                }
            }
            '(' => {
                if chars.get(i) == Some(&'?') {
                    let rest = &chars[i + 1..];
                    match rest {
                        [':', ..] => {
                            out.push_str("(?:");
                            i += 2;
                        }
                        ['=', ..] | ['!', ..] => {
                            needs_fancy = true;
                            out.push_str(&format!("(?{}", rest[0]));
                            i += 2;
                        }
                        ['<', '=', ..] | ['<', '!', ..] => {
                            needs_fancy = true;
                            out.push_str(&format!("(?<{}", rest[1]));
                            i += 3;
                        }
                        ['<', ..] => {
                            // A named group: `(?<name>`; the name is validated by the engine.
                            out.push_str("(?<");
                            i += 2;
                        }
                        _ => return Err("invalid group".to_owned()),
                    }
                } else {
                    out.push('(');
                }
            }
            c @ ('*' | '+' | '?' | ')' | '|' | '^' | '$') => out.push(c),
            c => {
                if c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii() || c == ' ' {
                    out.push(c);
                } else {
                    out.push_str(&hex(c));
                }
            }
        }
    }
    Ok(Translated { out, needs_fancy })
}

/// Translates a `[...]` class; `*i` is just past the `[`.
fn translate_class(chars: &[char], i: &mut usize, out: &mut String) -> Result<(), String> {
    let negate = chars.get(*i) == Some(&'^');
    if negate {
        *i += 1;
    }
    // An atom: a single character, or a class escape that cannot be a range end.
    enum Atom {
        Ch(char),
        Set(String),
    }
    let mut body = String::new();
    let mut atoms: Vec<Atom> = Vec::new();
    let mut closed = false;
    while let Some(&c) = chars.get(*i) {
        *i += 1;
        if c == ']' {
            closed = true;
            break;
        }
        let atom = if c == '\\' {
            match escape(chars, i, true)? {
                Esc::Char(c) => Atom::Ch(c),
                Esc::Class(l) => {
                    let (b, neg) = class_escape_body(l);
                    Atom::Set(if neg { format!("[^{b}]") } else { b })
                }
                Esc::Boundary(_) => unreachable!("boundaries are chars inside a class"),
            }
        } else {
            Atom::Ch(c)
        };
        atoms.push(atom);
        // `-` between two atoms (and not before `]`) makes a range, with escaped endpoints.
        if chars.get(*i) == Some(&'-') && chars.get(*i + 1).is_some_and(|n| *n != ']') {
            *i += 1;
            let c2 = chars[*i];
            *i += 1;
            let hi = if c2 == '\\' {
                match escape(chars, i, true)? {
                    Esc::Char(c) => Atom::Ch(c),
                    Esc::Class(l) => {
                        let (b, neg) = class_escape_body(l);
                        Atom::Set(if neg { format!("[^{b}]") } else { b })
                    }
                    Esc::Boundary(_) => unreachable!(),
                }
            } else {
                Atom::Ch(c2)
            };
            match (atoms.pop(), hi) {
                (Some(Atom::Ch(lo)), Atom::Ch(hi)) => {
                    if lo > hi {
                        return Err("range out of order in character class".to_owned());
                    }
                    let _ = write!(body, "{}-{}", hex(lo), hex(hi));
                }
                (Some(lo), hi) => {
                    // `[\d-x]`: the hyphen is a literal (Annex B).
                    atoms.push(lo);
                    atoms.push(Atom::Ch('-'));
                    atoms.push(hi);
                }
                (None, _) => unreachable!(),
            }
        }
        for a in atoms.drain(..) {
            match a {
                Atom::Ch(c) => body.push_str(&hex(c)),
                Atom::Set(s) => body.push_str(&s),
            }
        }
    }
    if !closed {
        return Err("unterminated character class".to_owned());
    }
    // `[]` matches nothing and `[^]` matches everything, which the regex crate cannot spell
    // as an empty class.
    match (body.is_empty(), negate) {
        (true, false) => out.push_str(r"[^\x{0}-\x{10ffff}]"),
        (true, true) => out.push_str(r"[\x{0}-\x{10ffff}]"),
        (false, neg) => {
            let _ = write!(out, "[{}{body}]", if neg { "^" } else { "" });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(p: &str, name: &str) -> bool {
        compile(p).unwrap().is_match(name)
    }

    #[test]
    fn glob_is_anchored_case_insensitive_and_line_terminator_aware() {
        assert!(m("*.ZIP", "a.zip"));
        assert!(!m("a", "ab"));
        assert!(!m("*", "line\nbreak.zip"));
        assert!(m("?", "x"));
        // `?` is one UTF-16 unit, as in JavaScript.
        assert!(!m("a?b", "a\u{1F600}b"));
        assert!(m("a??b", "a\u{1F600}b"));
        // Non-ASCII folds, but never to ASCII.
        assert!(m("\u{c4}*", "\u{e4}x"));
        assert!(!m("k", "\u{212A}"));
    }

    #[test]
    fn regex_translation_keeps_js_meaning() {
        assert!(m(r"/\.deb$/", "a.deb"));
        assert!(!m("/WIN/", "win"));
        assert!(m("//", "anything"));
        assert!(m(r"/^(?!.*arm).*linux.*\.tar\.gz$/", "x-linux.tar.gz"));
        assert!(!m(r"/^(?!.*arm).*linux.*\.tar\.gz$/", "arm-linux.tar.gz"));
        // `.` does not cross a newline in JavaScript.
        assert!(!m("/^a.b$/", "a\nb"));
        assert!(!m("/^a.b$/", "a\rb"));
        assert!(!m("/^a.b$/", "a\u{2028}b"));
        assert!(!m("/^a.b$/", "a\u{2029}b"));
        assert!(m("/^a.b$/", "a\u{85}b"));
        assert!(m(r"/^[^]$/", "\n"));
        assert!(!m("/[]/", "x"));
        assert!(m("/a{1/", "a{1"));
        assert!(m(r"/\bfoo\b/", "a foo b"));
        assert!(m(r"/(?<=a)b/", "ab"));
        assert!(m(r"/(?<=-)\bb/", "a-b"));
        assert!(!m(r"/(?<=a)\bb/", "ab"));
        assert!(m(r"/[\d-x]/", "-"));
        assert!(m(r"/\w+\s\d/", "ab 1"));
    }

    #[test]
    fn invalid_and_unsupported_patterns_are_errors() {
        assert!(compile("").is_err());
        assert!(compile("/(/").is_err());
        assert!(compile(r"/(a)\1/").is_err());
        assert!(compile("/(?i)a/").is_err());
        assert!(compile("/[z-a]/").is_err());
        assert!(compile("/[a/").is_err());
        assert!(compile("/a\\/").is_err());
        assert!(compile("/").is_ok());
    }
}
