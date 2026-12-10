//! Releases and assets as Molt sees them, independent of the forge.
//!
//! `molt-github` maps GitHub's JSON onto these (`tag_name` → `tag`,
//! `browser_download_url` → `download_url`, `digest` → `digest`). Another
//! `ReleaseSource` would map its own.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::Timestamp;

/// Which release a lookup wants (git-updater: `getLatestRelease(owner, repo, { prerelease,
/// tagPrefix })`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseQuery {
    /// Newest non-draft release, prereleases included; else `/releases/latest`.
    #[serde(default)]
    pub prerelease: bool,
    /// Only releases whose tag starts with this (pages through up to 500 releases).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag_prefix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    /// The raw tag (`v1.2.3`, `desktop-v2025.1.0`, `release-2026-08`).
    pub tag: String,
    /// The release title, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub draft: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<Timestamp>,
    /// Release notes, Markdown as published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// The release's web page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_url: Option<String>,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub name: String,
    #[serde(default)]
    pub size: u64,
    pub download_url: String,
    /// GitHub's own digest for the file, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<Digest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DigestAlgo {
    Sha256,
    Sha512,
}

/// An expected hash. Serialized as GitHub writes it: `"sha256:<hex>"`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Digest {
    pub algo: DigestAlgo,
    /// Lowercase hex.
    pub hex: String,
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let algo = match self.algo {
            DigestAlgo::Sha256 => "sha256",
            DigestAlgo::Sha512 => "sha512",
        };
        write!(f, "{algo}:{}", self.hex)
    }
}

impl FromStr for Digest {
    type Err = String;
    /// `sha256:<64 hex>` or `sha512:<128 hex>`. Anything else is unsupported, which
    /// git-updater logs as "unsupported digest; skipped" rather than failing.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (algo, hex) = s
            .split_once(':')
            .ok_or_else(|| format!("unsupported digest \"{s}\""))?;
        let (algo, len) = match algo {
            "sha256" => (DigestAlgo::Sha256, 64),
            "sha512" => (DigestAlgo::Sha512, 128),
            _ => return Err(format!("unsupported digest \"{s}\"")),
        };
        if hex.len() != len || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("unsupported digest \"{s}\""));
        }
        Ok(Digest {
            algo,
            hex: hex.to_ascii_lowercase(),
        })
    }
}

impl Serialize for Digest {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Digest {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// How a download was checked; recorded in Activity (PLAN §4.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "method",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Verification {
    /// GitHub's asset digest.
    Digest { algo: DigestAlgo },
    /// A checksums file in the release (`SHA256SUMS`, `<asset>.sha256`, …).
    ChecksumsFile { algo: DigestAlgo, file: String },
    /// Neither was available; logged as a warning, not a failure (git-updater parity).
    Skipped { why: String },
}
