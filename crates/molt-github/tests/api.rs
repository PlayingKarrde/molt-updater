//! `src/github.js` behaviour against a local mock server: the port of
//! `test/github.test.js`, plus what Molt adds (typed errors, ETag cache, quota tracking).
//!
//! Mapping of the JavaScript tests, by their names:
//!   403 remaining 0              -> `primary_rate_limit_without_token`
//!   403 with retry-after         -> `secondary_rate_limit_*`
//!   network failure names host   -> `network_failure_names_host_and_cause`
//!   retries a transient error    -> `transient_network_error_is_retried`
//!   HTTP 404 not retried         -> `http_404_is_not_retried`
//!   TLS cert error not retried   -> `tls.rs`
//!   setFetch                     -> not applicable (no injected fetch; the OS trust store
//!                                   is built in), see `tls.rs`
//!   tagPrefix (4 tests)          -> `tag_prefix_*`
//!   verifyDigest skips           -> `verify.rs`
//!   setToken Bearer header       -> `token_is_sent_as_bearer_to_the_api`
//!   401 with a token             -> `bad_token_*`
//!   rateLimit candidate token    -> `quota_tests_a_candidate_token_without_adopting_it`

mod common;

use std::sync::Arc;

use common::*;
use molt_core::error::{NoReleasesReason, RateLimitKind, TokenSource};
use molt_core::release::ReleaseQuery;
use molt_core::{MoltError, RepoRef, Timestamp};
use molt_github::{MemoryEtagCache, Quota, ReleaseSource};
use serde_json::json;
use wiremock::matchers::{header, header_exists, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn repo() -> RepoRef {
    RepoRef::new("o", "r")
}

fn json_ok(v: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(v)
}

async fn mount_repo_exists(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/repos/o/r"))
        .respond_with(json_ok(json!({ "full_name": "o/r" })))
        .mount(server)
        .await;
}

fn query(prefix: Option<&str>, prerelease: bool) -> ReleaseQuery {
    ReleaseQuery {
        prerelease,
        tag_prefix: prefix.map(str::to_owned),
    }
}

// ---- latest ----------------------------------------------------------------------------

#[tokio::test]
async fn latest_maps_the_release_json() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases/latest"))
        .and(header("accept", "application/vnd.github+json"))
        .and(header("x-github-api-version", "2022-11-28"))
        .and(header("user-agent", UA))
        .respond_with(json_ok(json!({
            "tag_name": "v1.2.3",
            "name": "One two three",
            "draft": false,
            "prerelease": false,
            "published_at": "2026-08-01T12:30:00Z",
            "body": "Notes",
            "html_url": "https://github.com/o/r/releases/tag/v1.2.3",
            "assets": [
                { "name": "app.zip", "size": 12, "browser_download_url": "https://example.test/app.zip",
                  "digest": format!("sha256:{}", "ab".repeat(32)) },
                { "name": "old.zip", "size": 1, "browser_download_url": "https://example.test/old.zip",
                  "digest": "sha1:abc" },
                { "name": "none.zip", "size": 1, "browser_download_url": "https://example.test/none.zip",
                  "digest": null }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let r = client(&server.uri())
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .expect("release");
    assert_eq!(r.tag, "v1.2.3");
    assert_eq!(r.name.as_deref(), Some("One two three"));
    assert_eq!(r.notes.as_deref(), Some("Notes"));
    assert_eq!(r.published_at, Some(Timestamp(1_785_587_400_000)));
    assert_eq!(r.assets.len(), 3);
    assert_eq!(r.assets[0].name, "app.zip");
    assert_eq!(r.assets[0].size, 12);
    assert_eq!(r.assets[0].download_url, "https://example.test/app.zip");
    assert_eq!(
        r.assets[0].digest.as_ref().map(ToString::to_string),
        Some(format!("sha256:{}", "ab".repeat(32)))
    );
    // D8-F18: an unsupported algorithm reads as no digest (git-updater counts it as skipped).
    assert_eq!(r.assets[1].digest, None);
    assert_eq!(r.assets[2].digest, None);
}

#[tokio::test]
async fn prerelease_takes_the_first_non_draft_of_ten() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases"))
        .and(query_param("per_page", "10"))
        .respond_with(json_ok(json!([
            rel_flags("v3.0.0", true, false),
            rel_flags("v2.1.0-beta1", false, true),
            rel_flags("v2.0.0", false, false),
        ])))
        .expect(1)
        .mount(&server)
        .await;
    let r = client(&server.uri())
        .latest_release(&repo(), &query(None, true))
        .await
        .expect("release");
    assert_eq!(r.tag, "v2.1.0-beta1");
    assert!(r.prerelease);
}

#[tokio::test]
async fn prerelease_with_only_drafts_is_no_releases() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases"))
        .respond_with(json_ok(json!([rel_flags("v3.0.0", true, false)])))
        .mount(&server)
        .await;
    mount_repo_exists(&server).await;
    let err = client(&server.uri())
        .latest_release(&repo(), &query(None, true))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        MoltError::NoReleases {
            why: NoReleasesReason::None
        }
    );
}

// ---- the 404 split ---------------------------------------------------------------------

#[tokio::test]
async fn http_404_is_not_retried() {
    // JS: "one call for /releases/latest, one for the repo-exists probe, no retries".
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases/latest"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r"))
        .respond_with(json_ok(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    let err = client(&server.uri())
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        MoltError::NoReleases {
            why: NoReleasesReason::None
        }
    );
    // `expect(1)` on both mocks is verified when the server drops.
}

#[tokio::test]
async fn missing_repo_is_told_apart_from_no_releases() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .expect(2)
        .mount(&server)
        .await;
    let err = client(&server.uri())
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    assert_eq!(err, MoltError::RepoMissing);
}

