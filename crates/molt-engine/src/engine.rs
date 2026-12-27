//! The engine task: shared state, the command loop, events, and shutdown.
//!
//! Design: `docs/decisions/D10-engine.md`. In short, one `Inner` is shared (`Arc`) by the
//! command loop, the config worker, every job task and every installer watcher. Mutable
//! state sits behind one `std::sync::Mutex` that is never held across an `.await`; IO
//! happens outside it. Events that describe a row are built and sent while that mutex is
//! held, so two tasks touching one row can't reorder its `AppState`s.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use molt_core::activity::{ActivityEntry, ActivityKind};
use molt_core::config::{AppDef, Config, ConfigError};
use molt_core::state::{CheckCache, StateFile};
use molt_core::{AppKey, MoltError};
use molt_github::{Quota, ReleaseSource};
use molt_install::fs::FsOps;
use molt_platform::Platform;
use molt_store::{SecretStore, Store};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use crate::clock::Clock;
use crate::command::{Command, Query, QuitImpact};
use crate::event::{Banner, BannerKind, Event, Toast, ToastAction, ToastKind, ToastLevel};
use crate::event::{TokenStatus, UndoOffer};
use crate::inventory::InventoryCache;
use crate::job::{JobId, JobInfo, UndoId};
use crate::rows::Row;
use crate::sched::{LockHolder, Sched};
use crate::{EngineDeps, EngineSettings, Envelope, EventSender, Inbox};

/// The five backends as one type parameter, so the rest of the engine is generic over
/// `B: Bk` instead of five parameters.
pub(crate) trait Bk: Send + Sync + 'static {
    type P: Platform;
    type R: ReleaseSource;
    type F: FsOps + 'static;
    type S: SecretStore;
    type C: Clock;
}

type Backends<P, R, F, S, C> = fn() -> (P, R, F, S, C);

pub(crate) struct Bind<P, R, F, S, C>(PhantomData<Backends<P, R, F, S, C>>);

impl<P, R, F, S, C> Bk for Bind<P, R, F, S, C>
where
    P: Platform,
    R: ReleaseSource,
    F: FsOps + 'static,
    S: SecretStore,
    C: Clock,
{
    type P = P;
    type R = R;
    type F = F;
    type S = S;
    type C = C;
}

/// A running job as the scheduler sees it.
#[derive(Debug)]
pub(crate) struct JobEntry {
    pub info: JobInfo,
    pub cancel: CancellationToken,
    /// Past the point of no return (installing): cancel no longer reaches it.
    pub installing: bool,
}

/// What one undo puts back (the single level of T2).
#[derive(Debug, Clone)]
pub(crate) struct UndoData {
    /// App entries to restore, with their position in `apps`.
    pub apps: Vec<(usize, AppDef)>,
    /// Keys to drop before restoring (an app whose key changed, say).
    pub drop_keys: Vec<AppKey>,
    pub categories: Option<Vec<molt_core::config::Category>>,
    pub portable_root: Option<Option<String>>,
    pub activity: Option<Vec<ActivityEntry>>,
}

/// Everything mutable, behind one mutex.
#[derive(Debug)]
pub(crate) struct St {
    pub config: Config,
    /// `config` is a config that loaded and validated this session.
    pub good: bool,
    /// Set while config.json can't be used (at launch, or after a reload).
    pub config_error: Option<ConfigError>,
    /// Portable apps with no folder (D8-F20), reported per app.
    pub folder_unset: BTreeSet<AppKey>,
    pub state: StateFile,
    pub cache: CheckCache,
    pub cache_dirty: bool,
    pub rows: HashMap<AppKey, Row>,
    pub jobs: BTreeMap<JobId, JobEntry>,
    pub quota: Option<Quota>,
    pub banners: Vec<Banner>,
    pub token: TokenStatus,
    pub undo: Option<(UndoOffer, UndoData)>,
    /// Apps whose swap journal this Molt can't read (a newer Molt's): never retried.
    pub journal_blocked: HashMap<AppKey, MoltError>,
    pub shutting_down: bool,
}

pub(crate) struct Inner<B: Bk> {
    pub platform: B::P,
    pub releases: B::R,
    pub fs: B::F,
    pub secrets: B::S,
    pub clock: B::C,
    pub store: Store,
    pub settings: EngineSettings,
    pub events: EventSender,
    pub st: Mutex<St>,
    pub sched: Sched,
    pub inv: InventoryCache,
    pub lock: LockHolder,
    /// Swaps take it shared, relocations exclusively: no swap starts while folders move.
    pub swap_gate: tokio::sync::RwLock<()>,
    /// Cancelled by `Shutdown`: every job and watcher token is a child.
    pub root: CancellationToken,
    /// Woken whenever a job ends (shutdown waits for installs on it).
    pub job_ended: Notify,
    /// Config changes one at a time within this process (the file lock covers others).
    pub cfg_mutex: tokio::sync::Mutex<()>,
    /// Held across a check-cache flush, so a second flush (shutdown's) waits for one still
    /// writing instead of seeing the dirty flag clear and returning before the file is there.
    pub cache_flush: std::sync::Mutex<()>,
    /// Held across every read-change-write of state.json in this process (the update lock
    /// only keeps other processes out, and swaps here run in parallel).
    pub state_file: std::sync::Mutex<()>,
    /// Startup recovery is owed: it runs the first time this engine takes the update lock.
    pub recovery_pending: std::sync::atomic::AtomicBool,
    /// Held while that recovery runs, so jobs sharing the lock wait for it.
    pub recovery: tokio::sync::Mutex<()>,
    ids: AtomicU64,
    activity_id: AtomicU64,
}

