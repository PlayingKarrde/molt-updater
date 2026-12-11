//! Checksums files and `verify_file`.
//!
//! The expected values in `parse_checksums_cases` were produced by running the parsing
//! lines of git-updater's `fetchChecksumFromRelease` (`src/github.js` at `e91c02d`) on the
//! same inputs.

mod common;

use std::io::Write;

use common::*;
use molt_core::MoltError;
use molt_core::release::{Asset, Digest, DigestAlgo, Release, Verification};
use molt_github::{
    Expected, GithubClient, MAX_SUMS_BYTES, ReleaseSource, SKIPPED_NO_DIGEST, checksum_candidates,
    hash_file, parse_checksums, verify_file,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn d(algo: DigestAlgo, ch: char) -> Option<Digest> {
    let n = if algo == DigestAlgo::Sha256 { 64 } else { 128 };
    Some(Digest {
        algo,
        hex: ch.to_string().repeat(n),
    })
}

#[test]
fn parse_checksums_cases() {
    use DigestAlgo::{Sha256, Sha512};
    let h = "a".repeat(64);
    let g = "B".repeat(64);
    let s = "c".repeat(128);
    // (text, checksums file name, asset name, expected). `None` is what git-updater returns
    // as `null`.
    let cases: Vec<(String, &str, &str, Option<Digest>)> = vec![
        (
            format!("{h}  app.zip\n"),
            "SHA256SUMS",
            "app.zip",
            d(Sha256, 'a'),
        ),
        (
            format!("{h} *app.zip\n"),
            "SHA256SUMS",
            "app.zip",
            d(Sha256, 'a'),
        ),
        (
            format!("{h}  ./dist/app.zip\n"),
            "SHA256SUMS",
            "app.zip",
            d(Sha256, 'a'),
        ),
        // Upper-case hex is lowered; the name compares case-insensitively.
        (
            format!("{g}  app.zip\n"),
            "SHA256SUMS",
            "APP.zip",
            d(Sha256, 'b'),
        ),
        (
            format!("{s}  app.zip\n"),
            "SHA512SUMS",
            "app.zip",
            d(Sha512, 'c'),
        ),
        (
            format!("{h}  other.zip\n{g}  app.zip\n"),
            "SHA256SUMS",
            "app.zip",
            d(Sha256, 'b'),
        ),
        // The first matching line wins.
        (
            format!("{h}  app.zip\n{g}  app.zip\n"),
            "SHA256SUMS",
            "app.zip",
            d(Sha256, 'a'),
        ),
        (format!("{h}  other.zip\n"), "SHA256SUMS", "app.zip", None),
        // A bare hash counts only in a per-asset .sha256/.sha512 file.
        (
            format!("{h}\n"),
            "app.zip.sha256",
            "app.zip",
            d(Sha256, 'a'),
        ),
        (
            format!("{h}\n"),
            "app.zip.SHA256",
            "app.zip",
            d(Sha256, 'a'),
        ),
        (
            format!("{s}\n"),
            "app.zip.sha512",
            "app.zip",
            d(Sha512, 'c'),
        ),
        (format!("{h}\n"), "SHA256SUMS", "app.zip", None),
        // ... even when the line names another file (the bare rule reads the first token).
        (
            format!("{h}  app.zip"),
            "app.zip.sha256",
            "zzz",
            d(Sha256, 'a'),
        ),
        // Wrong lengths, glued tokens and no separator are not hashes.
        (format!("{h}_x\n"), "app.zip.sha256", "app.zip", None),
        (format!("{h}x  app.zip\n"), "SHA256SUMS", "app.zip", None),
        (
            format!("{}  app.zip\n", "a".repeat(63)),
            "SHA256SUMS",
            "app.zip",
            None,
        ),
        (
            format!("{}  app.zip\n", "a".repeat(70)),
            "SHA256SUMS",
            "app.zip",
            None,
        ),
        (format!("{h}app.zip\n"), "SHA256SUMS", "app.zip", None),
        // Whitespace, a BOM and CRLF are tolerated.
        (
            format!("\u{feff}{h}  app.zip\r\n"),
            "SHA256SUMS",
            "app.zip",
            d(Sha256, 'a'),
        ),
        (
            format!("  {h}  app.zip  \n"),
            "SHA256SUMS",
            "app.zip",
            d(Sha256, 'a'),
        ),
        (
            format!("{h} \t * app.zip\n"),
            "SHA256SUMS",
            "app.zip",
            d(Sha256, 'a'),
        ),
        (format!("{h} \n"), "SHA256SUMS", "app.zip", None),
        (format!("{h}  *\n"), "SHA256SUMS", "app.zip", None),
        // path.basename drops a trailing slash.
        (
            format!("{h}  sub/dir/\n"),
            "SHA256SUMS",
            "dir",
            d(Sha256, 'a'),
        ),
    ];
    assert_eq!(cases.len(), 24);
    for (i, (text, sums, asset, want)) in cases.iter().enumerate() {
        assert_eq!(
            &parse_checksums(text, sums, asset),
            want,
            "case {i}: {text:?}"
        );
    }
}

#[test]
fn parse_checksums_reads_windows_paths_too() {
    // Node's `path.basename` splits on `\` only on Windows, where git-updater mostly runs.
    // Molt accepts both on every OS, so a SHA256SUMS written on Windows reads the same anywhere.
    let h = "a".repeat(64);
    assert_eq!(
        parse_checksums(&format!("{h}  dist\\App.ZIP\r\n"), "SHA256SUMS", "app.zip"),
        d(DigestAlgo::Sha256, 'a')
    );
}

fn asset(name: &str, size: u64, url: &str) -> Asset {
    Asset {
        name: name.to_owned(),
        size,
        download_url: url.to_owned(),
        digest: None,
    }
}

fn release(assets: Vec<Asset>) -> Release {
    Release {
        tag: "v1".into(),
        name: None,
        prerelease: false,
        draft: false,
        published_at: None,
        notes: None,
        html_url: None,
        assets,
    }
}

#[test]
fn candidates_are_checksums_files_that_belong_to_the_asset() {
    let assets = vec![
        asset("app.zip", 5, "u"),
        asset("SHA256SUMS", 100, "u"),
        asset("SHA256SUMS.txt", 100, "u"),
        asset("sha512-sums.txt", 100, "u"),
        asset("checksums.txt", 100, "u"),
        asset("app-1.0-checksum", 100, "u"),
        asset("app.zip.sha256", 100, "u"),
        asset("APP.ZIP.SHA512", 100, "u"),
        asset("other.zip.sha256", 100, "u"), // someone else's
        asset("SHA256SUMS.asc", 100, "u"),   // a signature, not a list
        asset("big-checksums.txt", MAX_SUMS_BYTES + 1, "u"),
        asset("sha256sum", 100, "u"),
    ];
    let names: Vec<&str> = checksum_candidates(&assets, "app.zip")
        .into_iter()
        .map(|a| a.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "SHA256SUMS",
            "SHA256SUMS.txt",
            "sha512-sums.txt",
            "checksums.txt",
            "app-1.0-checksum",
            "app.zip.sha256",
            "APP.ZIP.SHA512",
            "sha256sum"
        ]
    );
    // A file of exactly 1 MB is still fine.
    let edge = vec![asset("SHA256SUMS", MAX_SUMS_BYTES, "u")];
    assert_eq!(checksum_candidates(&edge, "x").len(), 1);
}