#[tokio::test]
async fn missing_repo_is_found_through_the_list_endpoints_too() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let c = client(&server.uri());
    assert_eq!(
        c.latest_release(&repo(), &query(None, true))
            .await
            .unwrap_err(),
        MoltError::RepoMissing
    );
    assert_eq!(
        c.latest_release(&repo(), &query(Some("x-"), false))
            .await
            .unwrap_err(),
        MoltError::RepoMissing
    );
}

/// Mount a 404 for the release lookup and `probe` for the repo-exists probe.
async fn server_with_probe(probe: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases/latest"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r"))
        .respond_with(probe)
        .mount(&server)
        .await;
    server
}

// D8-F15: git-updater's `repoMissing` returns `e.status === 404`, so a failing probe was shown
// as "no releases". Molt returns the probe's own error; only 200 is NoReleases, 404 RepoMissing.
#[tokio::test]
async fn probe_5xx_is_that_error_not_no_releases() {
    // D8-F15
    let server = server_with_probe(ResponseTemplate::new(500)).await;
    let err = client(&server.uri())
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        MoltError::Http {
            status: 500,
            url: format!("{}/repos/o/r", server.uri())
        }
    );
}

#[tokio::test]
async fn probe_rate_limit_is_the_rate_limit_error_not_no_releases() {
    // D8-F15, primary then secondary.
    let server = server_with_probe(
        ResponseTemplate::new(403)
            .insert_header("x-ratelimit-remaining", "0")
            .insert_header("x-ratelimit-reset", "100"),
    )
    .await;
    assert_eq!(
        client(&server.uri())
            .latest_release(&repo(), &ReleaseQuery::default())
            .await
            .unwrap_err(),
        MoltError::RateLimited {
            limit: RateLimitKind::Primary {
                reset: Some(Timestamp(100_000))
            },
            authenticated: false
        }
    );
    let server =
        server_with_probe(ResponseTemplate::new(429).insert_header("retry-after", "30")).await;
    assert_eq!(
        client(&server.uri())
            .latest_release(&repo(), &query(Some("x-"), false))
            .await
            .unwrap_err(),
        MoltError::RateLimited {
            limit: RateLimitKind::Secondary {
                retry_after_secs: Some(30)
            },
            authenticated: false
        }
    );
}

