//! Streaming downloads: progress, redirects, retries, the size cap, cancellation.

mod common;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use molt_core::MoltError;
use molt_core::release::Asset;
use molt_github::{DownloadProgress, GithubClient, MAX_DOWNLOAD_BYTES, ReleaseSource};
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn asset(name: &str, url: String) -> Asset {
    Asset {
        name: name.to_owned(),
        size: 0,
        download_url: url,
        digest: None,
    }
}

fn no_progress(_: DownloadProgress) {}

fn small_cap_client(cap: u64) -> GithubClient {
    GithubClient::builder(config("http://127.0.0.1:9"))
        .env_token(None)
        .retry_base_delay(Duration::from_millis(1))
        .max_download_bytes(cap)
        .build()
        .expect("client")
}

#[tokio::test]
async fn streams_to_the_file_and_reports_progress() {
    let body: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/dl/app.zip"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join("app.zip");
    let seen = Mutex::new(Vec::new());
    let n = client(&server.uri())
        .download(
            &asset("app.zip", format!("{}/dl/app.zip", server.uri())),
            &dest,
            &|p| seen.lock().unwrap().push(p),
            &CancellationToken::new(),
        )
        .await
        .expect("download");
    assert_eq!(n, body.len() as u64);
    assert_eq!(std::fs::read(&dest).expect("file"), body);

    let seen = seen.into_inner().unwrap();
    assert_eq!(
        seen.first(),
        Some(&DownloadProgress {
            bytes: 0,
            total: Some(300_000)
        })
    );
    assert_eq!(seen.last().map(|p| p.bytes), Some(300_000));
    assert!(
        seen.len() >= 3,
        "expected several events, got {}",
        seen.len()
    );
    assert!(seen.windows(2).all(|w| w[0].bytes <= w[1].bytes));
    assert!(seen.iter().all(|p| p.total == Some(300_000)));
}

#[tokio::test]
async fn follows_redirects_to_the_real_file() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/dl/app.zip"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{}/cdn/blob", server.uri())),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/cdn/blob"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"payload".to_vec()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join("app.zip");
    let n = client(&server.uri())
        .download(
            &asset("app.zip", format!("{}/dl/app.zip", server.uri())),
            &dest,
            &no_progress,
            &CancellationToken::new(),
        )
        .await
        .expect("download");
    assert_eq!(n, 7);
    assert_eq!(std::fs::read(&dest).expect("file"), b"payload");
}

#[tokio::test]
async fn the_token_is_never_sent_with_a_download() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"x".to_vec()))
        .mount(&server)
        .await;
    let c = client(&server.uri());
    c.set_token(Some(token("secret-token")));
    let dir = tempfile::tempdir().expect("tempdir");
    c.download(
        &asset("a", format!("{}/dl/a", server.uri())),
        &dir.path().join("a"),
        &no_progress,
        &CancellationToken::new(),
    )
    .await
    .expect("download");
    let requests = server.received_requests().await.expect("requests");
    assert_eq!(requests.len(), 1);
    assert!(requests[0].headers.get("authorization").is_none());
    assert_eq!(
        requests[0]
            .headers
            .get("user-agent")
            .map(|v| v.to_str().unwrap()),
        Some(UA)
    );
}

#[tokio::test]
async fn a_failed_status_is_download_failed_and_leaves_nothing_behind() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1) // not retried
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join("a");
    let err = client(&server.uri())
        .download(
            &asset("a", format!("{}/dl/a", server.uri())),
            &dest,
            &no_progress,
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            MoltError::DownloadFailed {
                status: Some(404),
                ..
            }
        ),
        "{err:?}"
    );
    assert!(!dest.exists());
}

#[tokio::test]
async fn a_connection_cut_mid_body_is_retried_and_overwrites_the_partial_file() {
    let full: Vec<u8> = (0..100u8).collect();
    let server = raw_server(vec![
        Conn::Reply(http_bytes(100, &full[..10])), // promises 100, sends 10, hangs up
        Conn::Reply(http_bytes(100, &full)),
    ])
    .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join("a");
    let events = Mutex::new(Vec::new());
    let n = client(&server.base)
        .download(
            &asset("a", format!("{}/a", server.base)),
            &dest,
            &|p| events.lock().unwrap().push(p.bytes),
            &CancellationToken::new(),
        )
        .await
        .expect("download after a retry");
    assert_eq!(n, 100);
    assert_eq!(std::fs::read(&dest).expect("file"), full);
    assert_eq!(server.accepted(), 2);
    // The second try starts again from 0.
    assert!(
        events
            .into_inner()
            .unwrap()
            .iter()
            .filter(|b| **b == 0)
            .count()
            >= 2
    );
}

