//! Fakes for the perf guard (`tests/perf_guard.rs`) and the benches (`benches/`): a release
//! source that models a conditional-GET client with a deterministic per-request latency, and
//! a world of N installer apps on a temp-dir store.
//!
//! The ETag logic lives inside `GithubClient`, below the `ReleaseSource` contract, so the
//! mock plays that part itself: it keeps a client-side ETag cache keyed by (repo, query). A
//! request whose key is cached and whose ETag still matches is a `304` (served from the
//! cache, no body); anything else is a full fetch. If the engine ever changed the query it
//! sends between two checks, the warm run would turn into full fetches and the guard would
//! notice.
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use molt_core::host::HostInfo;
use molt_core::release::{Asset, Release, ReleaseQuery};
use molt_core::{MoltError, RepoRef, Timestamp};
use molt_engine::{EngineDeps, EngineSettings, Limits};
use molt_github::{DownloadProgress, Expected, GithubToken, Quota, ReleaseSource};
use molt_install::fs::StdFs;
use molt_store::{MemorySecretStore, MoltPaths, Store};
use tokio_util::sync::CancellationToken;

use super::{Engine, FakeClock, FakePlatform, NOW, installer, key, record, release, windows};

/// The request latencies are spread over this range, per repo, deterministically.
pub const MIN_LATENCY: Duration = Duration::from_millis(80);
pub const MAX_LATENCY: Duration = Duration::from_millis(150);
/// How long the fake inventory scan takes (the real ones take from a fraction of a second
/// on Linux to seconds with `reg query` on Windows).
pub const SCAN_DELAY: Duration = Duration::from_millis(300);

/// 80..=150 ms for `name`, the same on every run and every machine (FNV-1a).
pub fn latency_of(name: &str) -> Duration {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    let span = (MAX_LATENCY - MIN_LATENCY).as_millis() as u64 + 1;
    MIN_LATENCY + Duration::from_millis(h % span)
}

pub fn app_name(i: usize) -> String {
    format!("app{i:03}")
}

#[derive(Default)]
pub struct PerfInner {
    releases: Mutex<HashMap<String, Release>>,
    /// The client's ETag cache: (owner/repo, query) -> the ETag of the body it holds.
    etags: Mutex<HashMap<(String, ReleaseQuery), String>>,
    /// Every request takes this long instead of its own latency (priming a cache fast).
    fixed_latency: Mutex<Option<Duration>>,
    pub latest_calls: AtomicUsize,
    pub since_calls: AtomicUsize,
    /// Requests that carried no usable ETag: a full response body.
    pub full_fetches: AtomicUsize,
    /// Requests answered `304 Not Modified`.
    pub not_modified: AtomicUsize,
    pub downloads: AtomicUsize,
    pub checksum_calls: AtomicUsize,
    pub in_flight: AtomicUsize,
    /// The most requests ever in flight at once.
    pub peak_in_flight: AtomicUsize,
}

/// A snapshot of the counters, for before/after differences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Calls {
    pub latest: usize,
    pub since: usize,
    pub full_fetches: usize,
    pub not_modified: usize,
    pub downloads: usize,
    pub checksums: usize,
}

impl Calls {
    pub fn since(self, before: Calls) -> Calls {
        Calls {
            latest: self.latest - before.latest,
            since: self.since - before.since,
            full_fetches: self.full_fetches - before.full_fetches,
            not_modified: self.not_modified - before.not_modified,
            downloads: self.downloads - before.downloads,
            checksums: self.checksums - before.checksums,
        }
    }
}

#[derive(Clone, Default)]
pub struct PerfReleases(pub Arc<PerfInner>);

impl PerfReleases {
    pub fn set(&self, name: &str, rel: Release) {
        self.0
            .releases
            .lock()
            .unwrap()
            .insert(format!("acme/{name}"), rel);
    }