#[tokio::test]
async fn probe_network_failure_is_a_network_error_not_no_releases() {
    // D8-F15: the lookup answers 404, then the connection dies for the probe.
    let not_found =
        b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_vec();
    let server = raw_server(vec![
        Conn::Reply(not_found),
        Conn::Close,
        Conn::Close,
        Conn::Close,
    ])
    .await;
    let err = client(&server.base)
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    assert!(matches!(err, MoltError::Network { .. }), "{err:?}");
}

#[tokio::test]
async fn other_statuses_are_http_errors_with_the_url() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let err = client(&server.uri())
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        MoltError::Http {
            status: 500,
            url: format!("{}/repos/o/r/releases/latest", server.uri())
        }
    );
}

// ---- tag prefix ------------------------------------------------------------------------

#[tokio::test]
async fn tag_prefix_picks_the_first_matching_release_skipping_other_trains() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/bitwarden/clients/releases"))
        .and(query_param("per_page", "100"))
        .and(query_param("page", "1"))
        .respond_with(json_ok(json!([
            rel("web-v2026.8.1"),
            rel("cli-v2026.8.0"),
            rel("desktop-v2026.8.0"),
            rel("browser-v2026.8.0"),
        ])))
        .expect(1)
        .mount(&server)
        .await;
    // Must use the list endpoint, never /releases/latest.
    Mock::given(method("GET"))
        .and(path("/repos/bitwarden/clients/releases/latest"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    let r = client(&server.uri())
        .latest_release(
            &RepoRef::new("bitwarden", "clients"),
            &query(Some("desktop-v"), false),
        )
        .await
        .expect("release");
    assert_eq!(r.tag, "desktop-v2026.8.0");
}

#[tokio::test]
async fn tag_prefix_skips_drafts_and_prereleases_by_default() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases"))
        .respond_with(json_ok(json!([
            rel_flags("desktop-v2026.9.0", true, false),
            rel_flags("desktop-v2026.8.1", false, true),
            rel_flags("desktop-v2026.8.0", false, false),
        ])))
        .mount(&server)
        .await;
    let r = client(&server.uri())
        .latest_release(&repo(), &query(Some("desktop-v"), false))
        .await
        .expect("release");
    assert_eq!(r.tag, "desktop-v2026.8.0");
}

#[tokio::test]
async fn tag_prefix_with_prerelease_includes_prereleases_but_never_drafts() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases"))
        .respond_with(json_ok(json!([
            rel_flags("desktop-v2026.9.0-beta1", true, true),
            rel_flags("desktop-v2026.8.1-beta1", false, true),
            rel_flags("desktop-v2026.8.0", false, false),
        ])))
        .mount(&server)
        .await;
    let r = client(&server.uri())
        .latest_release(&repo(), &query(Some("desktop-v"), true))
        .await
        .expect("release");
    assert_eq!(r.tag, "desktop-v2026.8.1-beta1");
}

#[tokio::test]
async fn tag_prefix_with_no_match_names_the_prefix() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases"))
        .respond_with(json_ok(json!([])))
        .mount(&server)
        .await;
    mount_repo_exists(&server).await;
    let err = client(&server.uri())
        .latest_release(&repo(), &query(Some("nope-v"), false))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        MoltError::NoReleases {
            why: NoReleasesReason::NoneWithPrefix {
                prefix: "nope-v".into()
            }
        }
    );
    assert!(err.to_string().contains("nope-v"));
}

#[tokio::test]
async fn tag_prefix_pages_through_five_pages_of_a_hundred_and_stops() {
    let server = MockServer::start().await;
    let full_page: Vec<_> = (0..100).map(|i| rel(&format!("web-v{i}"))).collect();
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases"))
        .respond_with(json_ok(json!(full_page)))
        .expect(5) // pages 1..=5, no sixth
        .mount(&server)
        .await;
    mount_repo_exists(&server).await;
    let err = client(&server.uri())
        .latest_release(&repo(), &query(Some("desktop-v"), false))
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        MoltError::NoReleases {
            why: NoReleasesReason::NoneWithPrefix { .. }
        }
    ));
}