async fn mount_file(server: &MockServer, p: &str, status: u16, body: &str) {
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(ResponseTemplate::new(status).set_body_string(body))
        .mount(server)
        .await;
}

fn sums_client(server: &MockServer) -> GithubClient {
    client(&server.uri())
}

#[tokio::test]
async fn checksum_from_release_reads_the_sums_file() {
    let server = MockServer::start().await;
    let h = "ab".repeat(32);
    mount_file(
        &server,
        "/sums",
        200,
        &format!("{}  other.zip\n{h}  app.zip\n", "cd".repeat(32)),
    )
    .await;
    let rel = release(vec![
        asset("app.zip", 5, &format!("{}/app", server.uri())),
        asset("SHA256SUMS", 80, &format!("{}/sums", server.uri())),
    ]);
    let got = sums_client(&server)
        .checksum_from_release(&rel, "app.zip")
        .await
        .expect("ok")
        .expect("found");
    assert_eq!(got.digest.to_string(), format!("sha256:{h}"));
    assert_eq!(got.checksums_file.as_deref(), Some("SHA256SUMS"));
}

#[tokio::test]
async fn checksum_from_release_reads_a_bare_per_asset_file() {
    let server = MockServer::start().await;
    let h = "12".repeat(64);
    mount_file(&server, "/one", 200, &format!("{h}\n")).await;
    let rel = release(vec![asset(
        "app.zip.sha512",
        129,
        &format!("{}/one", server.uri()),
    )]);
    let got = sums_client(&server)
        .checksum_from_release(&rel, "app.zip")
        .await
        .expect("ok")
        .expect("found");
    assert_eq!(got.digest.algo, DigestAlgo::Sha512);
    assert_eq!(got.checksums_file.as_deref(), Some("app.zip.sha512"));
}

