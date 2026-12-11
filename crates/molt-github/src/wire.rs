//! GitHub's JSON onto Molt's release types.

use molt_core::Timestamp;
use molt_core::release::{Asset, Digest, Release};
use serde::Deserialize;

/// A release as the REST API writes it. Every field is optional because git-updater reads
/// them loosely (`r.tag_name || ''`, `rel.assets || []`).
#[derive(Debug, Deserialize)]
pub(crate) struct RawRelease {
    tag_name: Option<String>,
    name: Option<String>,
    draft: Option<bool>,
    prerelease: Option<bool>,
    published_at: Option<String>,
    body: Option<String>,
    html_url: Option<String>,
    assets: Option<Vec<RawAsset>>,
}

#[derive(Debug, Deserialize)]
struct RawAsset {
    name: Option<String>,
    size: Option<u64>,
    browser_download_url: Option<String>,
    digest: Option<String>,
}

impl RawRelease {
    pub(crate) fn is_draft(&self) -> bool {
        self.draft.unwrap_or(false)
    }

    pub(crate) fn is_prerelease(&self) -> bool {
        self.prerelease.unwrap_or(false)
    }

    /// `String(r.tag_name || '')`.
    pub(crate) fn tag(&self) -> &str {
        self.tag_name.as_deref().unwrap_or("")
    }

    pub(crate) fn into_release(self) -> Release {
        Release {
            tag: self.tag_name.unwrap_or_default(),
            name: self.name.filter(|n| !n.is_empty()),
            prerelease: self.prerelease.unwrap_or(false),
            draft: self.draft.unwrap_or(false),
            published_at: self.published_at.as_deref().and_then(parse_rfc3339),
            notes: self.body.filter(|b| !b.is_empty()),
            html_url: self.html_url.filter(|u| !u.is_empty()),
            assets: self
                .assets
                .unwrap_or_default()
                .into_iter()
                .map(|a| Asset {
                    name: a.name.unwrap_or_default(),
                    size: a.size.unwrap_or(0),
                    download_url: a.browser_download_url.unwrap_or_default(),
                    // An unsupported algorithm (`sha1:`) reads as "no digest" (D8-F18), so a published
                    // checksums file is used instead of skipping verification.
                    digest: a.digest.and_then(|d| d.parse::<Digest>().ok()),
                })
                .collect(),
        }
    }
}

/// `2026-08-01T12:30:00Z` (or with a `+hh:mm` offset, or fractional seconds) to Unix ms.
pub(crate) fn parse_rfc3339(s: &str) -> Option<Timestamp> {
    let b = s.as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let part = s.get(from..from + len)?;
        if !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') {
        return None;
    }
    if b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (y, mo, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (h, mi, sec) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    let mut i = 19;
    let mut millis = 0i64;
    if b.get(i) == Some(&b'.') {
        let digits = s[i + 1..].bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let frac = &s[i + 1..i + 1 + digits.min(3)];
        millis = frac.parse::<i64>().ok()? * 10i64.pow(3 - frac.len() as u32);
        i += 1 + digits;
    }
    let offset_secs = match s.get(i..)? {
        "Z" | "z" => 0,
        tz if tz.len() == 6
            && matches!(tz.as_bytes()[0], b'+' | b'-')
            && tz.as_bytes()[3] == b':' =>
        {
            let oh: i64 = tz[1..3].parse().ok()?;
            let om: i64 = tz[4..6].parse().ok()?;
            let secs = oh * 3600 + om * 60;
            if tz.starts_with('-') { -secs } else { secs }
        }
        _ => return None,
    };
    let days = days_from_civil(y, mo, d);
    let secs = days * 86_400 + h * 3600 + mi * 60 + sec - offset_secs;
    Some(Timestamp(secs * 1000 + millis))
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_known_instants() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(Timestamp(0)));
        // date -u -d 2026-08-01T12:30:00Z +%s
        assert_eq!(
            parse_rfc3339("2026-08-01T12:30:00Z"),
            Some(Timestamp(1_785_587_400_000))
        );
        assert_eq!(
            parse_rfc3339("2024-02-29T23:59:59.123Z"),
            Some(Timestamp(1_709_251_199_123))
        );
        assert_eq!(
            parse_rfc3339("2026-08-01T14:30:00+02:00"),
            parse_rfc3339("2026-08-01T12:30:00Z")
        );
        assert_eq!(parse_rfc3339("not a date"), None);
        assert_eq!(parse_rfc3339("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_rfc3339("2026-08-01T12:30:00"), None);
    }
}
