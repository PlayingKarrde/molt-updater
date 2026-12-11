//! Hashing a downloaded file and comparing it with the expected digest.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use molt_core::MoltError;
use molt_core::release::{DigestAlgo, Verification};
use sha2::{Sha256, Sha512};

use crate::Expected;

/// Shown in Activity when nothing could be verified (git-updater: "no digest from GitHub;
/// checksum skipped").
pub const SKIPPED_NO_DIGEST: &str = "no digest from GitHub; checksum skipped";

/// Hash a downloaded file and compare. `Ok(Verification)` records the method;
/// a mismatch is `VerificationFailed`. With no digest it returns `Skipped` (logged as a
/// warning, not a failure: git-updater parity).
///
/// Streams the file (git-updater reads it whole). Blocking: call it from `spawn_blocking`
/// for a large file.
pub fn verify_file(path: &Path, expected: Option<&Expected>) -> Result<Verification, MoltError> {
    let Some(expected) = expected else {
        return Ok(Verification::Skipped {
            why: SKIPPED_NO_DIGEST.to_owned(),
        });
    };
    let algo = expected.digest.algo;
    let actual = hash_file(path, algo).map_err(|e| MoltError::Io {
        op: "read the download to verify it".to_owned(),
        path: path.display().to_string(),
        detail: e.to_string(),
    })?;
    // `Digest::hex` is lowercase; `hash_file` returns lowercase too.
    if actual != expected.digest.hex {
        return Err(MoltError::VerificationFailed {
            algo,
            expected: expected.digest.hex.chars().take(12).collect(),
            actual: actual.chars().take(12).collect(),
        });
    }
    Ok(match &expected.checksums_file {
        None => Verification::Digest { algo },
        Some(file) => Verification::ChecksumsFile {
            algo,
            file: file.clone(),
        },
    })
}

/// Lowercase hex of the file's hash.
pub fn hash_file(path: &Path, algo: DigestAlgo) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    match algo {
        DigestAlgo::Sha256 => hash_reader::<Sha256>(&mut file),
        DigestAlgo::Sha512 => hash_reader::<Sha512>(&mut file),
    }
}

fn hash_reader<D: sha2::Digest>(r: &mut impl Read) -> std::io::Result<String> {
    let mut hasher = D::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(to_hex(&hasher.finalize()))
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 15) as usize] as char);
    }
    s
}