#[tokio::test]
async fn checksum_from_release_skips_failing_candidates_and_moves_on() {
    let server = MockServer::start().await;
    let h = "ef".repeat(32);
    mount_file(&server, "/gone", 404, "").await;
    mount_file(&server, "/nolist", 200, "no hashes here\n").await;
    mount_file(&server, "/good", 200, &format!("{h}  app.zip\n")).await;
    let u = |p: &str| format!("{}{p}", server.uri());
    let rel = release(vec![
        asset("SHA256SUMS", 10, &u("/gone")),
        asset("checksums.txt", 10, &u("/nolist")),
        asset("SHA256SUMS.txt", 10, &u("/unreachable-host-is-skipped-too")),
        asset("sha256sum", 10, &u("/good")),
    ]);
    let got = sums_client(&server)
        .checksum_from_release(&rel, "app.zip")
        .await
        .expect("ok")
        .expect("found");
    assert_eq!(got.checksums_file.as_deref(), Some("sha256sum"));
}

#[tokio::test]
async fn checksum_from_release_returns_none_when_there_is_nothing() {
    let server = MockServer::start().await;
    let c = sums_client(&server);
    assert_eq!(
        c.checksum_from_release(&release(vec![asset("app.zip", 1, "u")]), "app.zip")
            .await
            .expect("ok"),
        None
    );
    // A candidate that names another asset's hash gives none either.
    mount_file(
        &server,
        "/sums",
        200,
        &format!("{}  zzz.zip\n", "ab".repeat(32)),
    )
    .await;
    let rel = release(vec![asset(
        "SHA256SUMS",
        10,
        &format!("{}/sums", server.uri()),
    )]);
    assert_eq!(
        c.checksum_from_release(&rel, "app.zip").await.expect("ok"),
        None
    );
}

#[tokio::test]
async fn checksum_from_release_does_not_trust_a_listed_size() {
    // The API says 10 bytes; the server sends well over the 1 MB cap. Not read in full.
    // The file does name the asset, past the cap, so `None` proves the cap stopped the read
    // (R2: without that line the assertion held even with no cap at all).
    let server = MockServer::start().await;
    let h = "ab".repeat(32);
    mount_file(
        &server,
        "/sums",
        200,
        &format!(
            "{}\n{h}  app.zip\n",
            "x".repeat(MAX_SUMS_BYTES as usize + 10)
        ),
    )
    .await;
    let rel = release(vec![asset(
        "SHA256SUMS",
        10,
        &format!("{}/sums", server.uri()),
    )]);
    assert_eq!(
        sums_client(&server)
            .checksum_from_release(&rel, "app.zip")
            .await
            .expect("ok"),
        None
    );
}

// ---- verify_file -----------------------------------------------------------------------

fn file_with(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let p = dir.path().join("f.bin");
    std::fs::File::create(&p)
        .and_then(|mut f| f.write_all(bytes))
        .expect("write");
    (dir, p)
}

