//! Fakes for the engine tests: a release source, a platform, a clock, and a harness that
//! runs an engine on a temp-dir store. Nothing here reads the host's OS, arch or release,
//! and nothing touches the user's folders, keyring or config.
#![allow(dead_code)]

pub mod perf;

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use molt_core::assets::InstallerCommand;
use molt_core::config::{AppDef, Config};
use molt_core::host::{Arch, HostInfo, Os};
use molt_core::inventory::{InventoryRecord, LaunchTarget, ProcessRecord};
use molt_core::release::{Asset, Release, ReleaseQuery};
use molt_core::status::{AppSnapshot, RowState};
use molt_core::{AppKey, AppType, MoltError, RepoRef, Timestamp};
use molt_engine::command::Selection;
use molt_engine::event::Event;
use molt_engine::{
    Clock, Command, EngineDeps, EngineHandle, EngineSettings, EventStream, Limits, Query, Reply,
};
use molt_github::{DownloadProgress, Expected, GithubToken, Quota, ReleaseSource};
use molt_install::fs::StdFs;
use molt_platform::{BundleCheck, Extracted, InventoryScope, Platform, ProcessExit};
use molt_store::{MemorySecretStore, MoltPaths, Store};
use tokio_util::sync::CancellationToken;

pub const NOW: i64 = 1_765_360_000_000;

pub fn linux() -> HostInfo {
    HostInfo {
        os: Os::Linux,
        arch: Arch::X64,
        os_release: None,
    }
}

pub fn windows() -> HostInfo {
    HostInfo {
        os: Os::Windows,
        arch: Arch::X64,
        os_release: None,
    }
}

pub fn repo(name: &str) -> RepoRef {
    RepoRef {
        owner: "acme".into(),
        repo: name.into(),
    }
}

pub fn key(name: &str, t: AppType) -> AppKey {
    AppKey::new(repo(name), t)
}

pub fn portable(name: &str, dir: &Path) -> AppDef {
    let mut def = AppDef::new(repo(name), AppType::Portable);
    def.dir = Some(dir.to_string_lossy().into_owned());
    def
}

pub fn installer(name: &str) -> AppDef {
    AppDef::new(repo(name), AppType::Installer)
}

pub fn asset(name: &str) -> Asset {
    Asset {
        name: name.into(),
        size: 0,
        download_url: format!("https://downloads.example.test/{name}"),
        digest: None,
    }
}

pub fn release(tag: &str, assets: &[&str]) -> Release {
    Release {
        tag: tag.into(),
        name: None,
        prerelease: false,
        draft: false,
        published_at: Some(Timestamp(NOW - 86_400_000)),
        notes: None,
        html_url: Some(format!("https://example.test/releases/{tag}")),
        assets: assets.iter().map(|a| asset(a)).collect(),
    }
}

/// A zip with `files` (`path`, contents).
pub fn zip_bytes(files: &[(&str, &str)]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts: zip::write::SimpleFileOptions =
            zip::write::SimpleFileOptions::default().unix_permissions(0o755);
        for (name, body) in files {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }
    buf.into_inner()
}

// ---- clock ---------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct FakeClock(pub Arc<AtomicI64>);

impl Default for FakeClock {
    fn default() -> Self {
        FakeClock(Arc::new(AtomicI64::new(NOW)))
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Timestamp {
        Timestamp(self.0.load(Ordering::SeqCst))
    }
}

// ---- releases ------------------------------------------------------------------------------

#[derive(Default)]
pub struct RelInner {
    pub releases: Mutex<HashMap<String, Result<Release, MoltError>>>,
    /// Errors served (in order) before the release, per repo.
    pub errors: Mutex<HashMap<String, VecDeque<MoltError>>>,
    /// Errors served to the next requests, whichever repo they are for.
    pub next_errors: Mutex<VecDeque<MoltError>>,
    pub delay: Mutex<HashMap<String, Duration>>,
    pub files: Mutex<HashMap<String, Vec<u8>>>,
    /// Chunks per download, and a pause after each.
    pub chunks: AtomicUsize,
    pub chunk_delay: Mutex<Duration>,
    pub quota: Mutex<Option<Quota>>,
    pub latest_calls: AtomicUsize,
    pub downloads: AtomicUsize,
    pub token: Mutex<Option<String>>,
    /// Errors served to the next checksum lookups.
    pub checksum_errors: Mutex<VecDeque<MoltError>>,
}

#[derive(Clone, Default)]
pub struct FakeReleases(pub Arc<RelInner>);

impl FakeReleases {
    pub fn new() -> Self {
        let r = FakeReleases::default();
        r.0.chunks.store(4, Ordering::SeqCst);
        r
    }

