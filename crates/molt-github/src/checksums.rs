//! Finding an asset's hash in a release's checksums file (git-updater
//! `fetchChecksumFromRelease`).

use std::sync::LazyLock;

use molt_core::release::{Asset, Digest, DigestAlgo};
use regex::Regex;

use crate::MAX_SUMS_BYTES;

/// `/(sha(256|512)[-_.]?sums?|checksums?)(\.txt)?$|\.(sha256|sha512)$/i`
static SUMS_FILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(sha(256|512)[-_.]?sums?|checksums?)(\.txt)?$|\.(sha256|sha512)$")
        .expect("static pattern")
});

/// `/\.(sha256|sha512)$/i`: a per-asset checksum file.
static PER_ASSET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.(sha256|sha512)$").expect("static pattern"));

/// The release assets that may hold `asset_name`'s hash, in release order: named like a
/// checksums file, small enough, and, for `<name>.sha256`-style files, belonging to this asset.
pub fn checksum_candidates<'a>(assets: &'a [Asset], asset_name: &str) -> Vec<&'a Asset> {
    let want = asset_name.to_lowercase();
    assets
        .iter()
        .filter(|a| {
            SUMS_FILE.is_match(&a.name)
                && a.size <= MAX_SUMS_BYTES
                && (!PER_ASSET.is_match(&a.name) || a.name.to_lowercase().starts_with(&want))
        })
        .collect()
}

/// JavaScript's whitespace set (`\s`, `String.prototype.trim`); Rust's `char::is_whitespace`
/// differs at U+FEFF and U+0085.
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

/// `path.basename` on either separator (git-updater runs on Windows too).
fn basename(s: &str) -> &str {
    let s = s.trim_end_matches(['/', '\\']);
    s.rsplit(['/', '\\']).next().unwrap_or(s)
}

/// The leading run of hex digits, if it is exactly 64 or 128 long, as a digest. Returns the
/// digest and what follows the run.
fn leading_digest(s: &str) -> Option<(Digest, &str)> {
    let n = s.bytes().take_while(u8::is_ascii_hexdigit).count();
    let algo = match n {
        64 => DigestAlgo::Sha256,
        128 => DigestAlgo::Sha512,
        _ => return None,
    };
    Some((
        Digest {
            algo,
            hex: s[..n].to_ascii_lowercase(),
        },
        &s[n..],
    ))
}

/// Pure: find `asset_name`'s hash in a checksums file's text. Lines are `<hex>  <name>` or
/// `<hex> *<name>`; a per-asset `.sha256` file may be a bare hex (git-updater
/// `fetchChecksumFromRelease`).
///
/// The name is compared by basename, ASCII-insensitively like JavaScript's `toLowerCase` for
/// the names releases use. The first matching line wins.
pub fn parse_checksums(text: &str, sums_file: &str, asset_name: &str) -> Option<Digest> {
    let want = asset_name.to_lowercase();
    // A leading BOM is dropped by `Response.text()`.
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    for line in text.split('\n') {
        let line = line.trim_matches(is_js_space);
        // /^([a-f0-9]{64}|[a-f0-9]{128})\s+\*?(.+)$/i
        let Some((digest, rest)) = leading_digest(line) else {
            continue;
        };
        let after = rest.trim_start_matches(is_js_space);
        if after.len() == rest.len() {
            continue; // `\s+` needs at least one space
        }
        let name = after.strip_prefix('*').unwrap_or(after);
        if name.is_empty() {
            continue; // `(.+)`
        }
        if basename(name.trim_matches(is_js_space)).to_lowercase() == want {
            return Some(digest);
        }
    }
    // /^([a-f0-9]{64}|[a-f0-9]{128})\b/i on the whole text, for `<asset>.sha256` files only.
    if PER_ASSET.is_match(sums_file) {
        let trimmed = text.trim_matches(is_js_space);
        if let Some((digest, rest)) = leading_digest(trimmed) {
            let boundary = rest
                .chars()
                .next()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
            if boundary {
                return Some(digest);
            }
        }
    }
    None
}