#[tokio::test]
async fn tag_prefix_finds_a_hit_on_a_later_page() {
    let server = MockServer::start().await;
    let page1: Vec<_> = (0..100).map(|i| rel(&format!("web-v{i}"))).collect();
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases"))
        .and(query_param("page", "1"))
        .respond_with(json_ok(json!(page1)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases"))
        .and(query_param("page", "2"))
        .respond_with(json_ok(json!([rel("desktop-v1.0.0")])))
        .expect(1)
        .mount(&server)
        .await;
    let r = client(&server.uri())
        .latest_release(&repo(), &query(Some("desktop-v"), false))
        .await
        .expect("release");
    assert_eq!(r.tag, "desktop-v1.0.0");
}

#[tokio::test]
async fn an_empty_tag_prefix_is_ignored_like_javascript() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases/latest"))
        .respond_with(json_ok(rel("v1.0.0")))
        .expect(1)
        .mount(&server)
        .await;
    let r = client(&server.uri())
        .latest_release(&repo(), &query(Some(""), false))
        .await
        .expect("release");
    assert_eq!(r.tag, "v1.0.0");
}

// ---- releases behind -------------------------------------------------------------------

#[tokio::test]
async fn releases_since_lists_newer_releases_newest_first_from_one_page_of_30() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases"))
        .and(query_param("per_page", "30"))
        .respond_with(json_ok(json!([
            rel_flags("v2.3.0", true, false),     // draft: never
            rel_flags("v2.2.0-rc1", false, true), // prerelease: only with beta on
            rel("v2.1.0"),
            rel("v2.0.0"),
            rel("v1.9.0"), // the installed one
            rel("v1.8.0"),
        ])))
        .expect(2)
        .mount(&server)
        .await;
    let c = client(&server.uri());
    let stable = c
        .releases_since(&repo(), &ReleaseQuery::default(), "v1.9.0")
        .await
        .expect("list");
    assert_eq!(
        stable.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(),
        ["v2.1.0", "v2.0.0"]
    );
    let beta = c
        .releases_since(&repo(), &query(None, true), "1.9.0")
        .await
        .expect("list");
    assert_eq!(
        beta.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(),
        ["v2.2.0-rc1", "v2.1.0", "v2.0.0"]
    );
}

#[tokio::test]
async fn releases_since_follows_only_the_tag_prefix_train() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases"))
        .respond_with(json_ok(json!([
            rel("web-v9.0.0"),
            rel("desktop-v2026.9.0"),
            rel("desktop-v2026.8.0"),
            rel("desktop-v2026.7.0"),
        ])))
        .mount(&server)
        .await;
    let got = client(&server.uri())
        .releases_since(
            &repo(),
            &query(Some("desktop-v"), false),
            "desktop-v2026.7.0",
        )
        .await
        .expect("list");
    assert_eq!(
        got.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(),
        ["desktop-v2026.9.0", "desktop-v2026.8.0"]
    );
}

#[tokio::test]
async fn releases_since_up_to_date_is_empty_and_missing_repo_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases"))
        .respond_with(json_ok(json!([rel("v1.0.0")])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/gone/gone/releases"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/gone/gone"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let c = client(&server.uri());
    assert!(
        c.releases_since(&repo(), &ReleaseQuery::default(), "v1.0.0")
            .await
            .expect("list")
            .is_empty()
    );
    assert_eq!(
        c.releases_since(
            &RepoRef::new("gone", "gone"),
            &ReleaseQuery::default(),
            "v1"
        )
        .await
        .unwrap_err(),
        MoltError::RepoMissing
    );
}

// ---- rate limits -----------------------------------------------------------------------

#[tokio::test]
async fn primary_rate_limit_without_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("x-ratelimit-remaining", "0")
                .insert_header("x-ratelimit-reset", "1785587400"),
        )
        .mount(&server)
        .await;
    let err = client(&server.uri())
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        MoltError::RateLimited {
            limit: RateLimitKind::Primary {
                reset: Some(Timestamp(1_785_587_400_000))
            },
            authenticated: false
        }
    );
}

