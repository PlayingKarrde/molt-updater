//! Per-app jobs: check and update (git-updater `runner.handleRepo`), their batches, the
//! API wrapper (net slots, rate-limit pause, run stop), and the installer watcher.
//!
//! Cancellation points (D10): waiting for a net slot or a rate-limit pause, every API
//! call, waiting for a download slot, the download, verification, and waiting for the
//! update lock or an install lane. Once a job is `installing` it can't be cancelled: the
//! swap and silent installers can't stop part-way. Nothing on disk outside the staging
//! folder changes before that point, so a cancel leaves config, state and journal alone.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use molt_core::activity::ActivityKind;
use molt_core::assets::resolve_asset;
use molt_core::config::{AppDef, default_portable_dir, effective_dir};
use molt_core::error::{NoReleasesReason, RateLimitKind, RunningCheck, WindowReason};
use molt_core::host::Flavor;
use molt_core::inventory::InventoryRecord;
use molt_core::outcome::{AppResult, Outcome, RetypeNotice, SkipReason, Summary, build_summary};
use molt_core::release::{Asset, Release, ReleaseQuery, Verification};
use molt_core::state::{CheckCacheEntry, InstalledRecord, LatestRelease};
use molt_core::status::{
    InstallMethod, InstalledInfo, InstalledSource, Notice, Operation, QueueReason, RowState,
};
use molt_core::version::{align_installed_version, cmp_version, norm_tag};
use molt_core::{AppKey, AppType, MoltError, Timestamp};
use molt_github::{DownloadProgress, Expected, ReleaseSource};
use molt_install::{PortableTarget, RetryPolicy};
use molt_platform::Platform;
use molt_platform::detect::{installed_flavor, installed_version, is_running, matching_processes};
use tokio_util::sync::CancellationToken;

use crate::Ack;
use crate::command::{Selection, UpdateScope};
use crate::engine::{Bk, Inner, JobEntry};
use crate::event::{
    Banner, BannerKind, Event, SelfUpdatePhase, ToastAction, ToastKind, ToastLevel,
};
use crate::job::{BatchId, JobId, JobInfo, Phase};
use crate::rows::{self, Kept, Watch};
use crate::sched::{Lane, LockShare, Pause};

/// How long Molt watches an installer window before giving up (`installer-unfinished`).
pub(crate) const INSTALLER_WATCH: Duration = Duration::from_secs(10 * 60);
/// Silent installers get this long (git-updater's 10 minutes).
pub(crate) const INSTALLER_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// While another process holds the update lock, look again this often.
pub(crate) const LOCK_POLL: Duration = Duration::from_secs(1);
/// A pause with no reset time from GitHub waits this long.
const DEFAULT_PAUSE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy)]
pub(crate) enum Kind {
    Check,
    Update {
        scope: UpdateScope,
        include_held: bool,
        dry_run: bool,
    },
}

/// One batch: its jobs' results in order, and whether a run-stopping error ended it.
#[derive(Debug)]
pub(crate) struct BatchCtl {
    pub id: BatchId,
    pub op: Operation,
    pub generation: u64,
    stopped: Mutex<Option<MoltError>>,
    results: Mutex<Vec<Option<AppResult>>>,
    remaining: AtomicUsize,
    /// Jobs that still need the API: a bad token returns them to their previous result.
    api_pending: Mutex<HashMap<JobId, CancellationToken>>,
    pub cancel: CancellationToken,
}