    pub fn set(&self, name: &str, rel: Release) {
        self.0
            .releases
            .lock()
            .unwrap()
            .insert(format!("acme/{name}"), Ok(rel));
    }

    pub fn fail(&self, name: &str, e: MoltError) {
        self.0
            .releases
            .lock()
            .unwrap()
            .insert(format!("acme/{name}"), Err(e));
    }

    pub fn then_ok_after(&self, name: &str, errors: Vec<MoltError>) {
        self.0
            .errors
            .lock()
            .unwrap()
            .insert(format!("acme/{name}"), errors.into());
    }

    pub fn delay(&self, name: &str, d: Duration) {
        self.0
            .delay
            .lock()
            .unwrap()
            .insert(format!("acme/{name}"), d);
    }

    pub fn file(&self, asset_name: &str, bytes: Vec<u8>) {
        self.0.files.lock().unwrap().insert(
            format!("https://downloads.example.test/{asset_name}"),
            bytes,
        );
    }
}

impl ReleaseSource for FakeReleases {
    async fn latest_release(&self, repo: &RepoRef, _: &ReleaseQuery) -> Result<Release, MoltError> {
        self.0.latest_calls.fetch_add(1, Ordering::SeqCst);
        let name = format!("{}/{}", repo.owner, repo.repo);
        let delay = self.0.delay.lock().unwrap().get(&name).copied();
        if let Some(d) = delay {
            tokio::time::sleep(d).await;
        }
        if let Some(e) = self.0.next_errors.lock().unwrap().pop_front() {
            return Err(e);
        }
        if let Some(e) = self
            .0
            .errors
            .lock()
            .unwrap()
            .get_mut(&name)
            .and_then(VecDeque::pop_front)
        {
            return Err(e);
        }
        self.0
            .releases
            .lock()
            .unwrap()
            .get(&name)
            .cloned()
            .unwrap_or(Err(MoltError::RepoMissing))
    }

    async fn releases_since(
        &self,
        repo: &RepoRef,
        q: &ReleaseQuery,
        _: &str,
    ) -> Result<Vec<Release>, MoltError> {
        self.latest_release(repo, q).await.map(|r| vec![r])
    }

    async fn quota(&self, _: Option<&GithubToken>) -> Result<Quota, MoltError> {
        Ok(self.0.quota.lock().unwrap().unwrap_or(Quota {
            limit: 60,
            remaining: 60,
            reset: Timestamp(NOW + 3_600_000),
            authenticated: false,
        }))
    }

    fn last_quota(&self) -> Option<Quota> {
        *self.0.quota.lock().unwrap()
    }

    fn set_token(&self, token: Option<GithubToken>) {
        *self.0.token.lock().unwrap() = token.map(|t| t.expose().to_owned());
    }