#[tokio::test]
async fn primary_rate_limit_with_reset_zero_has_no_reset_time_and_knows_it_is_authenticated() {
    // JS: `reset ? ... : 'later'`; a token suppresses the "add a token" hint.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("x-ratelimit-remaining", "0")
                .insert_header("x-ratelimit-reset", "0"),
        )
        .mount(&server)
        .await;
    let c = client(&server.uri());
    c.set_token(Some(token("tok")));
    let err = c
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        MoltError::RateLimited {
            limit: RateLimitKind::Primary { reset: None },
            authenticated: true
        }
    );
}

#[tokio::test]
async fn secondary_rate_limit_with_retry_after() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("x-ratelimit-remaining", "42")
                .insert_header("retry-after", "60"),
        )
        .mount(&server)
        .await;
    let err = client(&server.uri())
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        MoltError::RateLimited {
            limit: RateLimitKind::Secondary {
                retry_after_secs: Some(60)
            },
            authenticated: false
        }
    );
}

#[tokio::test]
async fn secondary_rate_limit_on_a_bare_429() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;
    let err = client(&server.uri())
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        MoltError::RateLimited {
            limit: RateLimitKind::Secondary {
                retry_after_secs: None
            },
            authenticated: false
        }
    );
}

#[tokio::test]
async fn a_plain_403_is_an_http_error_not_a_rate_limit() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403).insert_header("x-ratelimit-remaining", "42"))
        .mount(&server)
        .await;
    let err = client(&server.uri())
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    assert!(matches!(err, MoltError::Http { status: 403, .. }));
}

#[tokio::test]
async fn quota_is_tracked_from_every_response_header() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            json_ok(rel("v1"))
                .insert_header("x-ratelimit-limit", "60")
                .insert_header("x-ratelimit-remaining", "57")
                .insert_header("x-ratelimit-reset", "1785587400"),
        )
        .mount(&server)
        .await;
    let c = client(&server.uri());
    assert_eq!(c.last_quota(), None);
    c.latest_release(&repo(), &ReleaseQuery::default())
        .await
        .expect("release");
    assert_eq!(
        c.last_quota(),
        Some(Quota {
            limit: 60,
            remaining: 57,
            reset: Timestamp(1_785_587_400_000),
            authenticated: false
        })
    );
    // With a token, the same headers report an authenticated quota.
    c.set_token(Some(token("tok")));
    c.latest_release(&repo(), &ReleaseQuery::default())
        .await
        .expect("release");
    assert!(c.last_quota().expect("quota").authenticated);
}

#[tokio::test]
async fn quota_is_recorded_from_error_responses_too() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("x-ratelimit-limit", "60")
                .insert_header("x-ratelimit-remaining", "0")
                .insert_header("x-ratelimit-reset", "100"),
        )
        .mount(&server)
        .await;
    let c = client(&server.uri());
    let _ = c.latest_release(&repo(), &ReleaseQuery::default()).await;
    assert_eq!(c.last_quota().map(|q| q.remaining), Some(0));
}

#[tokio::test]
async fn quota_reads_the_core_resource() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/rate_limit"))
        .respond_with(json_ok(json!({
            "resources": { "core": { "limit": 5000, "remaining": 4999, "reset": 1 },
                           "search": { "limit": 30, "remaining": 30, "reset": 9 } }
        })))
        .mount(&server)
        .await;
    let c = client(&server.uri());
    let q = c.quota(None).await.expect("quota");
    assert_eq!(
        q,
        Quota {
            limit: 5000,
            remaining: 4999,
            reset: Timestamp(1000),
            authenticated: false
        }
    );
}

#[tokio::test]
async fn quota_falls_back_to_the_legacy_rate_object() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/rate_limit"))
        .respond_with(json_ok(
            json!({ "rate": { "limit": 60, "remaining": 1, "reset": 2 } }),
        ))
        .mount(&server)
        .await;
    assert_eq!(
        client(&server.uri())
            .quota(None)
            .await
            .expect("quota")
            .limit,
        60
    );
}