    /// Forget every ETag: the next request for each repo is a full fetch.
    pub fn forget_etags(&self) {
        self.0.etags.lock().unwrap().clear();
    }

    pub fn etags_held(&self) -> usize {
        self.0.etags.lock().unwrap().len()
    }

    pub fn set_fixed_latency(&self, d: Option<Duration>) {
        *self.0.fixed_latency.lock().unwrap() = d;
    }

    pub fn calls(&self) -> Calls {
        let c = &self.0;
        Calls {
            latest: c.latest_calls.load(Ordering::SeqCst),
            since: c.since_calls.load(Ordering::SeqCst),
            full_fetches: c.full_fetches.load(Ordering::SeqCst),
            not_modified: c.not_modified.load(Ordering::SeqCst),
            downloads: c.downloads.load(Ordering::SeqCst),
            checksums: c.checksum_calls.load(Ordering::SeqCst),
        }
    }

    pub fn peak_in_flight(&self) -> usize {
        self.0.peak_in_flight.load(Ordering::SeqCst)
    }

    pub fn reset_peak(&self) {
        self.0.peak_in_flight.store(0, Ordering::SeqCst);
    }

    async fn request(&self, repo: &RepoRef, query: &ReleaseQuery) -> Result<Release, MoltError> {
        let name = format!("{}/{}", repo.owner, repo.repo);
        let latency = self
            .0
            .fixed_latency
            .lock()
            .unwrap()
            .unwrap_or_else(|| latency_of(&name));
        let now = self.0.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.0.peak_in_flight.fetch_max(now, Ordering::SeqCst);
        tokio::time::sleep(latency).await;
        self.0.in_flight.fetch_sub(1, Ordering::SeqCst);

        let rel = self.0.releases.lock().unwrap().get(&name).cloned();
        let Some(rel) = rel else {
            return Err(MoltError::RepoMissing);
        };
        let server_etag = format!("\"{}\"", rel.tag);
        let mut etags = self.0.etags.lock().unwrap();
        let slot = etags.entry((name, query.clone())).or_default();
        if *slot == server_etag {
            self.0.not_modified.fetch_add(1, Ordering::SeqCst);
        } else {
            self.0.full_fetches.fetch_add(1, Ordering::SeqCst);
            *slot = server_etag;
        }
        Ok(rel)
    }
}

impl ReleaseSource for PerfReleases {
    async fn latest_release(&self, repo: &RepoRef, q: &ReleaseQuery) -> Result<Release, MoltError> {
        self.0.latest_calls.fetch_add(1, Ordering::SeqCst);
        self.request(repo, q).await
    }

    async fn releases_since(
        &self,
        repo: &RepoRef,
        q: &ReleaseQuery,
        _: &str,
    ) -> Result<Vec<Release>, MoltError> {
        self.0.since_calls.fetch_add(1, Ordering::SeqCst);
        self.request(repo, q).await.map(|r| vec![r])
    }

    async fn quota(&self, _: Option<&GithubToken>) -> Result<Quota, MoltError> {
        Ok(Quota {
            limit: 5000,
            remaining: 5000,
            reset: Timestamp(NOW + 3_600_000),
            authenticated: true,
        })
    }

    fn last_quota(&self) -> Option<Quota> {
        None
    }

    fn set_token(&self, _: Option<GithubToken>) {}

    async fn download(
        &self,
        _: &Asset,
        _: &Path,
        _: &(dyn Fn(DownloadProgress) + Send + Sync),
        _: &CancellationToken,
    ) -> Result<u64, MoltError> {
        self.0.downloads.fetch_add(1, Ordering::SeqCst);
        Err(MoltError::DownloadFailed {
            status: Some(404),
            detail: "a check never downloads".into(),
        })
    }

    async fn checksum_from_release(
        &self,
        _: &Release,
        _: &str,
    ) -> Result<Option<Expected>, MoltError> {
        self.0.checksum_calls.fetch_add(1, Ordering::SeqCst);
        Ok(None)
    }
}