pub(crate) type Eng<B> = Arc<Inner<B>>;

/// Spawn the engine task.
pub(crate) fn start<P, R, F, S, C>(
    deps: EngineDeps<P, R, F, S, C>,
    settings: EngineSettings,
    inbox: Inbox,
    events: EventSender,
) where
    P: Platform,
    R: ReleaseSource,
    F: FsOps + 'static,
    S: SecretStore,
    C: Clock,
{
    let sched = Sched::new(&settings.limits);
    let inner: Eng<Bind<P, R, F, S, C>> = Arc::new(Inner {
        platform: deps.platform,
        releases: deps.releases,
        fs: deps.fs,
        secrets: deps.secrets,
        clock: deps.clock,
        store: deps.store,
        settings,
        events,
        st: Mutex::new(St {
            config: Config::default(),
            good: false,
            config_error: None,
            folder_unset: BTreeSet::new(),
            state: StateFile::default(),
            cache: CheckCache::default(),
            cache_dirty: false,
            rows: HashMap::new(),
            jobs: BTreeMap::new(),
            quota: None,
            banners: Vec::new(),
            token: TokenStatus::None,
            undo: None,
            journal_blocked: HashMap::new(),
            shutting_down: false,
        }),
        sched,
        inv: InventoryCache::default(),
        lock: LockHolder::default(),
        swap_gate: tokio::sync::RwLock::new(()),
        root: CancellationToken::new(),
        job_ended: Notify::new(),
        cfg_mutex: tokio::sync::Mutex::new(()),
        cache_flush: std::sync::Mutex::new(()),
        state_file: std::sync::Mutex::new(()),
        recovery_pending: std::sync::atomic::AtomicBool::new(false),
        recovery: tokio::sync::Mutex::new(()),
        ids: AtomicU64::new(1),
        activity_id: AtomicU64::new(1),
    });
    tokio::spawn(run(inner, inbox));
}

/// Config-changing commands run one at a time, in the order they arrived, on this worker,
/// so a slow folder move never holds up `Cancel` or a query.
type ConfigJob = (
    Command,
    tokio::sync::oneshot::Sender<Result<crate::Ack, MoltError>>,
);

async fn run<B: Bk>(inner: Eng<B>, mut inbox: Inbox) {
    inner.startup().await;
    let (cfg_tx, mut cfg_rx) = mpsc::unbounded_channel::<ConfigJob>();
    let worker = {
        let inner = inner.clone();
        tokio::spawn(async move {
            while let Some((command, reply)) = cfg_rx.recv().await {
                let result = inner.config_command(command).await;
                let _ = reply.send(result);
            }
        })
    };
    while let Some(envelope) = inbox.recv().await {
        match envelope {
            Envelope::Command { command, reply } => {
                if matches!(command, Command::Shutdown) {
                    let _ = reply.send(Ok(crate::Ack::Done));
                    break;
                }
                if crate::config_ops::is_config_command(&command) {
                    let _ = cfg_tx.send((command, reply));
                } else {
                    let result = inner.command(command).await;
                    let _ = reply.send(result);
                }
            }
            Envelope::Query { query, reply } => {
                inner.clone().spawn_query(query, reply);
            }
        }
    }
    drop(cfg_tx);
    inner.shutdown(worker).await;
}

impl<B: Bk> Inner<B> {
    pub fn st(&self) -> MutexGuard<'_, St> {
        self.st.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn next_id(&self) -> u64 {
        self.ids.fetch_add(1, Ordering::Relaxed)
    }

    pub fn emit(&self, event: Event) {
        let _ = self.events.emit(event);
    }

    pub fn now(&self) -> molt_core::Timestamp {
        self.clock.now()
    }

    pub fn os(&self) -> molt_core::host::Os {
        self.platform.host().os
    }

    /// The app's current definition, if it is tracked.
    pub fn def_of(&self, key: &AppKey) -> Option<AppDef> {
        self.st()
            .config
            .apps
            .iter()
            .find(|a| a.key() == *key)
            .cloned()
    }

    /// Emit the whole row (`AppState`). Call with the state lock held.
    pub fn emit_row_locked(&self, st: &St, key: &AppKey) {
        if let Some(snapshot) = crate::rows::snapshot(st, key) {
            self.emit(Event::AppState { app: snapshot });
        }
    }

    pub fn toast(&self, level: ToastLevel, kind: ToastKind, action: Option<ToastAction>) {
        let id = self.next_id();
        self.emit(Event::Toast {
            toast: Toast {
                id,
                level,
                kind,
                action,
            },
        });
    }