#[tokio::test]
async fn quota_tests_a_candidate_token_without_adopting_it() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/rate_limit"))
        .and(header("authorization", "Bearer candidate"))
        .respond_with(
            json_ok(json!({ "resources": { "core": { "limit": 5000, "remaining": 4999, "reset": 1 } } }))
                .insert_header("x-ratelimit-limit", "5000")
                .insert_header("x-ratelimit-remaining", "4999")
                .insert_header("x-ratelimit-reset", "1"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let c = client(&server.uri());
    let q = c.quota(Some(&token("candidate"))).await.expect("quota");
    assert_eq!((q.limit, q.remaining, q.authenticated), (5000, 4999, true));
    // Not adopted: the candidate's quota is not "ours", and the client stays anonymous.
    assert_eq!(c.last_quota(), None);
    let requests = server.received_requests().await.expect("requests");
    assert_eq!(requests.len(), 1);
}

#[tokio::test]
async fn quota_with_an_unusable_body_is_a_typed_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json_ok(json!({})))
        .mount(&server)
        .await;
    assert!(matches!(
        client(&server.uri()).quota(None).await.unwrap_err(),
        MoltError::Network { .. }
    ));
}

// ---- tokens ----------------------------------------------------------------------------

#[tokio::test]
async fn token_is_sent_as_bearer_to_the_api() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("authorization", "Bearer tok123"))
        .respond_with(json_ok(rel("v1")))
        .expect(1)
        .mount(&server)
        .await;
    let c = client(&server.uri());
    // Whitespace is trimmed, like `setToken('  tok123  ')`.
    c.set_token(molt_github::GithubToken::new("  tok123  "));
    c.latest_release(&repo(), &ReleaseQuery::default())
        .await
        .expect("release");
}

#[tokio::test]
async fn no_token_sends_no_authorization_header() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json_ok(rel("v1")))
        .mount(&server)
        .await;
    client(&server.uri())
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .expect("release");
    let requests = server.received_requests().await.expect("requests");
    assert!(requests[0].headers.get("authorization").is_none());
}

#[tokio::test]
async fn the_environment_token_is_the_fallback_and_set_token_wins() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("authorization", "Bearer from-env"))
        .respond_with(json_ok(rel("v1")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(header("authorization", "Bearer saved"))
        .respond_with(json_ok(rel("v2")))
        .expect(1)
        .mount(&server)
        .await;
    let c = molt_github::GithubClient::builder(config(&server.uri()))
        .env_token(Some(token("from-env")))
        .build()
        .expect("client");
    assert_eq!(
        c.latest_release(&repo(), &ReleaseQuery::default())
            .await
            .expect("release")
            .tag,
        "v1"
    );
    c.set_token(Some(token("saved")));
    assert_eq!(
        c.latest_release(&repo(), &ReleaseQuery::default())
            .await
            .expect("release")
            .tag,
        "v2"
    );
}

#[tokio::test]
async fn a_configured_token_is_used_from_the_start() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("authorization", "Bearer configured"))
        .respond_with(json_ok(rel("v1")))
        .expect(1)
        .mount(&server)
        .await;
    let mut cfg = config(&server.uri());
    cfg.token = Some(token("configured"));
    let c = molt_github::GithubClient::builder(cfg)
        .env_token(None)
        .build()
        .expect("client");
    c.latest_release(&repo(), &ReleaseQuery::default())
        .await
        .expect("release");
}

#[tokio::test]
async fn bad_token_with_a_saved_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let c = client(&server.uri());
    c.set_token(Some(token("expired")));
    assert_eq!(
        c.latest_release(&repo(), &ReleaseQuery::default())
            .await
            .unwrap_err(),
        MoltError::BadToken {
            token: TokenSource::Saved
        }
    );
}

#[tokio::test]
async fn bad_token_from_the_environment_says_so() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let c = molt_github::GithubClient::builder(config(&server.uri()))
        .env_token(Some(token("stale")))
        .build()
        .expect("client");
    assert_eq!(
        c.latest_release(&repo(), &ReleaseQuery::default())
            .await
            .unwrap_err(),
        MoltError::BadToken {
            token: TokenSource::Env
        }
    );
}

#[tokio::test]
async fn a_401_without_a_token_is_a_plain_http_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    assert!(matches!(
        client(&server.uri())
            .latest_release(&repo(), &ReleaseQuery::default())
            .await
            .unwrap_err(),
        MoltError::Http { status: 401, .. }
    ));
}