#[tokio::test]
async fn gives_up_after_three_tries_and_removes_the_partial_file() {
    let cut = || Conn::Reply(http_bytes(100, &[1, 2, 3]));
    let server = raw_server(vec![cut(), cut(), cut(), cut()]).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join("a");
    let err = client(&server.base)
        .download(
            &asset("a", format!("{}/a", server.base)),
            &dest,
            &no_progress,
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, MoltError::Network { .. }), "{err:?}");
    assert_eq!(server.accepted(), 3);
    assert!(!dest.exists());
}

#[tokio::test]
async fn a_declared_size_over_the_cap_is_refused_before_any_bytes_are_written() {
    let server = raw_server(vec![Conn::ReplyThenStall(http_bytes(1000, b""))]).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join("big");
    let err = small_cap_client(500)
        .download(
            &asset("big.zip", format!("{}/big", server.base)),
            &dest,
            &no_progress,
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert_eq!(
        err,
        MoltError::AssetTooLarge {
            file: "big.zip".into(),
            bytes: 1000,
            cap: 500
        }
    );
    assert!(!dest.exists());
}

#[tokio::test]
async fn a_body_that_outgrows_the_cap_without_a_declared_size_is_stopped() {
    // Chunked, so there is no Content-Length to check up front: 3 chunks of 300 bytes.
    let mut resp =
        b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n".to_vec();
    for _ in 0..3 {
        resp.extend_from_slice(b"12c\r\n");
        resp.extend_from_slice(&[7u8; 300]);
        resp.extend_from_slice(b"\r\n");
    }
    resp.extend_from_slice(b"0\r\n\r\n");
    let server = raw_server(vec![Conn::Reply(resp)]).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join("big");
    let err = small_cap_client(500)
        .download(
            &asset("big.zip", format!("{}/big", server.base)),
            &dest,
            &no_progress,
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, MoltError::AssetTooLarge { cap: 500, bytes, .. } if bytes > 500),
        "{err:?}"
    );
    assert!(!dest.exists());
}

#[tokio::test]
async fn the_cap_is_500_mb_and_cannot_be_raised() {
    assert_eq!(MAX_DOWNLOAD_BYTES, 500 * 1024 * 1024);
    let server = raw_server(vec![Conn::ReplyThenStall(http_bytes(
        (MAX_DOWNLOAD_BYTES + 1) as usize,
        b"",
    ))])
    .await;
    let dir = tempfile::tempdir().expect("tempdir");
    // Asking for a bigger cap changes nothing.
    let c = GithubClient::builder(config(&server.base))
        .max_download_bytes(u64::MAX)
        .build()
        .expect("client");
    let err = c
        .download(
            &asset("huge", format!("{}/huge", server.base)),
            &dir.path().join("huge"),
            &no_progress,
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert_eq!(
        err,
        MoltError::AssetTooLarge {
            file: "huge".into(),
            bytes: MAX_DOWNLOAD_BYTES + 1,
            cap: MAX_DOWNLOAD_BYTES
        }
    );
}

#[tokio::test]
async fn cancelling_mid_download_returns_cancelled_and_removes_the_file() {
    let server = raw_server(vec![Conn::ReplyThenStall(http_bytes(1000, &[9u8; 10]))]).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join("a");
    let cancel = CancellationToken::new();
    let got = Arc::new(AtomicU64::new(0));
    let c = Arc::new(client(&server.base));

    let task = {
        let (cancel, got, c) = (cancel.clone(), got.clone(), c.clone());
        let a = asset("a", format!("{}/a", server.base));
        let dest = dest.clone();
        tokio::spawn(async move {
            c.download(
                &a,
                &dest,
                &|p| got.store(p.bytes, Ordering::SeqCst),
                &cancel,
            )
            .await
        })
    };
    // Wait until some bytes have arrived, so the cancel lands mid-stream.
    for _ in 0..500 {
        if got.load(Ordering::SeqCst) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(got.load(Ordering::SeqCst), 10, "bytes should have arrived");
    assert!(dest.exists(), "partial file exists while downloading");
    cancel.cancel();
    let err = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("prompt cancel")
        .expect("join")
        .unwrap_err();
    assert_eq!(err, MoltError::Cancelled);
    assert!(!dest.exists());
}

#[tokio::test]
async fn cancelling_before_the_start_does_nothing_at_all() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let cancel = CancellationToken::new();
    cancel.cancel();
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join("a");
    let err = client(&server.uri())
        .download(
            &asset("a", format!("{}/a", server.uri())),
            &dest,
            &no_progress,
            &cancel,
        )
        .await
        .unwrap_err();
    assert_eq!(err, MoltError::Cancelled);
    assert!(!dest.exists());
}

#[tokio::test]
async fn an_unwritable_destination_is_an_io_error_not_a_network_retry() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"x".to_vec()))
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join("missing-folder").join("a");
    let err = client(&server.uri())
        .download(
            &asset("a", format!("{}/a", server.uri())),
            &dest,
            &no_progress,
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, MoltError::Io { .. }), "{err:?}");
}