    async fn download(
        &self,
        asset: &Asset,
        dest: &Path,
        progress: &(dyn Fn(DownloadProgress) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<u64, MoltError> {
        self.0.downloads.fetch_add(1, Ordering::SeqCst);
        let bytes = self
            .0
            .files
            .lock()
            .unwrap()
            .get(&asset.download_url)
            .cloned()
            .ok_or_else(|| MoltError::DownloadFailed {
                status: Some(404),
                detail: "no such file".into(),
            })?;
        let chunks = self.0.chunks.load(Ordering::SeqCst).max(1);
        let pause = *self.0.chunk_delay.lock().unwrap();
        let total = bytes.len() as u64;
        let mut file = std::fs::File::create(dest).unwrap();
        let step = bytes.len().div_ceil(chunks).max(1);
        let mut done = 0usize;
        for part in bytes.chunks(step) {
            if cancel.is_cancelled() {
                return Err(MoltError::Cancelled);
            }
            file.write_all(part).unwrap();
            done += part.len();
            progress(DownloadProgress {
                bytes: done as u64,
                total: Some(total),
            });
            if !pause.is_zero() {
                tokio::time::sleep(pause).await;
            }
        }
        Ok(total)
    }

    async fn checksum_from_release(
        &self,
        _: &Release,
        _: &str,
    ) -> Result<Option<Expected>, MoltError> {
        if let Some(e) = self.0.checksum_errors.lock().unwrap().pop_front() {
            return Err(e);
        }
        Ok(None)
    }
}

// ---- platform ------------------------------------------------------------------------------

pub struct PlatInner {
    pub host: HostInfo,
    pub inventory: Mutex<Vec<InventoryRecord>>,
    pub scans: AtomicUsize,
    pub probes: AtomicUsize,
    pub scan_delay: Mutex<Duration>,
    pub processes: Mutex<Vec<ProcessRecord>>,
    pub opened: Mutex<Vec<String>>,
    pub installers_opened: Mutex<Vec<PathBuf>>,
    pub run_delay: Mutex<Duration>,
    /// Running silent installs per lane ("msi" / "other"), and the most seen at once.
    pub active: Mutex<HashMap<String, usize>>,
    pub max_active: Mutex<HashMap<String, usize>>,
    pub ran: Mutex<Vec<InstallerCommand>>,
    /// Installed by a silent install: the installer file name's prefix -> its record.
    pub installs: Mutex<HashMap<String, InventoryRecord>>,
    pub exit: Mutex<ProcessExit>,
}

#[derive(Clone)]
pub struct FakePlatform(pub Arc<PlatInner>);

impl FakePlatform {
    pub fn new(host: HostInfo) -> Self {
        FakePlatform(Arc::new(PlatInner {
            host,
            inventory: Mutex::new(Vec::new()),
            scans: AtomicUsize::new(0),
            probes: AtomicUsize::new(0),
            scan_delay: Mutex::new(Duration::ZERO),
            processes: Mutex::new(Vec::new()),
            opened: Mutex::new(Vec::new()),
            installers_opened: Mutex::new(Vec::new()),
            run_delay: Mutex::new(Duration::ZERO),
            active: Mutex::new(HashMap::new()),
            max_active: Mutex::new(HashMap::new()),
            ran: Mutex::new(Vec::new()),
            installs: Mutex::new(HashMap::new()),
            exit: Mutex::new(ProcessExit {
                code: Some(0),
                timed_out: false,
                needs_elevation: false,
            }),
        }))
    }

    pub fn scans(&self) -> usize {
        self.0.scans.load(Ordering::SeqCst)
    }

    pub fn set_inventory(&self, records: Vec<InventoryRecord>) {
        *self.0.inventory.lock().unwrap() = records;
    }
}

pub fn record(name: &str, version: &str) -> InventoryRecord {
    InventoryRecord {
        name: name.into(),
        version: version.into(),
        flavor: None,
        path: None,
        location: None,
    }
}

impl Platform for FakePlatform {
    fn host(&self) -> &HostInfo {
        &self.0.host
    }

    async fn installed_apps(&self, _: InventoryScope) -> Result<Vec<InventoryRecord>, MoltError> {
        self.0.scans.fetch_add(1, Ordering::SeqCst);
        let d = *self.0.scan_delay.lock().unwrap();
        if !d.is_zero() {
            tokio::time::sleep(d).await;
        }
        Ok(self.0.inventory.lock().unwrap().clone())
    }

    async fn probe_installed(&self, needle: &str) -> Result<Vec<InventoryRecord>, MoltError> {
        self.0.probes.fetch_add(1, Ordering::SeqCst);
        let all = self.0.inventory.lock().unwrap().clone();
        Ok(molt_core::inventory::matching(&all, needle, self.0.host.os)
            .into_iter()
            .cloned()
            .collect())
    }

    async fn running_processes(&self) -> Result<Vec<ProcessRecord>, MoltError> {
        Ok(self.0.processes.lock().unwrap().clone())
    }

    async fn signal_process(&self, p: &ProcessRecord, _: bool) -> Result<(), MoltError> {
        self.0.processes.lock().unwrap().retain(|x| x.pid != p.pid);
        Ok(())
    }

    async fn launch_target_for(
        &self,
        _: &InventoryRecord,
    ) -> Result<Option<LaunchTarget>, MoltError> {
        Ok(None)
    }

    async fn launch(&self, target: &Path) -> Result<(), MoltError> {
        self.0
            .opened
            .lock()
            .unwrap()
            .push(target.display().to_string());
        Ok(())
    }

    async fn open(&self, target: &str) -> Result<(), MoltError> {
        self.0.opened.lock().unwrap().push(target.to_owned());
        Ok(())
    }

    async fn open_installer(&self, file: &Path) -> Result<(), MoltError> {
        self.0
            .installers_opened
            .lock()
            .unwrap()
            .push(file.to_path_buf());
        Ok(())
    }

    async fn run(&self, command: &InstallerCommand, _: Duration) -> Result<ProcessExit, MoltError> {
        let lane = if command.program.to_ascii_lowercase().contains("msiexec") {
            "msi"
        } else {
            "other"
        }
        .to_owned();
        {
            let mut active = self.0.active.lock().unwrap();
            let n = active.entry(lane.clone()).or_default();
            *n += 1;
            let mut max = self.0.max_active.lock().unwrap();
            let m = max.entry(lane.clone()).or_default();
            *m = (*m).max(*n);
        }
        self.0.ran.lock().unwrap().push(command.clone());
        let d = *self.0.run_delay.lock().unwrap();
        if !d.is_zero() {
            tokio::time::sleep(d).await;
        }
        // The installer "installs" its app: the inventory shows it.
        let joined = format!("{} {}", command.program, command.args.join(" "));
        let hit = self
            .0
            .installs
            .lock()
            .unwrap()
            .iter()
            .find(|(prefix, _)| joined.contains(prefix.as_str()))
            .map(|(_, r)| r.clone());
        if let Some(rec) = hit {
            let mut inv = self.0.inventory.lock().unwrap();
            inv.retain(|r| r.name != rec.name);
            inv.push(rec);
        }
        *self.0.active.lock().unwrap().get_mut(&lane).unwrap() -= 1;
        Ok(self.0.exit.lock().unwrap().clone())
    }

    async fn extract_bundle(&self, _: &Path, _: &Path) -> Result<Extracted, MoltError> {
        Ok(Extracted::NotHandled)
    }

    async fn verify_bundle(&self, _: &Path) -> Result<BundleCheck, MoltError> {
        Ok(BundleCheck::NoBundle)
    }
}

// ---- the harness -----------------------------------------------------------------------------

pub type Deps = EngineDeps<FakePlatform, FakeReleases, StdFs, MemorySecretStore, FakeClock>;

pub struct Env {
    pub dir: tempfile::TempDir,
    pub paths: MoltPaths,
    pub platform: FakePlatform,
    pub releases: FakeReleases,
    pub clock: FakeClock,
    pub limits: Limits,
    pub check_on_open: bool,
    pub env_token: bool,
}

impl Env {
    pub fn new(host: HostInfo) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let paths = MoltPaths::at(dir.path().join("config"), dir.path().join("data"));
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        Env {
            dir,
            paths,
            platform: FakePlatform::new(host),
            releases: FakeReleases::new(),
            clock: FakeClock::default(),
            limits: Limits::default(),
            check_on_open: true,
            env_token: false,
        }
    }

    pub fn store(&self) -> Store {
        Store::new(self.paths.clone())
    }

    /// A folder for apps, inside the temp dir.
    pub fn apps_dir(&self) -> PathBuf {
        let d = self.dir.path().join("apps");
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    pub fn write_config(&self, apps: Vec<AppDef>) {
        let config = Config {
            apps,
            ..Config::default()
        };
        self.store().save_config(&config).unwrap();
    }

    pub fn config(&self) -> Config {
        self.store().load_config().unwrap()
    }

    pub fn start(&self) -> Engine {
        let deps: Deps = EngineDeps {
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
            check_on_open: self.check_on_open,
            env_token: self.env_token,
        };
        let (handle, events) = molt_engine::spawn(deps, settings);
        Engine {
            handle,
            events,
            seen: Vec::new(),
        }
    }
}

pub struct Engine {
    pub handle: EngineHandle,
    pub events: EventStream,
    pub seen: Vec<Event>,
}

pub const WAIT: Duration = Duration::from_secs(20);

impl Engine {
    /// The next event matching `pred` (events before it are kept in `seen`).
    pub async fn until(&mut self, what: &str, pred: impl Fn(&Event) -> bool) -> Event {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(left, self.events.recv()).await {
                Ok(Some(e)) => {
                    self.seen.push(e.clone());
                    if pred(&e) {
                        return e;
                    }
                }
                Ok(None) => panic!("the engine stopped while waiting for {what}"),
                Err(_) => panic!(
                    "timed out waiting for {what}; saw:\n{:#?}",
                    self.seen.iter().rev().take(15).collect::<Vec<_>>()
                ),
            }
        }
    }

    pub async fn ready(&mut self) {
        self.until("Ready", |e| matches!(e, Event::Ready)).await;
    }

    pub async fn send(&self, c: Command) -> Result<molt_engine::Ack, MoltError> {
        self.handle.send(c).await
    }

    pub async fn check(&mut self, apps: Selection) -> molt_core::outcome::Summary {
        self.send(Command::Check { apps }).await.unwrap();
        self.batch_done().await
    }

    pub async fn batch_done(&mut self) -> molt_core::outcome::Summary {
        match self
            .until("BatchFinished", |e| {
                matches!(e, Event::BatchFinished { .. })
            })
            .await
        {
            Event::BatchFinished { summary, .. } => summary,
            _ => unreachable!(),
        }
    }

    pub async fn snapshot(&self) -> molt_engine::command::EngineSnapshot {
        match self.handle.query(Query::Snapshot).await.unwrap() {
            Reply::Snapshot(s) => *s,
            _ => unreachable!(),
        }
    }

    pub async fn row(&self, key: &AppKey) -> AppSnapshot {
        self.snapshot()
            .await
            .apps
            .into_iter()
            .find(|a| a.key == *key)
            .unwrap_or_else(|| panic!("no row for {key}"))
    }

    /// Every row state the events showed for `key`, in order.
    pub fn states_of(&self, key: &AppKey) -> Vec<RowState> {
        self.seen
            .iter()
            .filter_map(|e| match e {
                Event::AppState { app } if app.key == *key => Some(app.state.clone()),
                _ => None,
            })
            .collect()
    }

    pub async fn stop(mut self) {
        let _ = self.handle.send(Command::Shutdown).await;
        self.until("Stopped", |e| matches!(e, Event::Stopped)).await;
    }
}

/// Every consecutive pair of states follows row-states.md §7.
pub fn assert_transitions(states: &[RowState]) {
    for pair in states.windows(2) {
        assert!(
            pair[0].can_become(&pair[1]),
            "illegal transition {:?} -> {:?} in {states:#?}",
            pair[0],
            pair[1]
        );
    }
}