#[test]
fn tokens_never_show_up_in_debug_output() {
    let secret = "ghp_supersecretvalue";
    let mut cfg = config("http://localhost");
    cfg.token = Some(token(secret));
    let c = molt_github::GithubClient::builder(cfg)
        .env_token(Some(token(secret)))
        .build()
        .expect("client");
    for text in [
        format!("{c:?}"),
        format!("{:?}", c.config()),
        format!("{:?}", token(secret)),
    ] {
        assert!(!text.contains(secret), "leaked in {text}");
    }
}

// ---- network failures ------------------------------------------------------------------

#[tokio::test]
async fn network_failure_names_host_and_cause() {
    // A closed port: three tries, then an error that names the host.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(listener);
    let err = client(&format!("http://{addr}"))
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    let MoltError::Network {
        host,
        detail,
        tls_untrusted,
    } = err
    else {
        panic!("expected Network, got {err:?}");
    };
    assert_eq!(host, addr.to_string());
    assert!(!detail.is_empty() && detail != "fetch failed", "{detail}");
    assert!(!tls_untrusted);
}

#[tokio::test]
async fn transient_network_error_is_retried() {
    // First connection is dropped on the floor, the second is answered.
    let server = raw_server(vec![Conn::Close, Conn::Reply(http_json(&rel("v1.2.3")))]).await;
    let r = client(&server.base)
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .expect("release after a retry");
    assert_eq!(r.tag, "v1.2.3");
    assert_eq!(server.accepted(), 2);
}

#[tokio::test]
async fn network_errors_give_up_after_three_tries() {
    let server = raw_server(vec![Conn::Close, Conn::Close, Conn::Close, Conn::Close]).await;
    let err = client(&server.base)
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    assert!(matches!(err, MoltError::Network { .. }), "{err:?}");
    assert_eq!(server.accepted(), 3);
}

#[tokio::test]
async fn a_200_that_is_not_json_is_a_network_problem_not_a_crash() {
    // A captive portal answering with HTML.
    let server = raw_server(vec![Conn::Reply(
        b"HTTP/1.1 200 OK\r\ncontent-length: 7\r\nconnection: close\r\n\r\n<html>!".to_vec(),
    )])
    .await;
    let err = client(&server.base)
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .unwrap_err();
    assert!(matches!(err, MoltError::Network { .. }), "{err:?}");
    assert_eq!(server.accepted(), 1);
}

#[test]
fn the_retry_schedule_is_git_updaters() {
    assert_eq!(molt_github::NET_TRIES, 3);
    assert_eq!(molt_github::NET_BASE_DELAY.as_millis(), 400);
}

// ---- ETag cache ------------------------------------------------------------------------

#[tokio::test]
async fn a_304_serves_the_cached_body() {
    let server = MockServer::start().await;
    // Conditional request first (priority 1), plain second.
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases/latest"))
        .and(header("if-none-match", "\"v1-etag\""))
        .respond_with(ResponseTemplate::new(304).insert_header("etag", "\"v1-etag\""))
        .with_priority(1)
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases/latest"))
        .respond_with(json_ok(rel("v1.0.0")).insert_header("etag", "\"v1-etag\""))
        .with_priority(5)
        .expect(1)
        .mount(&server)
        .await;
    let cache = Arc::new(MemoryEtagCache::new());
    let c = client_with_cache(&server.uri(), cache.clone());
    for _ in 0..3 {
        let r = c
            .latest_release(&repo(), &ReleaseQuery::default())
            .await
            .expect("release");
        assert_eq!(r.tag, "v1.0.0");
    }
    assert_eq!(cache.len(), 1);
    let requests = server.received_requests().await.expect("requests");
    assert!(requests[0].headers.get("if-none-match").is_none());
    assert!(requests[1].headers.get("if-none-match").is_some());
}