    /// Append to the Activity log and tell the UI.
    pub fn activity(&self, kind: ActivityKind) {
        let entry = ActivityEntry {
            id: self.activity_id.fetch_add(1, Ordering::Relaxed),
            at: self.now(),
            kind,
        };
        if let Err(e) = self.store.append_activity(&entry) {
            tracing::warn!("couldn't write the activity log: {e}");
        }
        self.emit(Event::Activity { entry });
    }

    pub fn set_activity_next(&self, next: u64) {
        self.activity_id.store(next, Ordering::Relaxed);
    }

    /// Show a banner (replacing one of the same kind).
    pub fn banner(&self, banner: Banner) {
        let mut st = self.st();
        let kind = banner.kind();
        if st.banners.contains(&banner) {
            return;
        }
        st.banners.retain(|b| b.kind() != kind);
        st.banners.push(banner.clone());
        self.emit(Event::Banner { banner });
    }

    pub fn clear_banner(&self, kind: BannerKind) {
        let mut st = self.st();
        let before = st.banners.len();
        st.banners.retain(|b| b.kind() != kind);
        if st.banners.len() != before {
            self.emit(Event::BannerCleared { kind });
        }
    }

    /// Record a new single-level undo and announce it.
    pub fn offer_undo(&self, action: crate::event::UndoAction, data: UndoData) -> UndoId {
        let id = UndoId(self.next_id());
        let offer = UndoOffer { id, action };
        self.st().undo = Some((offer.clone(), data));
        self.emit(Event::UndoChanged { undo: Some(offer) });
        id
    }

    /// Pick up a new quota from the release source, if it changed.
    pub fn note_quota(&self) {
        let Some(quota) = self.releases.last_quota() else {
            return;
        };
        let mut st = self.st();
        if st.quota != Some(quota) {
            st.quota = Some(quota);
            self.emit(Event::Quota { quota });
        }
    }

    /// Persist the check cache if a check changed it.
    pub fn flush_cache(&self) {
        let _writing = self
            .cache_flush
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let cache = {
            let mut st = self.st();
            if !st.cache_dirty {
                return;
            }
            st.cache_dirty = false;
            crate::rows::cache_with_rows(&st)
        };
        if let Err(e) = self.store.save_check_cache(&cache) {
            tracing::warn!("couldn't save the check cache: {e}");
        }
    }

    /// Change state.json: read it afresh, edit, save. Call with a share of the update lock
    /// held, so no other process writes it meanwhile.
    pub fn change_state(&self, edit: impl FnOnce(&mut StateFile)) -> Result<(), MoltError> {
        let _writing = self
            .state_file
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut disk = self.store.load_state()?;
        edit(&mut disk);
        self.store.save_state(&disk)?;
        self.st().state = disk;
        Ok(())
    }

    /// Pick up what another Molt process recorded since state.json was last read. One that
    /// can't be read changes nothing here; the next save reports it.
    pub fn reload_state(&self) {
        let _writing = self
            .state_file
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match self.store.load_state() {
            Ok(disk) => self.st().state = disk,
            Err(e) => tracing::warn!("couldn't read state.json: {e}"),
        }
    }

    pub fn quit_impact(&self) -> QuitImpact {
        let st = self.st();
        let mut impact = QuitImpact::default();
        for job in st.jobs.values() {
            match job.info.op {
                molt_core::status::Operation::Check => impact.checks += 1,
                _ if job.installing => impact.installs += 1,
                _ => impact.downloads += 1,
            }
        }
        for (key, row) in &st.rows {
            if row.watch.is_some() {
                impact.watching.push(key.clone());
            }
        }
        impact.watching.sort();
        impact
    }

    fn installs_running(&self) -> u32 {
        self.st().jobs.values().filter(|j| j.installing).count() as u32
    }

    /// Quit (Q6, D3): cancel what can be cancelled, let installs finish, flush, stop.
    async fn shutdown(self: &Arc<Self>, worker: tokio::task::JoinHandle<()>) {
        self.st().shutting_down = true;
        self.root.cancel();
        let mut announced = None;
        loop {
            let notified = self.job_ended.notified();
            let installs = self.installs_running();
            if announced != Some(installs) {
                self.emit(Event::ShuttingDown { installs });
                announced = Some(installs);
            }
            if installs == 0 && self.st().jobs.is_empty() {
                break;
            }
            // A job that ends wakes us; a periodic look covers one that ended between the
            // count and the wait.
            let _ = tokio::time::timeout(std::time::Duration::from_millis(200), notified).await;
        }
        let _ = worker.await;
        self.flush_cache();
        self.emit(Event::Stopped);
    }

    fn spawn_query(
        self: Arc<Self>,
        query: Query,
        mut reply: tokio::sync::oneshot::Sender<Result<crate::Reply, MoltError>>,
    ) {
        tokio::spawn(async move {
            // A caller that dropped its `Pending` abandons the query (Add-sheet debounce).
            tokio::select! {
                result = self.query(query) => { let _ = reply.send(result); }
                () = reply.closed() => {}
            }
        });
    }
}
