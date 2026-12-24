//! Startup: load the files, recover under the update lock, show the rows, then scan the
//! inventory and fetch the quota in the background.
//!
//! Recovery order (D10, all under the update lock shared with the CLI):
//! 1. every swap journal (`swap::recover_all`): a swap that was cut short is rolled back or
//!    finished; a journal from a newer Molt blocks its app instead;
//! 2. the relocation journal, deciding by the config on disk;
//! 3. swap leftovers beside each folder that holds portable apps;
//! 4. `*.tmp-*` files Molt's atomic writes left (older than an hour), and staging leftovers
//!    older than a day.
//!
//! If another process holds the lock (a CLI update is running), recovery waits: it runs
//! the first time this engine takes the lock. A second engine starting while the first
//! swaps therefore never rolls back the swap in flight.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use molt_core::config::{ConfigError, ConfigProblem, effective_dir};
use molt_core::status::RowState;
use molt_core::{AppKey, AppType, MoltError};
use molt_github::ReleaseSource;
use molt_install::swap::{self, CleanupPolicy};
use molt_store::SecretStore;

use crate::command::Selection;
use crate::config_ops::validate_lenient;
use crate::engine::{Bk, Inner};
use crate::event::{Event, TokenStatus};
use crate::jobs::Kind;
use crate::rows;

/// A `*.tmp-*` file older than this was left by a write that never finished.
pub(crate) const TMP_MAX_AGE: Duration = Duration::from_secs(60 * 60);
/// Staging leftovers (downloads, kept installers) older than this go.
pub(crate) const STAGING_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

fn load_error(e: MoltError) -> ConfigError {
    match e {
        MoltError::Config(c) => c,
        other => ConfigError {
            at: None,
            problem: ConfigProblem::Syntax {
                line: 0,
                column: 0,
                detail: other.to_string(),
            },
        },
    }
}

impl<B: Bk> Inner<B> {
    pub(crate) async fn startup(self: &Arc<Self>) {
        self.emit(Event::Hello {
            protocol: crate::protocol::PROTOCOL_VERSION,
            molt_version: self.settings.molt_version.clone(),
        });
        let store = self.store.clone();
        let loaded = tokio::task::spawn_blocking(move || {
            (
                store.load_config(),
                store.load_state(),
                store.load_check_cache(),
                store.load_activity(),
            )
        })
        .await;
        let (config, state, cache, activity) = match loaded {
            Ok(x) => x,
            Err(e) => (
                Err(MoltError::Internal {
                    detail: e.to_string(),
                }),
                Ok(Default::default()),
                Ok(Default::default()),
                Ok(Vec::new()),
            ),
        };
        let config = config.and_then(|c| match validate_lenient(&c) {
            Ok(unset) => Ok((c, unset)),
            Err(e) => Err(MoltError::Config(e)),
        });
        {
            let mut st = self.st();
            match state {
                Ok(s) => st.state = s,
                Err(e) => tracing::warn!("couldn't read state.json: {e}"),
            }
            st.cache = cache.unwrap_or_default();
            match config {
                Ok((c, unset)) => {
                    st.config = c;
                    st.good = true;
                    st.folder_unset = unset;
                }
                Err(e) => st.config_error = Some(load_error(e)),
            }
        }
        if let Ok(entries) = activity {
            let next = entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
            self.set_activity_next(next);
        }

        // Recovery: now if the lock is free, else the first time this engine takes it.
        self.recovery_pending.store(true, Ordering::Release);
        match self.lock_share().await {
            Ok(share) => drop(share),
            Err(MoltError::UpdateLocked { .. }) => {
                tracing::info!("another Molt holds the update lock; recovery waits for it");
            }
            Err(e) => tracing::warn!("couldn't take the update lock: {e}"),
        }

        self.load_token();

        let error = self.st().config_error.clone();
        if let Some(error) = error {
            self.emit(Event::ConfigUnreadable {
                error,
                at_launch: true,
            });
            self.emit(Event::Ready);
            return;
        }
        let keys: Vec<AppKey> = {
            let mut st = self.st();
            let defs = st.config.apps.clone();
            for def in &defs {
                let row = rows::launch_row(&st, def);
                st.rows.insert(def.key(), row);
            }
            self.emit(Event::ConfigChanged {
                config: Box::new(st.config.clone()),
            });
            for def in &defs {
                self.emit_row_locked(&st, &def.key());
            }
            defs.iter().map(|d| d.key()).collect()
        };
        self.update_folder_banner();
        self.emit(Event::Ready);

        let me = self.clone();
        let check_on_open = self.st().config.check_on_open && self.settings.check_on_open;
        tokio::spawn(async move {
            // The launch scan fills in the Current column; a check-on-open batch shares it.
            let generation = me.inv.begin_batch();
            if check_on_open && !keys.is_empty() {
                let _ = me.start_jobs(Selection::All, Kind::Check);
            }
            me.refresh_installed(keys, Some(generation)).await;
        });
        let me = self.clone();
        tokio::spawn(async move {
            let quota = {
                let _permit = me.sched.net.acquire().await;
                me.releases.quota(None).await
            };
            if let Ok(quota) = quota {
                let mut st = me.st();
                st.quota = Some(quota);
                me.emit(Event::Quota { quota });
            }
        });
    }