#[tokio::test]
async fn a_changed_release_replaces_the_cache_entry() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("if-none-match", "\"a\""))
        .respond_with(json_ok(rel("v2.0.0")).insert_header("etag", "\"b\""))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(header("if-none-match", "\"b\""))
        .respond_with(ResponseTemplate::new(304))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(json_ok(rel("v1.0.0")).insert_header("etag", "\"a\""))
        .with_priority(5)
        .mount(&server)
        .await;
    let c = client(&server.uri());
    let tags = [
        c.latest_release(&repo(), &ReleaseQuery::default()).await,
        c.latest_release(&repo(), &ReleaseQuery::default()).await,
        c.latest_release(&repo(), &ReleaseQuery::default()).await,
    ]
    .map(|r| r.expect("release").tag);
    assert_eq!(tags, ["v1.0.0", "v2.0.0", "v2.0.0"]);
}

#[tokio::test]
async fn a_shared_cache_serves_a_second_client() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header_exists("if-none-match"))
        .respond_with(ResponseTemplate::new(304))
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(json_ok(rel("v1.0.0")).insert_header("etag", "W/\"weak\""))
        .with_priority(5)
        .expect(1)
        .mount(&server)
        .await;
    let cache = Arc::new(MemoryEtagCache::new());
    client_with_cache(&server.uri(), cache.clone())
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .expect("release");
    let again = client_with_cache(&server.uri(), cache)
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .expect("release");
    assert_eq!(again.tag, "v1.0.0");
    let requests: Vec<Request> = server.received_requests().await.expect("requests");
    assert_eq!(
        requests[1]
            .headers
            .get("if-none-match")
            .map(|v| v.to_str().unwrap()),
        Some("W/\"weak\"")
    );
}

#[tokio::test]
async fn a_304_still_updates_the_quota() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header_exists("if-none-match"))
        .respond_with(
            ResponseTemplate::new(304)
                .insert_header("x-ratelimit-limit", "60")
                .insert_header("x-ratelimit-remaining", "59")
                .insert_header("x-ratelimit-reset", "5"),
        )
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(json_ok(rel("v1")).insert_header("etag", "\"e\""))
        .with_priority(5)
        .mount(&server)
        .await;
    let c = client(&server.uri());
    c.latest_release(&repo(), &ReleaseQuery::default())
        .await
        .expect("release");
    c.latest_release(&repo(), &ReleaseQuery::default())
        .await
        .expect("release");
    assert_eq!(c.last_quota().map(|q| q.remaining), Some(59));
}

// ---- R2 gate additions -------------------------------------------------------------------

#[tokio::test]
async fn owner_and_repo_are_percent_encoded_into_their_own_path_segments() {
    // A `/` or `#` in a config value must not reach another endpoint or cut the URL short.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/a%2Fb/c%23d%3Fe/releases/latest"))
        .respond_with(json_ok(rel("v1")))
        .expect(1)
        .mount(&server)
        .await;
    let release = client(&server.uri())
        .latest_release(&RepoRef::new("a/b", "c#d?e"), &ReleaseQuery::default())
        .await
        .expect("release");
    assert_eq!(release.tag, "v1");
}

#[tokio::test]
async fn an_api_redirect_to_another_host_does_not_carry_the_token() {
    // GitHub answers a renamed repo with a redirect. One that leads to another origin must
    // not take the Authorization header with it.
    let api = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json_ok(rel("v1")))
        .mount(&elsewhere)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases/latest"))
        .respond_with(ResponseTemplate::new(301).insert_header(
            "location",
            format!("{}/repositories/1/releases/latest", elsewhere.uri()).as_str(),
        ))
        .mount(&api)
        .await;
    let c = client(&api.uri());
    c.set_token(Some(token("secret-token")));
    let release = c
        .latest_release(&repo(), &ReleaseQuery::default())
        .await
        .expect("release");
    assert_eq!(release.tag, "v1");
    let sent = api.received_requests().await.expect("requests");
    assert_eq!(
        sent[0].headers.get("authorization").map(|v| v.as_bytes()),
        Some(&b"Bearer secret-token"[..]),
        "the API itself gets the token"
    );
    let followed = elsewhere.received_requests().await.expect("requests");
    assert_eq!(followed.len(), 1, "the redirect was followed");
    assert!(
        followed[0].headers.get("authorization").is_none(),
        "the token went to another origin"
    );
}
