//! The real backends, wired up, for the GUI and the CLI.
//!
//! ```ignore
//! let store = molt_store::Store::new(molt_store::MoltPaths::resolve(&Env::from_process())?);
//! let deps = molt_engine::production_deps(store, env!("CARGO_PKG_VERSION"))?;
//! let (handle, events) = molt_engine::spawn(deps, molt_engine::production_settings(env!("CARGO_PKG_VERSION")));
//! ```

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use molt_core::{MoltError, RepoRef};
use molt_github::{CachedBody, ClientConfig, EtagCache, GithubClient};
use molt_install::fs::StdFs;
use molt_platform::Native;
use molt_store::{Keyring, Store};

use crate::{EngineDeps, EngineSettings, Limits, SystemClock};

/// The dependencies `spawn` takes in production.
pub type ProductionDeps = EngineDeps<Native, GithubClient, StdFs, Keyring, SystemClock>;

/// Molt's own repository, for the self-update check.
pub const SELF_REPO: (&str, &str) = ("PlayingKarrde", "molt-updater");

/// The GitHub API.
pub const GITHUB_API: &str = "https://api.github.com";

/// Settings for the real app: default limits, this version, Molt's own repo, and the
/// config's check-on-open honoured (the CLI turns that off).
pub fn production_settings(molt_version: &str) -> EngineSettings {
    EngineSettings {
        limits: Limits::default(),
        molt_version: molt_version.to_owned(),
        self_repo: RepoRef {
            owner: SELF_REPO.0.to_owned(),
            repo: SELF_REPO.1.to_owned(),
        },
        check_on_open: true,
        env_token: std::env::var("GITHUB_TOKEN")
            .ok()
            .is_some_and(|v| molt_github::GithubToken::new(&v).is_some()),
    }
}

/// The real platform, GitHub client (with its ETag cache on disk under `release-cache/`),
/// file system, OS keyring and clock. The saved token is read by the engine at startup;
/// `GITHUB_TOKEN` is the client's own fallback.
pub fn production_deps(store: Store, molt_version: &str) -> Result<ProductionDeps, MoltError> {
    let cache_dir = store.paths().release_cache_dir();
    let releases = GithubClient::builder(ClientConfig {
        user_agent: format!("molt-updater/{molt_version}"),
        token: None,
        cache_dir: cache_dir.clone(),
        api_base: GITHUB_API.to_owned(),
    })
    .cache(Arc::new(DiskEtagCache { dir: cache_dir }))
    .build()?;
    Ok(EngineDeps {
        platform: Native::new()?,
        releases,
        fs: StdFs,
        secrets: Keyring,
        clock: SystemClock,
        store,
    })
}

/// ETags and bodies as two files per URL, named by a hash of the URL. A failure to read
/// or write is a cache miss, never an error.
#[derive(Debug)]
pub struct DiskEtagCache {
    pub dir: PathBuf,
}

/// FNV-1a: a stable file name per URL (not a security boundary).
fn url_hash(url: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = molt_install::fs::atomic_tmp_path(path);
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

impl EtagCache for DiskEtagCache {
    fn get(&self, url: &str) -> Option<CachedBody> {
        let base = self.dir.join(url_hash(url));
        let meta = fs::read_to_string(base.with_extension("etag")).ok()?;
        // First line the URL (a hash collision is a miss), second the ETag.
        let mut lines = meta.lines();
        if lines.next()? != url {
            return None;
        }
        let etag = lines.next()?.to_owned();
        let body = fs::read(base.with_extension("body")).ok()?;
        Some(CachedBody { etag, body })
    }

    fn put(&self, url: &str, entry: CachedBody) {
        if url.contains('\n') || entry.etag.contains('\n') {
            return;
        }
        let base = self.dir.join(url_hash(url));
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(&self.dir)?;
            // Body first: an ETag without its body would be served as a stale 304.
            write_atomic(&base.with_extension("body"), &entry.body)?;
            write_atomic(
                &base.with_extension("etag"),
                format!("{url}\n{}\n", entry.etag).as_bytes(),
            )
        };
        if let Err(e) = write() {
            tracing::debug!("couldn't cache {url}: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_cache_round_trips_and_misses_on_another_url() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskEtagCache {
            dir: dir.path().join("release-cache"),
        };
        let url = "https://api.example.test/repos/o/r/releases/latest";
        assert!(cache.get(url).is_none());
        cache.put(
            url,
            CachedBody {
                etag: "W/\"abc\"".into(),
                body: b"{}".to_vec(),
            },
        );
        let got = cache.get(url).unwrap();
        assert_eq!(got.etag, "W/\"abc\"");
        assert_eq!(got.body, b"{}");
        assert!(cache.get("https://api.example.test/other").is_none());
    }
}
