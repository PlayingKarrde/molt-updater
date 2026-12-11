//! Live smoke test against the real GitHub API, unauthenticated (60 requests an hour per
//! IP, and this uses about 10). Run on demand:
//!
//! `cargo test -p molt-github --test live -- --ignored --nocapture`
//!
//! Three repositories that exercise the three lookups:
//! - a plain one (`sharkdp/fd`): `/releases/latest`, then a real download with its digest
//!   verified;
//! - a monorepo with release trains (`bitwarden/clients`, prefix `desktop-v`);
//! - one that publishes prereleases (`PowerShell/PowerShell`, beta on).

mod common;

use molt_core::release::{Asset, ReleaseQuery, Verification};
use molt_core::{MoltError, RepoRef};
use molt_github::{Expected, GithubClient, ReleaseSource, verify_file};
use tokio_util::sync::CancellationToken;

fn live_client() -> GithubClient {
    GithubClient::builder(molt_github::ClientConfig {
        user_agent: "molt-updater-live-smoke".to_owned(),
        token: None,
        cache_dir: std::path::PathBuf::new(),
        api_base: "https://api.github.com".to_owned(),
    })
    // Unauthenticated whatever the host environment holds.
    .env_token(None)
    .build()
    .expect("client")
}

#[tokio::test]
#[ignore = "live: GitHub API"]
async fn live_smoke_three_real_repos() {
    let c = live_client();

    // 1. Plain repository: latest stable release.
    let fd = RepoRef::new("sharkdp", "fd");
    let latest = c
        .latest_release(&fd, &ReleaseQuery::default())
        .await
        .expect("fd latest");
    println!("fd: {} ({} assets)", latest.tag, latest.assets.len());
    assert!(!latest.tag.is_empty());
    assert!(!latest.prerelease && !latest.draft);
    assert!(!latest.assets.is_empty());
    assert!(latest.published_at.is_some());
    let q = c.last_quota().expect("quota tracked from headers");
    println!("quota after first call: {q:?}");
    assert_eq!(q.limit, 60, "unauthenticated limit");
    assert!(!q.authenticated);

    // ... a second look goes out conditionally and comes back as the same release. GitHub
    // charges an *unauthenticated* 304 one request like any other (only authenticated 304s
    // are free), so only the bandwidth is saved here; this checks it costs at most one.
    let before = c.last_quota().expect("quota").remaining;
    let again = c
        .latest_release(&fd, &ReleaseQuery::default())
        .await
        .expect("fd again");
    assert_eq!(again, latest);
    let after = c.last_quota().expect("quota").remaining;
    println!("remaining before/after the cached call: {before}/{after}");
    assert!(before - after <= 1);

    // ... and one real download, verified with GitHub's digest (smallest asset with one).
    let small: &Asset = latest
        .assets
        .iter()
        .filter(|a| a.digest.is_some())
        .min_by_key(|a| a.size)
        .expect("an asset with a digest");
    println!("downloading {} ({} bytes)", small.name, small.size);
    assert!(small.size < 10 * 1024 * 1024, "smoke download too big");
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join(&small.name);
    let events = std::sync::atomic::AtomicUsize::new(0);
    let n = c
        .download(
            small,
            &dest,
            &|_| {
                events.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            },
            &CancellationToken::new(),
        )
        .await
        .expect("download");
    assert_eq!(n, small.size);
    assert!(events.load(std::sync::atomic::Ordering::Relaxed) >= 2);
    let expected = Expected {
        digest: small.digest.clone().expect("digest"),
        checksums_file: None,
    };
    let v = verify_file(&dest, Some(&expected)).expect("digest verifies");
    println!("verified: {v:?}");
    assert!(matches!(v, Verification::Digest { .. }));

    // 2. Monorepo: bitwarden/clients publishes desktop-v, web-v, cli-v, browser-v ...
    let bw = RepoRef::new("bitwarden", "clients");
    let desktop = c
        .latest_release(
            &bw,
            &ReleaseQuery {
                prerelease: false,
                tag_prefix: Some("desktop-v".into()),
            },
        )
        .await
        .expect("bitwarden desktop");
    println!("bitwarden desktop: {}", desktop.tag);
    assert!(desktop.tag.starts_with("desktop-v"));
    assert!(!desktop.prerelease && !desktop.draft);
    // A prefix nobody uses is "no releases with that prefix", not "repo missing".
    let none = c
        .latest_release(
            &bw,
            &ReleaseQuery {
                prerelease: false,
                tag_prefix: Some("no-such-train-".into()),
            },
        )
        .await
        .unwrap_err();
    println!("bitwarden bogus prefix: {none}");
    assert!(
        matches!(&none, MoltError::NoReleases { why } if why.to_string().contains("no-such-train-")),
        "{none:?}"
    );

    // 3. Prereleases: PowerShell publishes previews and release candidates.
    let ps = RepoRef::new("PowerShell", "PowerShell");
    let with_beta = c
        .latest_release(
            &ps,
            &ReleaseQuery {
                prerelease: true,
                tag_prefix: None,
            },
        )
        .await
        .expect("powershell with beta");
    println!(
        "powershell beta: {} (prerelease={})",
        with_beta.tag, with_beta.prerelease
    );
    assert!(!with_beta.draft && !with_beta.tag.is_empty());
    let stable = c
        .latest_release(&ps, &ReleaseQuery::default())
        .await
        .expect("powershell stable");
    println!("powershell stable: {}", stable.tag);
    assert!(!stable.prerelease);
    let behind = c
        .releases_since(
            &ps,
            &ReleaseQuery {
                prerelease: true,
                tag_prefix: None,
            },
            "v7.0.0",
        )
        .await
        .expect("powershell releases since 7.0.0");
    println!(
        "powershell releases newer than v7.0.0 in one page: {}",
        behind.len()
    );
    assert!(!behind.is_empty());
    assert!(behind.iter().all(|r| !r.draft));
    assert!(
        behind.iter().any(|r| r.prerelease),
        "PowerShell's last 30 releases include previews"
    );
    let stable_only = c
        .releases_since(&ps, &ReleaseQuery::default(), "v7.0.0")
        .await
        .expect("powershell stable releases since 7.0.0");
    println!("... of which stable: {}", stable_only.len());
    assert!(stable_only.len() < behind.len());
    assert!(stable_only.iter().all(|r| !r.prerelease));

    // A repository that does not exist.
    let missing = c
        .latest_release(
            &RepoRef::new("molt-updater-smoke", "definitely-not-a-repo-4f9a"),
            &ReleaseQuery::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(missing, MoltError::RepoMissing);

    // /rate_limit works and does not count.
    let quota = c.quota(None).await.expect("quota");
    println!("final quota: {quota:?}");
    assert_eq!(quota.limit, 60);
}