pub type PerfDeps = EngineDeps<FakePlatform, PerfReleases, StdFs, MemorySecretStore, FakeClock>;

/// `n` installer apps, each installed at 1.0.0 with 2.0.0 available, on a temp-dir store,
/// plus Molt's own repo (so the self-update check inside "check all" finds nothing new).
pub struct World {
    pub dir: tempfile::TempDir,
    pub paths: MoltPaths,
    pub platform: FakePlatform,
    pub releases: PerfReleases,
    pub clock: FakeClock,
    pub limits: Limits,
    pub n: usize,
}

impl World {
    /// On a Windows-shaped host, so installer assets are `.exe` setups.
    pub fn new(n: usize) -> World {
        Self::on(n, windows())
    }

    pub fn on(n: usize, host: HostInfo) -> World {
        let dir = tempfile::tempdir().unwrap();
        let paths = MoltPaths::at(dir.path().join("config"), dir.path().join("data"));
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        let platform = FakePlatform::new(host);
        let releases = PerfReleases::default();
        let mut apps = Vec::with_capacity(n);
        let mut inventory = Vec::with_capacity(n);
        for i in 0..n {
            let name = app_name(i);
            releases.set(
                &name,
                release("v2.0.0", &[&format!("{name}-2.0.0-setup.exe")]),
            );
            inventory.push(record(&name, "1.0.0"));
            apps.push(installer(&name));
        }
        // Molt's own release is the running version, so it is current.
        releases.set("molt", release("v0.1.0", &[]));
        platform.set_inventory(inventory);
        *platform.0.scan_delay.lock().unwrap() = SCAN_DELAY;
        let world = World {
            dir,
            paths,
            platform,
            releases,
            clock: FakeClock::default(),
            limits: Limits::default(),
            n,
        };
        let config = molt_core::config::Config {
            apps,
            ..Default::default()
        };
        world.store().save_config(&config).unwrap();
        world
    }

    pub fn store(&self) -> Store {
        Store::new(self.paths.clone())
    }

    pub fn keys(&self) -> Vec<molt_core::AppKey> {
        (0..self.n)
            .map(|i| key(&app_name(i), molt_core::AppType::Installer))
            .collect()
    }

    pub fn start(&self) -> Engine {
        let deps: PerfDeps = EngineDeps {
            platform: self.platform.clone(),
            releases: self.releases.clone(),
            fs: StdFs,
            secrets: MemorySecretStore::new(),
            clock: self.clock.clone(),
            store: self.store(),
        };
        let settings = EngineSettings {
            limits: self.limits.clone(),
            molt_version: "0.1.0".into(),
            self_repo: RepoRef {
                owner: "acme".into(),
                repo: "molt".into(),
            },
        };
        let (handle, events) = molt_engine::spawn(deps, settings);
        Engine {
            handle,
            events,
            seen: Vec::new(),
        }
    }

    /// Run one check of every app with no latency and no scan delay, then stop: leaves a
    /// `check-cache.json` on disk, as a previous session would have.
    pub async fn persist_a_check_cache(&self) {
        let saved_scan = *self.platform.0.scan_delay.lock().unwrap();
        *self.platform.0.scan_delay.lock().unwrap() = Duration::ZERO;
        self.releases.set_fixed_latency(Some(Duration::ZERO));
        let mut e = self.start();
        e.ready().await;
        let summary = e.check(molt_engine::command::Selection::All).await;
        assert_eq!(summary.counts.available as usize, self.n, "{summary:?}");
        e.stop().await;
        self.releases.set_fixed_latency(None);
        self.releases.forget_etags();
        *self.platform.0.scan_delay.lock().unwrap() = saved_scan;
        // `Stopped` can arrive while a flush that began at the end of the batch is still
        // writing (a second flush sees the dirty flag already clear and returns at once).
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !self.paths.check_cache_file().exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the check cache was never written"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}