fn expected(hex: String, algo: DigestAlgo, sums: Option<&str>) -> Expected {
    Expected {
        digest: Digest { algo, hex },
        checksums_file: sums.map(str::to_owned),
    }
}

#[test]
fn verify_file_accepts_a_matching_sha256_digest() {
    let (_dir, p) = file_with(b"hello molt");
    let want = expected(sha256_hex(b"hello molt"), DigestAlgo::Sha256, None);
    assert_eq!(
        verify_file(&p, Some(&want)).expect("ok"),
        Verification::Digest {
            algo: DigestAlgo::Sha256
        }
    );
}

#[test]
fn verify_file_records_the_checksums_file_when_that_was_the_source() {
    let (_dir, p) = file_with(b"hello molt");
    let want = expected(
        sha256_hex(b"hello molt"),
        DigestAlgo::Sha256,
        Some("SHA256SUMS"),
    );
    assert_eq!(
        verify_file(&p, Some(&want)).expect("ok"),
        Verification::ChecksumsFile {
            algo: DigestAlgo::Sha256,
            file: "SHA256SUMS".into()
        }
    );
}

#[test]
fn verify_file_checks_sha512_too() {
    let (_dir, p) = file_with(b"hello molt");
    let hex = hash_file(&p, DigestAlgo::Sha512).expect("hash");
    assert_eq!(hex.len(), 128);
    let ok = expected(hex.clone(), DigestAlgo::Sha512, None);
    assert!(verify_file(&p, Some(&ok)).is_ok());
    let mut bad = hex;
    bad.replace_range(0..2, if bad.starts_with("00") { "11" } else { "00" });
    let err = verify_file(&p, Some(&expected(bad, DigestAlgo::Sha512, None))).unwrap_err();
    assert!(matches!(
        err,
        MoltError::VerificationFailed {
            algo: DigestAlgo::Sha512,
            ..
        }
    ));
}

#[test]
fn verify_file_mismatch_is_typed_and_reports_twelve_characters_of_each() {
    let (_dir, p) = file_with(b"hello molt");
    let actual = sha256_hex(b"hello molt");
    let want = expected("1".repeat(64), DigestAlgo::Sha256, None);
    let err = verify_file(&p, Some(&want)).unwrap_err();
    assert_eq!(
        err,
        MoltError::VerificationFailed {
            algo: DigestAlgo::Sha256,
            expected: "1".repeat(12),
            actual: actual[..12].to_owned(),
        }
    );
    assert!(
        err.to_string()
            .starts_with("checksum mismatch (expected 111111111111…, got ")
    );
}

#[test]
fn verify_file_known_vectors() {
    // sha256("") and sha256("abc"), from FIPS 180-2.
    let (_d, empty) = file_with(b"");
    assert_eq!(
        hash_file(&empty, DigestAlgo::Sha256).expect("hash"),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let (_d2, abc) = file_with(b"abc");
    assert_eq!(
        hash_file(&abc, DigestAlgo::Sha256).expect("hash"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn verify_file_hashes_files_larger_than_its_buffer() {
    let big = vec![0x5au8; 3 * 64 * 1024 + 17];
    let (_dir, p) = file_with(&big);
    let want = expected(sha256_hex(&big), DigestAlgo::Sha256, None);
    assert!(verify_file(&p, Some(&want)).is_ok());
}

#[test]
fn verify_file_with_no_digest_is_skipped_with_a_note_not_an_error() {
    // git-updater: "no digest from GitHub; checksum skipped". The path need not exist.
    let r = verify_file(std::path::Path::new("/any/path"), None).expect("skipped");
    assert_eq!(
        r,
        Verification::Skipped {
            why: SKIPPED_NO_DIGEST.into()
        }
    );
    assert!(SKIPPED_NO_DIGEST.contains("skipped"));
}

#[test]
fn verify_file_missing_file_is_an_io_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let want = expected("1".repeat(64), DigestAlgo::Sha256, None);
    let err = verify_file(&dir.path().join("nope"), Some(&want)).unwrap_err();
    assert!(matches!(err, MoltError::Io { .. }), "{err:?}");
}