impl BatchCtl {
    fn stopped(&self) -> Option<MoltError> {
        self.stopped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct JobCtx {
    pub id: JobId,
    /// The app's key when the job started (a retype changes the row's key).
    pub key: AppKey,
    pub op: Operation,
    pub batch: Arc<BatchCtl>,
    pub index: usize,
    pub cancel: CancellationToken,
}

impl JobCtx {
    fn api_done(&self) {
        self.batch
            .api_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

/// What a release lookup and the installed-version detection found (the first half of
/// `handleRepo`).
#[derive(Debug, Clone)]
struct Eval {
    def: AppDef,
    release: Release,
    retyped: Option<RetypeNotice>,
    /// What the inventory lists, before it is aligned with the project's tags.
    listed: Option<String>,
    externally: bool,
    present: bool,
    source: Option<InstalledSource>,
    flavor: Option<Flavor>,
    is_new: bool,
    from: Option<String>,
    to: String,
    record: Option<InstalledRecord>,
}

/// Removes a download's staging folder however the job ends.
struct StagingDir(PathBuf);

impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn latest_of(release: &Release) -> LatestRelease {
    LatestRelease {
        tag: release.tag.clone(),
        version: norm_tag(&release.tag).to_owned(),
        name: release.name.clone(),
        published_at: release.published_at,
        notes: release.notes.clone(),
        html_url: release.html_url.clone(),
    }
}

/// How a finished batch's toast looks. Only a batch that ran to its end without a failure
/// is a success: one that failed or was stopped early is a warning, and one the user cut
/// short is neither.
fn batch_level(summary: &Summary) -> ToastLevel {
    if summary.counts.failed > 0 || summary.stopped_by.is_some() {
        ToastLevel::Warning
    } else if summary.counts.cancelled > 0 {
        ToastLevel::Info
    } else {
        ToastLevel::Success
    }
}

fn result(key: &AppKey, outcome: Outcome) -> AppResult {
    AppResult {
        key: key.clone(),
        outcome,
        from: None,
        to: None,
        asset: None,
        verification: None,
        retyped: None,
    }
}

fn failed(key: &AppKey, error: MoltError) -> AppResult {
    let outcome = if error == MoltError::Cancelled {
        Outcome::Cancelled
    } else {
        Outcome::Failed { error }
    };
    result(key, outcome)
}

/// Is the archive extracted (rather than placed)? git-updater's dry-run wording.
fn is_archive(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        ".zip", ".7z", ".tar.gz", ".tgz", ".tar.xz", ".tar.bz2", ".tar", ".dmg",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

impl<B: Bk> Inner<B> {
    // ---- starting ------------------------------------------------------------------------

    /// `Check` and `Update`: queue one job per app, in order, as one batch.
    pub(crate) fn start_jobs(
        self: &Arc<Self>,
        selection: Selection,
        kind: Kind,
    ) -> Result<Ack, MoltError> {
        // The CLI may have installed something since this process last looked.
        self.reload_state();
        let mut planned: Vec<(AppKey, Operation)> = Vec::new();
        let all = matches!(selection, Selection::All);
        {
            let st = self.st();
            if !st.good {
                return Err(MoltError::Config(st.config_error.clone().unwrap_or(
                    molt_core::config::ConfigError {
                        at: None,
                        problem: molt_core::config::ConfigProblem::MissingOwnerOrRepo,
                    },
                )));
            }
            let keys: Vec<AppKey> = match &selection {
                Selection::All => st.config.apps.iter().map(AppDef::key).collect(),
                Selection::Apps(keys) => {
                    for key in keys {
                        if !st.rows.contains_key(key) {
                            return Err(MoltError::UnknownApp { app: key.clone() });
                        }
                    }
                    keys.clone()
                }
            };
            for key in keys {
                let Some(row) = st.rows.get(&key) else {
                    continue;
                };
                // Already busy: skipped, not restarted (interactions.md §6.1).
                if row.job.is_some() || planned.iter().any(|(k, _)| *k == key) {
                    continue;
                }
                let op = match kind {
                    Kind::Check => Operation::Check,
                    Kind::Update {
                        scope,
                        include_held,
                        ..
                    } => {
                        // The scope picks apps from "all" and from a list that doesn't
                        // ask for held apps; a row's own button (`include_held`) names its
                        // app and always acts on it.
                        if all || !include_held {
                            let keep = match scope {
                                UpdateScope::UpdatesOnly => row.present(),
                                UpdateScope::InstallMissing => !row.present(),
                                UpdateScope::Force | UpdateScope::UpdatesAndInstalls => true,
                            };
                            if !keep {
                                continue;
                            }
                        }
                        if row.present() {
                            Operation::Update
                        } else {
                            Operation::Install
                        }
                    }
                };
                planned.push((key, op));
            }
        }
        if all && matches!(kind, Kind::Check) {
            let me = self.clone();
            tokio::spawn(async move { me.self_update_check_banner().await });
        }
        if planned.is_empty() {
            return Ok(Ack::Started {
                batch: None,
                jobs: Vec::new(),
            });
        }
        let op = match kind {
            Kind::Check => Operation::Check,
            Kind::Update { .. } => Operation::Update,
        };
        let batch = Arc::new(BatchCtl {
            id: BatchId(self.next_id()),
            op,
            generation: self.inv.begin_batch(),
            stopped: Mutex::new(None),
            results: Mutex::new(vec![None; planned.len()]),
            remaining: AtomicUsize::new(planned.len()),
            api_pending: Mutex::new(HashMap::new()),
            cancel: self.root.child_token(),
        });
        self.emit(Event::BatchStarted {
            batch: batch.id,
            op,
            apps: planned.len() as u32,
        });
        // All of them before any starts: one that fails at once stops the others, which it
        // can only do to those it can see.
        let jobs: Vec<JobCtx> = planned
            .into_iter()
            .enumerate()
            .map(|(index, (key, op))| self.register_job(&batch, index, key, op, kind))
            .collect();
        let ids = jobs.iter().map(|ctx| ctx.id).collect();
        for ctx in jobs {
            let me = self.clone();
            tokio::spawn(async move {
                let result = match kind {
                    Kind::Check => me.run_check(&ctx).await,
                    Kind::Update {
                        scope,
                        include_held,
                        dry_run,
                    } => me.run_update(&ctx, scope, include_held, dry_run).await,
                };
                me.finish_job(&ctx, result);
            });
        }
        Ok(Ack::Started {
            batch: Some(batch.id),
            jobs: ids,
        })
    }

    fn register_job(
        &self,
        batch: &Arc<BatchCtl>,
        index: usize,
        key: AppKey,
        op: Operation,
        kind: Kind,
    ) -> JobCtx {
        let id = JobId(self.next_id());
        let cancel = batch.cancel.child_token();
        let info = JobInfo {
            id,
            app: Some(key.clone()),
            op,
            batch: Some(batch.id),
            running: true,
            started_at: Some(self.now()),
        };
        batch
            .api_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, cancel.clone());
        let mut st = self.st();
        st.jobs.insert(
            id,
            JobEntry {
                info,
                cancel: cancel.clone(),
                installing: false,
            },
        );
        if let Some(row) = st.rows.get_mut(&key) {
            // A manual check or update while an installer window is watched stops watching.
            if let Some(watch) = row.watch.take() {
                watch.token.cancel();
            }
            row.job = Some(id);
            let next = match kind {
                Kind::Check => RowState::Checking,
                Kind::Update { .. } => {
                    row.last_op = Some(op);
                    RowState::Queued {
                        op,
                        reason: QueueReason::DownloadSlot,
                    }
                }
            };
            row.set(next);
        }
        self.emit(Event::JobStarted {
            job: id,
            batch: Some(batch.id),
            app: Some(key.clone()),
            op,
        });
        self.emit_row_locked(&st, &key);
        JobCtx {
            id,
            key,
            op,
            batch: batch.clone(),
            index,
            cancel,
        }
    }

    // ---- finishing -------------------------------------------------------------------------

    fn finish_job(&self, ctx: &JobCtx, mut result: AppResult) {
        // A job a bad token stopped returns to its previous result (interactions.md §6.2).
        if result.outcome == Outcome::Cancelled && ctx.batch.stopped().is_some() {
            result.outcome = Outcome::Skipped {
                reason: SkipReason::RunStopped,
            };
        }
        {
            let mut st = self.st();
            st.jobs.remove(&ctx.id);
            let key = result.key.clone();
            let def = st.config.apps.iter().find(|a| a.key() == key).cloned();
            let record_tag = st.state.apps.get(&key).map(|r| r.tag.clone());
            if let Some(row) = st.rows.get_mut(&key)
                && row.job == Some(ctx.id)
            {
                row.job = None;
                let next = match &result.outcome {
                    Outcome::Current => Some(RowState::Current),
                    Outcome::Available => def
                        .as_ref()
                        .map(|d| rows::rederive(d, row, record_tag.as_deref())),
                    Outcome::Updated => Some(RowState::Updated),
                    Outcome::Installed => Some(RowState::Installed),
                    Outcome::Failed { error } => RowState::for_failure(error),
                    Outcome::WaitingForInstaller => None,
                    Outcome::DryRun { .. } | Outcome::Skipped { .. } | Outcome::Cancelled => {
                        Some(row.prev.clone())
                    }
                };
                if let Some(next) = next {
                    row.set(next);
                }
            }
            self.emit_row_locked(&st, &key);
        }
        self.emit(Event::JobFinished {
            job: ctx.id,
            result: result.clone(),
        });
        let done = {
            let mut results = ctx
                .batch
                .results
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            // A check of several apps gets one entry, when they are all done.
            if result.is_news() && (ctx.op != Operation::Check || results.len() == 1) {
                self.activity(ActivityKind::Job {
                    operation: ctx.op,
                    result: result.clone(),
                });
            }
            results[ctx.index] = Some(result);
            ctx.batch.remaining.fetch_sub(1, Ordering::AcqRel) == 1
        };
        if done {
            self.finish_batch(&ctx.batch);
        }
        self.job_ended.notify_waiters();
    }

    fn finish_batch(&self, batch: &BatchCtl) {
        let results: Vec<AppResult> = batch
            .results
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .flatten()
            .cloned()
            .collect();
        let mut summary = build_summary(&results);
        if let Some(stopped) = batch.stopped() {
            summary.stopped_by = Some(stopped.clone());
            self.toast(
                ToastLevel::Error,
                ToastKind::RunStopped {
                    error: stopped.clone(),
                },
                Some(ToastAction::AddToken),
            );
            self.activity(ActivityKind::RunStopped { error: stopped });
        }
        let news: Vec<AppResult> = results.iter().filter(|r| r.is_news()).cloned().collect();
        let dry = summary.counts.would_update + summary.counts.would_install > 0;
        let logged =
            !dry && (!news.is_empty() || batch.op == Operation::Check && results.len() > 1);
        if logged && results.len() > 1 {
            self.activity(ActivityKind::Batch {
                operation: batch.op,
                counts: summary.counts.clone(),
                results: news,
            });
        }
        let choose: Vec<AppKey> = results
            .iter()
            .filter(|r| {
                matches!(
                    &r.outcome,
                    Outcome::Failed {
                        error: MoltError::ChooseAsset { .. }
                    }
                )
            })
            .map(|r| r.key.clone())
            .collect();
        if !choose.is_empty() {
            self.toast(
                ToastLevel::Warning,
                ToastKind::NeedsChoice { apps: choose },
                None,
            );
        }
        self.toast(
            batch_level(&summary),
            ToastKind::BatchFinished {
                op: batch.op,
                counts: summary.counts.clone(),
            },
            logged.then_some(ToastAction::ViewActivity {
                batch: Some(batch.id),
            }),
        );
        self.emit(Event::BatchFinished {
            batch: batch.id,
            summary,
        });
        self.flush_cache();
    }

    // ---- API calls ------------------------------------------------------------------------

    /// One API call: waits out a rate-limit pause, takes a net slot, can be cancelled. A
    /// rate limit pauses every API-needing job and this one retries once after the wait;
    /// a bad token stops the rest of the batch's API work (`stopRun`).
    async fn api<T, Fut>(
        &self,
        ctx: &JobCtx,
        resume: &RowState,
        mut call: impl FnMut() -> Fut,
    ) -> Result<T, MoltError>
    where
        Fut: Future<Output = Result<T, MoltError>>,
    {
        let mut waited = false;
        loop {
            self.wait_gate(ctx, resume).await?;
            let permit = tokio::select! {
                biased;
                () = ctx.cancel.cancelled() => return Err(MoltError::Cancelled),
                p = self.sched.net.acquire() => p.map_err(|_| MoltError::Cancelled)?,
            };
            // A pause may have started while this job waited for its slot.
            if self.sched.gate.current().is_some() {
                drop(permit);
                continue;
            }
            let outcome = tokio::select! {
                biased;
                () = ctx.cancel.cancelled() => Err(MoltError::Cancelled),
                r = call() => r,
            };
            drop(permit);
            self.note_quota();
            match outcome {
                Err(MoltError::RateLimited {
                    limit,
                    authenticated,
                }) if !waited => {
                    waited = true;
                    self.pause_for(limit, authenticated);
                }
                Err(e @ MoltError::BadToken { .. }) => {
                    self.stop_batch(ctx, &e);
                    return Err(e);
                }
                other => return other,
            }
        }
    }

    fn pause_for(&self, limit: RateLimitKind, authenticated: bool) {
        let now = self.now();
        let (wait, reset, throttled) = match limit {
            RateLimitKind::Primary { reset } => {
                let wait = reset
                    .map(|r| Duration::from_millis((r.0 - now.0).max(0) as u64 + 1000))
                    .unwrap_or(DEFAULT_PAUSE);
                (wait, reset, false)
            }
            RateLimitKind::Secondary { retry_after_secs } => {
                let wait = retry_after_secs.map_or(DEFAULT_PAUSE, Duration::from_secs);
                (wait, None, true)
            }
        };
        let reset = reset.or(Some(Timestamp(now.0 + wait.as_millis() as i64)));
        let fresh = self.sched.gate.start(Pause {
            until: tokio::time::Instant::now() + wait,
            reset,
            throttled,
        });
        if fresh {
            self.emit(Event::RateLimitPaused { reset, throttled });
            self.banner(Banner::RateLimited {
                reset,
                throttled,
                authenticated,
            });
        }
    }

    /// Wait while API calls are paused, showing `waiting-github` with the countdown.
    async fn wait_gate(&self, ctx: &JobCtx, resume: &RowState) -> Result<(), MoltError> {
        // Quota already at zero: wait for the reset instead of spending a failing request.
        if let Some(q) = self.st().quota
            && q.remaining == 0
            && q.reset > self.now()
        {
            self.pause_for(
                RateLimitKind::Primary {
                    reset: Some(q.reset),
                },
                q.authenticated,
            );
        }
        let mut shown = false;
        while let Some(pause) = self.sched.gate.current() {
            if pause.until <= tokio::time::Instant::now() {
                if self.sched.gate.end_if_over() {
                    self.emit(Event::RateLimitResumed);
                    self.clear_banner(BannerKind::RateLimited);
                }
                continue;
            }
            if !shown {
                self.set_row(
                    &ctx.key,
                    ctx.id,
                    RowState::WaitingGithub {
                        resume_at: pause.reset,
                        throttled: pause.throttled,
                        op: match ctx.op {
                            Operation::Check => Operation::Check,
                            op => op,
                        },
                    },
                );
                shown = true;
            }
            tokio::select! {
                biased;
                () = ctx.cancel.cancelled() => return Err(MoltError::Cancelled),
                () = tokio::time::sleep_until(pause.until) => {}
            }
        }
        if shown {
            self.set_row(&ctx.key, ctx.id, resume.clone());
        }
        Ok(())
    }

    fn stop_batch(&self, ctx: &JobCtx, error: &MoltError) {
        {
            let mut stopped = ctx
                .batch
                .stopped
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if stopped.is_none() {
                *stopped = Some(error.clone());
            }
        }
        if let MoltError::BadToken { token } = error {
            self.banner(Banner::BadToken { token: *token });
        }
        let pending: Vec<(JobId, CancellationToken)> = ctx
            .batch
            .api_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
            .collect();
        for (id, token) in pending {
            if id != ctx.id {
                token.cancel();
            }
        }
    }

    // ---- rows -----------------------------------------------------------------------------

    /// Set a working row's state, if the row still belongs to this job.
    fn set_row(&self, key: &AppKey, job: JobId, state: RowState) {
        let mut st = self.st();
        if let Some(row) = st.rows.get_mut(key)
            && row.job == Some(job)
        {
            row.set(state);
            self.emit_row_locked(&st, key);
        }
    }

    fn mark_installing(&self, job: JobId) {
        if let Some(j) = self.st().jobs.get_mut(&job) {
            j.installing = true;
        }
    }

    pub(crate) fn dir_has_files(&self, dir: &str) -> bool {
        let path = Path::new(dir);
        !dir.is_empty()
            && molt_install::fs::FsOps::exists(&self.fs, path)
            && molt_install::fs::FsOps::read_dir(&self.fs, path).is_ok_and(|n| !n.is_empty())
    }

    /// What the row's Current column shows (git-updater `installed:get`).
    pub(crate) fn installed_info(
        &self,
        def: &AppDef,
        records: Option<&[InventoryRecord]>,
    ) -> Option<InstalledInfo> {
        let os = self.os();
        let needle = def.detect_name();
        let from_inventory = || {
            let records = records?;
            let best = molt_core::inventory::best_match(records, needle, os)?;
            Some(InstalledInfo {
                version: Some(norm_tag(&best.version).to_owned()).filter(|v| !v.is_empty()),
                source: InstalledSource::Inventory,
                flavor: best.flavor,
            })
        };
        match def.app_type {
            AppType::Installer => from_inventory(),
            AppType::Portable => {
                let (config, record) = {
                    let st = self.st();
                    (st.config.clone(), st.state.apps.get(&def.key()).cloned())
                };
                let present = effective_dir(&config, def).is_some_and(|d| self.dir_has_files(&d));
                if present {
                    return Some(InstalledInfo {
                        version: record.map(|r| r.version),
                        source: InstalledSource::Record,
                        flavor: None,
                    });
                }
                // Neither a managed copy nor a record: the user may have installed it by
                // hand (git-updater's inventory fallback).
                if record.is_none() {
                    return from_inventory();
                }
                None
            }
        }
    }

    // ---- the shared first half --------------------------------------------------------------

    async fn latest_release(
        &self,
        ctx: &JobCtx,
        def: &AppDef,
        resume: &RowState,
    ) -> Result<Release, MoltError> {
        let repo = def.repo_ref();
        let query = ReleaseQuery {
            prerelease: def.prerelease,
            tag_prefix: def.tag_prefix.clone(),
        };
        let found = self
            .api(ctx, resume, || self.releases.latest_release(&repo, &query))
            .await;
        match found {
            // Tell "only pre-releases while beta is off" apart (copy.md's third "No
            // releases" row): one more request, only on this failure.
            Err(MoltError::NoReleases {
                why: NoReleasesReason::None,
            }) if !def.prerelease && query.tag_prefix.is_none() => {
                let beta = ReleaseQuery {
                    prerelease: true,
                    tag_prefix: None,
                };
                let any = self
                    .api(ctx, resume, || {
                        self.releases.releases_since(&repo, &beta, "")
                    })
                    .await
                    .unwrap_or_default();
                Err(MoltError::NoReleases {
                    why: if any.iter().any(|r| r.prerelease) {
                        NoReleasesReason::OnlyPrereleases
                    } else {
                        NoReleasesReason::None
                    },
                })
            }
            other => other,
        }
    }

    /// Release lookup, retype (checks only), installed version and the "is it new"
    /// decision: `handleRepo` up to the asset choice.
    async fn evaluate(
        &self,
        ctx: &JobCtx,
        def: &AppDef,
        check: bool,
        force: bool,
        resume: &RowState,
    ) -> Result<Eval, MoltError> {
        let release = self.latest_release(ctx, def, resume).await?;
        let host = self.platform.host();
        let os = host.os;
        let mut def = def.clone();
        // Correct the type before anything reads it; check-time only (git-updater).
        let retyped = if check {
            let config = self.st().config.clone();
            let default = default_portable_dir(&config, &def);
            let notice =
                molt_core::outcome::retype_decision(&def, &release, host, default.as_deref());
            if let Some(n) = &notice {
                def.app_type = n.to;
                if n.to == AppType::Portable {
                    def.dir = n.dir.clone();
                }
            }
            notice
        } else {
            None
        };

        let key = def.key();
        let record = self.st().state.apps.get(&key).cloned();
        let latest = release.tag.clone();
        let needle = def.detect_name().to_owned();
        let generation = ctx.batch.generation;
        let mut records: Option<Arc<Vec<InventoryRecord>>> = None;
        let mut inventory = async || -> Option<Arc<Vec<InventoryRecord>>> {
            if records.is_none() {
                records = self
                    .inv
                    .for_app(&self.platform, &ctx.key, generation)
                    .await
                    .ok();
            }
            records.clone()
        };
        let align = |v: String| -> String {
            if cmp_version(&latest, &v).is_lt() {
                align_installed_version(&v, &latest).unwrap_or(v)
            } else {
                v
            }
        };
        let mut externally = false;
        let mut listed = None;
        let mut source = None;
        let installed = match def.app_type {
            AppType::Installer => {
                let found = inventory()
                    .await
                    .and_then(|r| installed_version(&r, &needle, os).map(str::to_owned));
                source = found.as_ref().map(|_| InstalledSource::Inventory);
                listed = found.clone();
                found.map(align)
            }
            AppType::Portable => match record.as_ref().map(|r| r.version.clone()) {
                Some(v) if !v.is_empty() => {
                    source = Some(InstalledSource::Record);
                    Some(v)
                }
                _ => {
                    let found = inventory()
                        .await
                        .and_then(|r| installed_version(&r, &needle, os).map(str::to_owned));
                    if found.is_some() {
                        externally = true;
                        source = Some(InstalledSource::Inventory);
                    }
                    found.map(align)
                }
            },
        };
        let flavor = if def.app_type == AppType::Installer {
            inventory()
                .await
                .and_then(|r| installed_flavor(&r, &needle, os))
        } else {
            None
        };

        let record_tag = record.as_ref().map(|r| r.tag.as_str());
        let tracked = installed.is_some() || record_tag.is_some();
        let mut is_new = rows::is_newer(&latest, installed.as_deref(), record_tag);
        let dir = {
            let config = self.st().config.clone();
            effective_dir(&config, &def)
        };
        // Recorded as installed but the folder is gone or empty: reinstall. Not for a copy
        // the inventory found elsewhere (git-updater).
        if !is_new
            && !force
            && tracked
            && def.app_type == AppType::Portable
            && !externally
            && dir.as_deref().is_some_and(|d| !self.dir_has_files(d))
        {
            is_new = true;
        }
        let present = match def.app_type {
            AppType::Installer => installed.is_some(),
            AppType::Portable => {
                dir.as_deref().is_some_and(|d| self.dir_has_files(d)) || externally
            }
        };
        let from = installed
            .as_deref()
            .map(|v| norm_tag(v).to_owned())
            .or_else(|| record_tag.map(|t| norm_tag(t).to_owned()));
        Ok(Eval {
            to: norm_tag(&latest).to_owned(),
            def,
            release,
            retyped,
            listed,
            externally,
            present,
            source,
            flavor,
            is_new,
            from,
            record,
        })
    }

    /// The asset to install, with `from`/`to` filled into a chooser error.
    fn pick(&self, eval: &Eval) -> Result<Asset, MoltError> {
        resolve_asset(
            &eval.def,
            &eval.release.assets,
            self.platform.host(),
            eval.flavor,
        )
        .cloned()
        .map_err(|e| match e {
            MoltError::ChooseAsset {
                reason, available, ..
            } => MoltError::ChooseAsset {
                reason,
                from: eval.from.clone(),
                to: Some(eval.to.clone()),
                available,
            },
            e => e,
        })
    }

    /// Store what a check learned on the row and in the check cache.
    fn record_check(&self, key: &AppKey, job: JobId, eval: &Eval, asset: Option<&str>) {
        let now = self.now();
        let latest = latest_of(&eval.release);
        let mut st = self.st();
        st.cache.apps.insert(
            key.clone(),
            CheckCacheEntry {
                checked_at: now,
                latest: latest.clone(),
                asset: asset.map(str::to_owned),
            },
        );
        st.cache_dirty = true;
        if let Some(row) = st.rows.get_mut(key)
            && row.job == Some(job)
        {
            row.latest = Some(latest);
            row.asset = asset.map(str::to_owned);
            row.checked_at = Some(now);
            row.stale = false;
            row.installed = if eval.present {
                Some(InstalledInfo {
                    version: eval.from.clone(),
                    source: eval.source.unwrap_or(InstalledSource::Record),
                    flavor: eval.flavor,
                })
            } else {
                None
            };
        }
    }

    // ---- check ----------------------------------------------------------------------------

    pub(crate) async fn run_check(self: &Arc<Self>, ctx: &JobCtx) -> AppResult {
        loop {
            let key = ctx.key.clone();
            let Some(def) = self.def_of(&key) else {
                return result(&key, Outcome::Cancelled);
            };
            let out = self.check_once(ctx, &def).await;
            ctx.api_done();
            // An install field or beta changed while checking: check again with it
            // (interactions.md §3). A retype changed the key on purpose.
            let now_def = self.def_of(&out.key);
            let expected = match &out.retyped {
                Some(_) => now_def.clone(),
                None => Some(def.clone()),
            };
            if out.outcome != Outcome::Cancelled
                && out.retyped.is_none()
                && !same_install_fields(now_def.as_ref(), expected.as_ref())
            {
                continue;
            }
            return out;
        }
    }

    async fn check_once(self: &Arc<Self>, ctx: &JobCtx, def: &AppDef) -> AppResult {
        let key = def.key();
        let eval = match self
            .evaluate(ctx, def, true, false, &RowState::Checking)
            .await
        {
            Ok(e) => e,
            Err(e) => return failed(&key, e),
        };
        // Persist a retype (git-updater `applyRetypes`): skipped when the target key is
        // already tracked, in which case the result still says what the check found.
        let mut final_key = key.clone();
        if let Some(notice) = &eval.retyped
            && self.apply_retype(&key, notice, ctx.id).await
        {
            final_key = eval.def.key();
        }
        let base = AppResult {
            key: final_key.clone(),
            outcome: Outcome::Current,
            from: eval.from.clone(),
            to: Some(eval.to.clone()),
            asset: None,
            verification: None,
            retyped: eval.retyped.clone(),
        };
        if !eval.is_new {
            self.record_check(&final_key, ctx.id, &eval, None);
            self.end_skip_if_over(&final_key, &eval.release.tag).await;
            return base;
        }
        match self.pick(&eval) {
            Ok(asset) => {
                self.record_check(&final_key, ctx.id, &eval, Some(&asset.name));
                self.end_skip_if_over(&final_key, &eval.release.tag).await;
                AppResult {
                    outcome: Outcome::Available,
                    ..base
                }
            }
            Err(e @ MoltError::ChooseAsset { .. }) => {
                self.record_check(&final_key, ctx.id, &eval, None);
                AppResult {
                    outcome: Outcome::Failed { error: e },
                    ..base
                }
            }
            // Only the choosable failures are reported at check time (git-updater).
            Err(_) => {
                self.record_check(&final_key, ctx.id, &eval, None);
                self.end_skip_if_over(&final_key, &eval.release.tag).await;
                AppResult {
                    outcome: Outcome::Available,
                    ..base
                }
            }
        }
    }

    /// A release newer than the skipped one ends the skip (row-states.md §7.2).
    async fn end_skip_if_over(self: &Arc<Self>, key: &AppKey, latest: &str) {
        let Some(def) = self.def_of(key) else {
            return;
        };
        if !rows::skip_is_over(&def, latest) {
            return;
        }
        let key = key.clone();
        let _ = self
            .change_config(
                &mut |cfg| {
                    if let Some(app) = cfg.apps.iter_mut().find(|a| a.key() == key) {
                        app.skip_version = None;
                    }
                    Ok(())
                },
                Vec::new(),
            )
            .await;
    }

    // ---- update ---------------------------------------------------------------------------

    pub(crate) async fn run_update(
        self: &Arc<Self>,
        ctx: &JobCtx,
        scope: UpdateScope,
        include_held: bool,
        dry_run: bool,
    ) -> AppResult {
        loop {
            let key = ctx.key.clone();
            let Some(def) = self.def_of(&key) else {
                return result(&key, Outcome::Cancelled);
            };
            match self
                .update_once(ctx, &def, scope, include_held, dry_run)
                .await
            {
                Step::Done(r) => return *r,
                // The app's install fields changed before its download started: the job
                // takes the new config (row-states.md §5 "queued").
                Step::Restart => {
                    self.set_row(
                        &key,
                        ctx.id,
                        RowState::Queued {
                            op: ctx.op,
                            reason: QueueReason::DownloadSlot,
                        },
                    );
                    continue;
                }
            }
        }
    }

    async fn update_once(
        self: &Arc<Self>,
        ctx: &JobCtx,
        def: &AppDef,
        scope: UpdateScope,
        include_held: bool,
        dry_run: bool,
    ) -> Step {
        let key = def.key();
        let force = scope == UpdateScope::Force;
        if def.paused && !include_held {
            ctx.api_done();
            return Step::Done(Box::new(result(
                &key,
                Outcome::Skipped {
                    reason: SkipReason::Paused,
                },
            )));
        }
        if let Some(err) = self.st().journal_blocked.get(&key).cloned() {
            ctx.api_done();
            return Step::Done(Box::new(failed(&key, err)));
        }
        let dir = if def.app_type == AppType::Portable {
            let config = self.st().config.clone();
            match effective_dir(&config, def) {
                Some(d) => Some(d),
                None => {
                    ctx.api_done();
                    return Step::Done(Box::new(failed(&key, MoltError::PortableFolderUnset)));
                }
            }
        } else {
            None
        };
        let queued = RowState::Queued {
            op: ctx.op,
            reason: QueueReason::DownloadSlot,
        };
        let eval = match self.evaluate(ctx, def, false, force, &queued).await {
            Ok(e) => e,
            Err(e) => {
                ctx.api_done();
                return Step::Done(Box::new(failed(&key, e)));
            }
        };
        let base = AppResult {
            key: key.clone(),
            outcome: Outcome::Current,
            from: eval.from.clone(),
            to: Some(eval.to.clone()),
            asset: None,
            verification: None,
            retyped: None,
        };
        if !eval.is_new && !force {
            ctx.api_done();
            self.record_check(&key, ctx.id, &eval, None);
            return Step::Done(Box::new(base));
        }
        if rows::is_skipped(def, &eval.release.tag) && !include_held && !force {
            ctx.api_done();
            return Step::Done(Box::new(AppResult {
                outcome: Outcome::Skipped {
                    reason: SkipReason::SkippedVersion,
                },
                ..base
            }));
        }
        let asset = match self.pick(&eval) {
            Ok(a) => a,
            Err(e) => {
                ctx.api_done();
                return Step::Done(Box::new(AppResult {
                    outcome: Outcome::Failed { error: e },
                    ..base
                }));
            }
        };
        let base = AppResult {
            asset: Some(asset.name.clone()),
            ..base
        };
        if dry_run {
            ctx.api_done();
            let plan = match (def.app_type, &dir) {
                (AppType::Installer, _) => format!("install {} silently", asset.name),
                (AppType::Portable, dir) => format!(
                    "{} {} -> {}",
                    if is_archive(&asset.name) {
                        "extract"
                    } else {
                        "place"
                    },
                    asset.name,
                    dir.as_deref().unwrap_or_default()
                ),
            };
            return Step::Done(Box::new(AppResult {
                outcome: Outcome::DryRun {
                    plan,
                    install: !eval.present,
                },
                ..base
            }));
        }

        // The name becomes a file name in Molt's own folders: it must be only that.
        if !is_plain_file_name(&asset.name) {
            ctx.api_done();
            return Step::Done(Box::new(AppResult {
                outcome: Outcome::Failed {
                    error: MoltError::DownloadFailed {
                        status: None,
                        detail: "the release gives it an unusable file name".into(),
                    },
                },
                ..base
            }));
        }

        // A running app blocks installers and portable swaps: say so before downloading.
        if self.app_running(def).await {
            ctx.api_done();
            return Step::Done(Box::new(AppResult {
                outcome: Outcome::Failed {
                    error: MoltError::AppRunning {
                        process: def.repo.clone(),
                        when: RunningCheck::BeforeDownload,
                    },
                },
                ..base
            }));
        }

        // ---- what to verify against ----
        // Looked up before the download, while the row is still queued, so a rate-limit
        // pause shows as `waiting-github` and goes back to `queued` (row-states.md §7).
        // GitHub's digest, else a checksums file in the release (D8-F18 makes an
        // unsupported digest count as none), else a warning.
        let expected = match &asset.digest {
            Some(d) => Some(Expected {
                digest: d.clone(),
                checksums_file: None,
            }),
            None => {
                let looked = self
                    .api(ctx, &queued, || {
                        self.releases
                            .checksum_from_release(&eval.release, &asset.name)
                    })
                    .await;
                match looked {
                    Ok(found) => found,
                    Err(MoltError::Cancelled) => {
                        return Step::Done(Box::new(result(&key, Outcome::Cancelled)));
                    }
                    Err(e) => {
                        ctx.api_done();
                        return Step::Done(Box::new(AppResult {
                            outcome: Outcome::Failed { error: e },
                            ..base
                        }));
                    }
                }
            }
        };
        // No more API calls: a bad token elsewhere no longer stops this job.
        ctx.api_done();

        // ---- download ----
        let permit = tokio::select! {
            biased;
            () = ctx.cancel.cancelled() => return Step::Done(Box::new(result(&key, Outcome::Cancelled))),
            p = self.sched.downloads.acquire() => match p {
                Ok(p) => p,
                Err(_) => return Step::Done(Box::new(result(&key, Outcome::Cancelled))),
            },
        };
        // The job takes its config now: edits made while it was queued apply.
        if !self.still_applies(def, dir.as_deref()) {
            return Step::Restart;
        }
        self.set_row(&key, ctx.id, RowState::Downloading);
        let staging = self.store.paths().staging_dir();
        let dl_dir = staging.join(format!("dl-{}", molt_install::fs::unique_suffix()));
        if let Err(e) = std::fs::create_dir_all(&dl_dir) {
            ctx.api_done();
            return Step::Done(Box::new(failed(
                &key,
                io_error("create the download folder", &dl_dir, &e),
            )));
        }
        let _cleanup = StagingDir(dl_dir.clone());
        let file = dl_dir.join(&asset.name);
        let progress = self.progress_reporter(ctx.id, key.clone());
        let downloaded = tokio::select! {
            biased;
            () = ctx.cancel.cancelled() => Err(MoltError::Cancelled),
            r = self.releases.download(&asset, &file, &progress, &ctx.cancel) => r,
        };
        drop(permit);
        if let Err(e) = downloaded {
            ctx.api_done();
            return Step::Done(Box::new(AppResult {
                outcome: if e == MoltError::Cancelled {
                    Outcome::Cancelled
                } else {
                    Outcome::Failed { error: e }
                },
                ..base
            }));
        }

        // ---- verify ----
        self.set_row(
            &key,
            ctx.id,
            RowState::Verifying {
                method: match &expected {
                    Some(Expected {
                        digest,
                        checksums_file: None,
                    }) => Verification::Digest { algo: digest.algo },
                    Some(Expected {
                        digest,
                        checksums_file: Some(f),
                    }) => Verification::ChecksumsFile {
                        algo: digest.algo,
                        file: f.clone(),
                    },
                    None => Verification::Skipped {
                        why: molt_github::SKIPPED_NO_DIGEST.to_owned(),
                    },
                },
            },
        );
        let verified = {
            let file = file.clone();
            let task = tokio::task::spawn_blocking(move || {
                molt_github::verify_file(&file, expected.as_ref())
            });
            tokio::select! {
                biased;
                () = ctx.cancel.cancelled() => Err(MoltError::Cancelled),
                r = task => r.unwrap_or_else(|e| Err(MoltError::Internal { detail: e.to_string() })),
            }
        };
        let verification = match verified {
            Ok(v) => v,
            Err(MoltError::Cancelled) => {
                return Step::Done(Box::new(result(&key, Outcome::Cancelled)));
            }
            Err(e) => {
                return Step::Done(Box::new(AppResult {
                    outcome: Outcome::Failed { error: e },
                    ..base
                }));
            }
        };
        let base = AppResult {
            verification: Some(verification.clone()),
            ..base
        };

        // ---- install: the update lock, then a lane ----
        let kind = match def.app_type {
            AppType::Portable => None,
            AppType::Installer => match def.installer_kind {
                Some(k) => Some(k),
                None => {
                    let f = file.clone();
                    tokio::task::spawn_blocking(move || molt_install::installer::sniff_file(&f))
                        .await
                        .ok()
                        .flatten()
                }
            },
        };
        // An installer Molt can't identify opens in its own window: no silent switches
        // are guessed, so it needs neither the update lock nor a lane.
        if def.app_type == AppType::Installer && kind.is_none() {
            let opened = self
                .interactive(
                    ctx,
                    &key,
                    &eval,
                    &file,
                    &asset.name,
                    WindowReason::UnknownKind,
                )
                .await;
            return Step::Done(Box::new(AppResult {
                outcome: match opened {
                    Ok(_) => Outcome::WaitingForInstaller,
                    Err(e) => Outcome::Failed { error: e },
                },
                ..base
            }));
        }
        let share = match self.lock_share_waiting(ctx).await {
            Ok(s) => s,
            Err(e) => {
                return Step::Done(Box::new(AppResult {
                    outcome: if e == MoltError::Cancelled {
                        Outcome::Cancelled
                    } else {
                        Outcome::Failed { error: e }
                    },
                    ..base
                }));
            }
        };
        let lane = match (def.app_type, kind) {
            (AppType::Portable, _) => {
                Some(Lane::for_folder(self.os(), dir.as_deref().unwrap_or("")))
            }
            (AppType::Installer, Some(k)) => Some(Lane::for_installer(self.os(), k)),
            // An installer Molt can't identify opens in its own window: no lane.
            (AppType::Installer, None) => None,
        };
        let _lane = match &lane {
            None => None,
            Some(lane) => match self.sched.lanes.try_enter(lane) {
                Some(g) => Some(g),
                None => {
                    self.set_row(
                        &key,
                        ctx.id,
                        RowState::Queued {
                            op: ctx.op,
                            reason: QueueReason::InstallLane,
                        },
                    );
                    tokio::select! {
                        biased;
                        () = ctx.cancel.cancelled() => return Step::Done(Box::new(result(&key, Outcome::Cancelled))),
                        g = self.sched.lanes.enter(lane) => Some(g),
                    }
                }
            },
        };
        // No swap while a relocation moves folders (D9: one pending at a time). Taken before
        // the last look at the config, so the folder can't move after it.
        let gate = match def.app_type {
            AppType::Installer => None,
            AppType::Portable => Some(tokio::select! {
                biased;
                () = ctx.cancel.cancelled() => return Step::Done(Box::new(result(&key, Outcome::Cancelled))),
                g = self.swap_gate.read() => g,
            }),
        };
        if !self.still_applies(def, dir.as_deref()) {
            return Step::Restart;
        }
        // Another Molt may have held the lock to install this very app: look again, or it
        // would be installed twice, with the wrong list of files to replace.
        self.reload_state();
        if self.st().state.apps.get(&key) != eval.record.as_ref() {
            if def.app_type == AppType::Installer {
                let _ = self
                    .inv
                    .refresh_app(&self.platform, &key, def.detect_name())
                    .await;
            }
            return Step::Restart;
        }
        if ctx.cancel.is_cancelled() {
            return Step::Done(Box::new(result(&key, Outcome::Cancelled)));
        }
        // ---- past this point the job can't be cancelled ----
        self.mark_installing(ctx.id);
        let outcome = match def.app_type {
            AppType::Portable => {
                self.install_portable(ctx, def, &eval, &asset, &file, dir.as_deref().unwrap_or(""))
                    .await
            }
            AppType::Installer => {
                self.install_installer(ctx, def, &eval, &asset, &file, kind)
                    .await
            }
        };
        drop(gate);
        drop(share);
        let outcome = match outcome {
            Ok(Installed::Done) => {
                if matches!(verification, Verification::Skipped { .. }) {
                    let mut st = self.st();
                    if let Some(row) = st.rows.get_mut(&key) {
                        row.notice = Some(Notice::Unverified);
                    }
                }
                if eval.present {
                    Outcome::Updated
                } else {
                    Outcome::Installed
                }
            }
            Ok(Installed::Waiting) => Outcome::WaitingForInstaller,
            Err(e) => Outcome::Failed { error: e },
        };
        Step::Done(Box::new(AppResult { outcome, ..base }))
    }

    /// Is the app still defined as the job took it, and does it still live in `dir`? Its
    /// category or the portable root can move it without its own entry changing.
    fn still_applies(&self, def: &AppDef, dir: Option<&str>) -> bool {
        let st = self.st();
        let now = st.config.apps.iter().find(|a| a.key() == def.key());
        same_install_fields(now, Some(def))
            && (def.app_type == AppType::Installer
                || now.and_then(|a| effective_dir(&st.config, a)).as_deref() == dir)
    }

    async fn app_running(&self, def: &AppDef) -> bool {
        match self.platform.running_processes().await {
            Ok(list) => is_running(&list, def.process_name(), self.os()),
            Err(_) => false,
        }
    }

    /// A share of the update lock, waiting (`queued`, reason `updateLock`, banner B6)
    /// while another process holds it.
    pub(crate) async fn lock_share_waiting(
        self: &Arc<Self>,
        ctx: &JobCtx,
    ) -> Result<LockShare, MoltError> {
        let mut shown = false;
        loop {
            match self.lock_share().await {
                Ok(share) => {
                    if shown {
                        self.clear_banner(BannerKind::UpdateLocked);
                    }
                    return Ok(share);
                }
                Err(MoltError::UpdateLocked { pid }) => {
                    if !shown {
                        self.set_row(
                            &ctx.key,
                            ctx.id,
                            RowState::Queued {
                                op: ctx.op,
                                reason: QueueReason::UpdateLock,
                            },
                        );
                        self.banner(Banner::UpdateLocked { pid });
                        shown = true;
                    }
                    tokio::select! {
                        biased;
                        () = ctx.cancel.cancelled() => return Err(MoltError::Cancelled),
                        () = tokio::time::sleep(LOCK_POLL) => {}
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// A share of the update lock now, or `UpdateLocked`. Taking the OS lock runs any
    /// startup recovery that had to wait for it.
    pub(crate) async fn lock_share(self: &Arc<Self>) -> Result<LockShare, MoltError> {
        let store = self.store.clone();
        let share = self
            .lock
            .try_share(move || store.acquire_update_lock())
            .await?;
        self.recover_if_pending().await;
        Ok(share)
    }

    fn progress_reporter(
        &self,
        job: JobId,
        key: AppKey,
    ) -> impl Fn(DownloadProgress) + Send + Sync + use<B> {
        let events = self.events.clone();
        let interval = self.sched.progress_interval;
        let last: Mutex<Option<tokio::time::Instant>> = Mutex::new(None);
        move |p: DownloadProgress| {
            let now = tokio::time::Instant::now();
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            let finished = p.total.is_some_and(|t| p.bytes >= t);
            if last.is_some_and(|l| now.duration_since(l) < interval) && !finished {
                return;
            }
            *last = Some(now);
            let _ = events.emit(Event::Progress {
                job,
                app: Some(key.clone()),
                phase: Phase::Downloading,
                bytes: p.bytes,
                total: p.total,
            });
        }
    }

    async fn install_portable(
        self: &Arc<Self>,
        ctx: &JobCtx,
        def: &AppDef,
        eval: &Eval,
        asset: &Asset,
        file: &Path,
        dir: &str,
    ) -> Result<Installed, MoltError> {
        let key = def.key();
        self.set_row(
            &key,
            ctx.id,
            RowState::Installing {
                method: InstallMethod::Swap,
            },
        );
        // Again just before the swap: the user may have started the app while it
        // downloaded, and a POSIX rename of a running app's folder succeeds (git-updater).
        if self.app_running(def).await {
            return Err(MoltError::AppRunning {
                process: def.repo.clone(),
                when: RunningCheck::BeforeSwap,
            });
        }
        let prev = eval
            .record
            .as_ref()
            .map(|r| r.files.clone())
            .unwrap_or_default();
        let target = PortableTarget {
            dir: PathBuf::from(dir),
            strip: def.strip,
        };
        let journal = self.store.paths().journal_dir();
        let me = self.clone();
        let archive = file.to_path_buf();
        let handle = tokio::runtime::Handle::current();
        let swapped = tokio::task::spawn_blocking(move || {
            handle.block_on(molt_install::install_portable(
                &me.platform,
                &me.fs,
                &journal,
                &archive,
                &target,
                &prev,
                &RetryPolicy::default(),
            ))
        })
        .await
        .unwrap_or_else(|e| {
            Err(MoltError::Internal {
                detail: format!("the install task failed: {e}"),
            })
        });
        let files = match swapped {
            Ok(files) => files,
            Err(MoltError::InstallerNeedsWindow {
                why: WindowReason::LicenceAgreement,
                file: f,
            }) => {
                // The licence is the user's to accept: Molt opens the image and the user
                // installs the app by hand from it (git-updater).
                let kept = self.keep_file(file, &asset.name)?;
                let _ = self.platform.open(&kept.to_string_lossy()).await;
                let mut st = self.st();
                if let Some(row) = st.rows.get_mut(&key) {
                    row.kept = Some(Kept {
                        file: kept,
                        why: WindowReason::LicenceAgreement,
                        installer: false,
                        before: eval.from.clone(),
                    });
                }
                return Err(MoltError::InstallerNeedsWindow {
                    why: WindowReason::LicenceAgreement,
                    file: f,
                });
            }
            Err(e) => return Err(e),
        };
        self.save_record(&key, &eval.release, &asset.name, files)?;
        self.after_install(&key, def, eval).await;
        Ok(Installed::Done)
    }

    async fn install_installer(
        self: &Arc<Self>,
        ctx: &JobCtx,
        def: &AppDef,
        eval: &Eval,
        asset: &Asset,
        file: &Path,
        kind: Option<molt_core::config::InstallerKind>,
    ) -> Result<Installed, MoltError> {
        let key = def.key();
        let Some(kind) = kind else {
            // Never guess silent switches for an unknown installer: open its own window.
            return self
                .interactive(
                    ctx,
                    &key,
                    eval,
                    file,
                    &asset.name,
                    WindowReason::UnknownKind,
                )
                .await;
        };
        self.set_row(
            &key,
            ctx.id,
            RowState::Installing {
                method: InstallMethod::Silent { kind },
            },
        );
        let ran = molt_install::install_silent(
            &self.platform,
            file,
            kind,
            &def.installer_args,
            INSTALLER_TIMEOUT,
        )
        .await;
        match ran {
            Ok(()) => {}
            // A silent install can't show the authorization prompt: open the installer's
            // own window (1603 and refused elevation; git-updater).
            Err(MoltError::InstallerNeedsWindow {
                why: WindowReason::NeedsElevation,
                ..
            }) => {
                return self
                    .interactive(
                        ctx,
                        &key,
                        eval,
                        file,
                        &asset.name,
                        WindowReason::NeedsElevation,
                    )
                    .await;
            }
            Err(e) => return Err(e),
        }
        self.save_record(&key, &eval.release, &asset.name, Vec::new())?;
        self.after_install(&key, def, eval).await;
        Ok(Installed::Done)
    }

    /// Open the installer in its own window and watch for it to finish. When nothing can
    /// be opened, the install fails with `InstallerNeedsWindow`.
    async fn interactive(
        self: &Arc<Self>,
        ctx: &JobCtx,
        key: &AppKey,
        eval: &Eval,
        file: &Path,
        name: &str,
        why: WindowReason,
    ) -> Result<Installed, MoltError> {
        let needs_window = MoltError::InstallerNeedsWindow {
            why,
            file: file.display().to_string(),
        };
        let Ok(kept) = self.keep_file(file, name) else {
            return Err(needs_window);
        };
        if self.platform.open_installer(&kept).await.is_err() {
            return Err(needs_window);
        }
        let kept = Kept {
            file: kept,
            why,
            installer: true,
            before: eval.listed.clone(),
        };
        self.start_watching(key, Some(ctx.id), kept);
        Ok(Installed::Waiting)
    }

    /// Copy a download out of its staging folder so it outlives the job. Each gets a folder
    /// of its own: many projects call their installer `setup.exe`.
    fn keep_file(&self, file: &Path, name: &str) -> Result<PathBuf, MoltError> {
        let dir = self
            .store
            .paths()
            .staging_dir()
            .join(format!("keep-{}", molt_install::fs::unique_suffix()));
        let keep = dir.join(name);
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::copy(file, &keep))
            .map(|_| keep.clone())
            .map_err(|e| io_error("keep the installer", &keep, &e))
    }

    /// Save what was installed, reading state.json afresh under the update lock so a
    /// record the CLI wrote meanwhile isn't lost.
    fn save_record(
        &self,
        key: &AppKey,
        release: &Release,
        asset: &str,
        files: Vec<String>,
    ) -> Result<(), MoltError> {
        let record = InstalledRecord {
            tag: release.tag.clone(),
            version: norm_tag(&release.tag).to_owned(),
            asset_name: Some(asset.to_owned()),
            installed_at: Some(self.now()),
            files,
            extra: Default::default(),
        };
        self.change_state(|disk| {
            disk.apps.insert(key.clone(), record);
        })
    }

    /// After an install: that app's inventory entry is re-read (not the whole inventory)
    /// and the row shows the new version.
    async fn after_install(&self, key: &AppKey, def: &AppDef, eval: &Eval) {
        let records = if def.app_type == AppType::Installer || eval.externally {
            self.inv
                .refresh_app(&self.platform, key, def.detect_name())
                .await
                .ok()
        } else {
            None
        };
        let mut info = self.installed_info(def, records.as_deref().map(Vec::as_slice));
        if def.app_type == AppType::Portable || info.as_ref().is_some_and(|i| i.version.is_none()) {
            info = Some(InstalledInfo {
                version: Some(eval.to.clone()),
                source: if def.app_type == AppType::Portable {
                    InstalledSource::Record
                } else {
                    InstalledSource::Inventory
                },
                flavor: info.and_then(|i| i.flavor),
            });
        }
        let mut st = self.st();
        st.cache.apps.insert(
            key.clone(),
            CheckCacheEntry {
                checked_at: self.now(),
                latest: latest_of(&eval.release),
                asset: None,
            },
        );
        st.cache_dirty = true;
        if let Some(row) = st.rows.get_mut(key) {
            row.installed = info;
            row.latest = Some(latest_of(&eval.release));
            row.stale = false;
            row.checked_at = Some(self.now());
        }
    }

    // ---- the installer watcher --------------------------------------------------------------

    /// Show `waiting-installer` and poll only this app's inventory entry with backoff
    /// (P6) until its version changes (then check it) or 10 minutes pass.
    pub(crate) fn start_watching(self: &Arc<Self>, key: &AppKey, job: Option<JobId>, kept: Kept) {
        let token = self.root.child_token();
        let watch = Watch {
            id: self.next_id(),
            token: token.clone(),
        };
        let id = watch.id;
        {
            let mut st = self.st();
            let Some(row) = st.rows.get_mut(key) else {
                return;
            };
            if job.is_some() && row.job != job {
                return;
            }
            if let Some(old) = row.watch.replace(watch) {
                old.token.cancel();
            }
            row.state = RowState::WaitingInstaller {
                since: self.now(),
                why: kept.why,
            };
            row.kept = Some(kept.clone());
            self.emit_row_locked(&st, key);
        }
        let me = self.clone();
        let key = key.clone();
        tokio::spawn(async move { me.watch(key, kept, id, token).await });
    }

    async fn watch(self: Arc<Self>, key: AppKey, kept: Kept, id: u64, token: CancellationToken) {
        let started = tokio::time::Instant::now();
        let mut delay = Duration::from_secs(3);
        let os = self.os();
        loop {
            tokio::select! {
                biased;
                () = token.cancelled() => return,
                () = tokio::time::sleep(delay) => {}
            }
            let Some(def) = self.def_of(&key) else {
                return;
            };
            let needle = def.detect_name().to_owned();
            if let Ok(records) = self.platform.probe_installed(&needle).await {
                let now = installed_version(&records, &needle, os).map(str::to_owned);
                if now.is_some() && now != kept.before {
                    self.inv
                        .set_app_for_next_batch(&key, Arc::new(records))
                        .await;
                    if !self.stop_watch(&key, id) {
                        return;
                    }
                    let _ = self.start_jobs(Selection::Apps(vec![key.clone()]), Kind::Check);
                    return;
                }
            }
            if started.elapsed() >= INSTALLER_WATCH {
                let mut st = self.st();
                if let Some(row) = st.rows.get_mut(&key)
                    && row.watch.as_ref().is_some_and(|w| w.id == id)
                {
                    row.watch = None;
                    row.set(RowState::InstallerUnfinished);
                    self.emit_row_locked(&st, &key);
                }
                return;
            }
            delay = (delay.mul_f32(1.5)).min(Duration::from_secs(30));
        }
    }

    /// Stop a watcher if it is still the row's. `true` if it was.
    fn stop_watch(&self, key: &AppKey, id: u64) -> bool {
        let mut st = self.st();
        if let Some(row) = st.rows.get_mut(key)
            && row.watch.as_ref().is_some_and(|w| w.id == id)
            && let Some(w) = row.watch.take()
        {
            w.token.cancel();
            return true;
        }
        false
    }

    // ---- close app ---------------------------------------------------------------------------

    /// Close & retry: ask the app to exit (or kill it), wait, then retry the update.
    pub(crate) async fn close_app(self: Arc<Self>, key: AppKey, force: bool) {
        let Some(def) = self.def_of(&key) else {
            return;
        };
        let was_running_row = {
            let mut st = self.st();
            let Some(row) = st.rows.get_mut(&key) else {
                return;
            };
            let running = matches!(row.state, RowState::AppRunning { .. });
            if running {
                row.set(RowState::ClosingApp);
                self.emit_row_locked(&st, &key);
            }
            running
        };
        let os = self.os();
        let needle = def.process_name().to_owned();
        if let Ok(list) = self.platform.running_processes().await {
            for p in matching_processes(&list, &needle, os) {
                // The listed record goes in unchanged, so its start time reaches the
                // pid-reuse check (D8-F22).
                let _ = self.platform.signal_process(p, force).await;
            }
        }
        let mut gone = false;
        for _ in 0..10 {
            if !self.app_running(&def).await {
                gone = true;
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        if !was_running_row {
            return;
        }
        let op = {
            let mut st = self.st();
            let Some(row) = st.rows.get_mut(&key) else {
                return;
            };
            if !gone {
                row.set(row.prev.clone());
                self.emit_row_locked(&st, &key);
                return;
            }
            // Back to the previous result first; the retry queues from there.
            let prev = row.prev.clone();
            row.state = prev;
            row.last_op
        };
        let _ = self.start_jobs(
            Selection::Apps(vec![key]),
            Kind::Update {
                scope: if op == Some(Operation::Install) {
                    UpdateScope::InstallMissing
                } else {
                    UpdateScope::UpdatesAndInstalls
                },
                include_held: true,
                dry_run: false,
            },
        );
    }

    // ---- self-update check ---------------------------------------------------------------------

    /// Check all also checks Molt's own release (banner B7a). Molt can't apply its own
    /// update yet (S18/O6), so the banner offers the release page.
    async fn self_update_check_banner(self: Arc<Self>) {
        // Not while API calls are paused: the apps' checks come first.
        if self.sched.gate.current().is_some() {
            return;
        }
        if let Ok(Some(info)) = self.self_update_info().await {
            self.banner(Banner::SelfUpdate {
                version: info.version,
                phase: SelfUpdatePhase::Available {
                    can_apply: info.can_apply,
                },
            });
        }
    }

    pub(crate) async fn self_update_info(
        &self,
    ) -> Result<Option<crate::command::SelfUpdateInfo>, MoltError> {
        let query = ReleaseQuery {
            prerelease: self.st().config.self_update_prerelease,
            tag_prefix: None,
        };
        let release = {
            let _permit = self.sched.net.acquire().await;
            self.releases
                .latest_release(&self.settings.self_repo, &query)
                .await
        };
        self.note_quota();
        if let Err(MoltError::RateLimited {
            limit,
            authenticated,
        }) = &release
        {
            self.pause_for(*limit, *authenticated);
        }
        let release = release?;
        if cmp_version(&release.tag, &self.settings.molt_version).is_gt() {
            Ok(Some(crate::command::SelfUpdateInfo {
                version: norm_tag(&release.tag).to_owned(),
                can_apply: false,
                notes: release.notes,
            }))
        } else {
            Ok(None)
        }
    }
}

/// A name that stays inside the folder it is joined to, on every OS.
fn is_plain_file_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\\', '\0'])
}

enum Step {
    Done(Box<AppResult>),
    Restart,
}

enum Installed {
    Done,
    Waiting,
}

/// Whether two definitions agree on everything a job's result depends on. Preference
/// fields (skip, pause) apply at the end, so they don't restart a job.
pub(crate) fn same_install_fields(a: Option<&AppDef>, b: Option<&AppDef>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            let strip = |d: &AppDef| {
                let mut d = d.clone();
                d.skip_version = None;
                d.paused = false;
                d.extra = Default::default();
                d
            };
            strip(a) == strip(b)
        }
        (None, None) => true,
        _ => false,
    }
}

pub(crate) fn io_error(op: &str, path: &Path, e: &std::io::Error) -> MoltError {
    MoltError::Io {
        op: op.to_owned(),
        path: path.display().to_string(),
        detail: e.to_string(),
    }
}