    /// The status when no saved token is in use: `GITHUB_TOKEN` if it is set (the
    /// release source falls back to it), otherwise `otherwise`.
    pub(crate) fn no_saved_token(&self, otherwise: TokenStatus) -> TokenStatus {
        if self.settings.env_token {
            TokenStatus::Env
        } else {
            otherwise
        }
    }

    /// Read the saved token and hand it to the release source.
    fn load_token(&self) {
        let status = match self.secrets.get_token() {
            Ok(Some(raw)) => match molt_github::GithubToken::new(&raw) {
                Some(token) => {
                    self.releases.set_token(Some(token));
                    TokenStatus::Saved
                }
                None => self.no_saved_token(TokenStatus::None),
            },
            Ok(None) => self.no_saved_token(TokenStatus::None),
            Err(MoltError::NoCredentialStore) => self.no_saved_token(TokenStatus::NoStore),
            Err(e) => {
                tracing::warn!("couldn't read the saved token: {e}");
                self.no_saved_token(TokenStatus::Unreadable)
            }
        };
        self.st().token = status;
        self.emit(Event::TokenChanged { status });
    }

    /// Run startup recovery once, if it is still owed, or wait for the job already running
    /// it: recovery undoes every journal it finds, so no swap may start before it is over.
    /// Call with a share of the update lock held.
    pub(crate) async fn recover_if_pending(self: &Arc<Self>) {
        if !self.recovery_pending.load(Ordering::Acquire) {
            return;
        }
        let _running = self.recovery.lock().await;
        if !self.recovery_pending.load(Ordering::Acquire) {
            return;
        }
        let me = self.clone();
        let blocked = tokio::task::spawn_blocking(move || me.recover_blocking())
            .await
            .unwrap_or_default();
        let mut st = self.st();
        for (key, error) in blocked {
            st.journal_blocked.insert(key.clone(), error.clone());
            if let Some(row) = st.rows.get_mut(&key)
                && row.job.is_none()
            {
                row.set(RowState::for_failure(&error).unwrap_or(RowState::Failed { error }));
                self.emit_row_locked(&st, &key);
            }
        }
        // Only now: a job that sees it cleared goes straight on to its swap.
        self.recovery_pending.store(false, Ordering::Release);
    }

    /// The recovery steps (module docs). Returns the apps a journal this Molt can't read
    /// blocks.
    fn recover_blocking(&self) -> Vec<(AppKey, MoltError)> {
        let paths = self.store.paths().clone();
        let journal = paths.journal_dir();
        let results = swap::recover_all(&self.fs, &journal);

        // The config on disk decides an interrupted relocation (and, failing that, the
        // one this engine loaded).
        let disk = self
            .store
            .load_config()
            .ok()
            .unwrap_or_else(|| self.st().config.clone());
        let folder_of = |key: &AppKey| {
            disk.apps
                .iter()
                .find(|a| a.key() == *key)
                .and_then(|a| effective_dir(&disk, a))
                .map(PathBuf::from)
        };
        if let Err(e) = swap::recover_relocation(&self.fs, &journal, folder_of) {
            tracing::warn!("couldn't recover the relocation journal: {e}");
        }

        let mut blocked = Vec::new();
        let portable: Vec<(AppKey, String)> = disk
            .apps
            .iter()
            .filter(|a| a.app_type == AppType::Portable)
            .filter_map(|a| effective_dir(&disk, a).map(|d| (a.key(), d)))
            .collect();
        for (path, outcome) in results {
            let Err(error) = outcome else { continue };
            tracing::warn!("swap recovery for {}: {error}", path.display());
            // An unreadable journal comes back under its own path: find whose it is.
            for (key, dir) in &portable {
                let dir = Path::new(dir);
                if path == dir || path == swap::journal::swap_journal_path(&journal, dir) {
                    blocked.push((key.clone(), error.clone()));
                }
            }
        }

        let now = SystemTime::now();
        let parents: BTreeSet<PathBuf> = portable
            .iter()
            .filter_map(|(_, d)| Path::new(d).parent().map(Path::to_path_buf))
            .collect();
        for parent in parents {
            swap::cleanup_leftovers(&self.fs, &journal, &parent, now, CleanupPolicy::default());
        }
        let tmp = CleanupPolicy {
            max_age: TMP_MAX_AGE,
            keep_last: usize::MAX,
        };
        let mut dirs: BTreeSet<PathBuf> = [paths.config_dir.clone(), paths.data_dir.clone()].into();
        if let Some(dir) = paths.config_file.parent() {
            dirs.insert(dir.to_path_buf());
        }
        for dir in dirs {
            swap::prune(&self.fs, &dir, |n| n.contains(".tmp-"), now, tmp);
        }
        swap::prune(
            &self.fs,
            &paths.staging_dir(),
            |_| true,
            now,
            CleanupPolicy {
                max_age: STAGING_MAX_AGE,
                keep_last: usize::MAX,
            },
        );
        blocked
    }
}
