//! Molt Updater's own persistent data.
//!
//! Config (schema v1) and state with atomic writes and backup rotation, window state,
//! the activity log, the last-check cache, the cross-process lock shared by the GUI
//! and CLI, folder resolution with `MOLT_*` overrides, and the GitHub token in the OS
//! keyring. Never reads or writes git-updater's folders; that is `molt-import`'s job.
//!
//! Synchronous `std::fs` IO; the engine calls it from a blocking thread. Every write is
//! write-to-temp then rename, so a crash never leaves a truncated file.
//!
//! See `docs/PLAN.md` §5.4 and WP-S6, and `docs/ARCHITECTURE.md` § Config schema v1.

// Signatures are the O1 contract; bodies are `todo!()` until WP-S6.
// Remove this allow with the last `todo!()` in this crate.
#![allow(unused_variables)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use molt_core::activity::ActivityEntry;
use molt_core::config::Config;
use molt_core::state::{CheckCache, StateFile};
use molt_core::{Extra, MoltError, Timestamp};
use serde::{Deserialize, Serialize};

/// Config backups kept (`config.json.<stamp>.bak`); older ones are deleted (U15).
pub const BACKUPS_KEPT: usize = 10;

/// Where Molt keeps its files (PLAN §12).
///
/// | | config, state, logs | data: downloads, staging, caches |
/// |---|---|---|
/// | Windows | `%APPDATA%\Molt Updater` | `%LOCALAPPDATA%\Molt Updater` |
/// | macOS | `~/Library/Application Support/Molt Updater` | same |
/// | Linux | `$XDG_CONFIG_HOME/molt-updater` | `$XDG_DATA_HOME/molt-updater` |
///
/// `MOLT_CONFIG` overrides the config file, `MOLT_CONFIG_DIR` / `MOLT_DATA_DIR` the folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoltPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub config_file: PathBuf,
}

/// The environment variables Molt reads, passed in so path resolution is testable.
#[derive(Debug, Clone, Default)]
pub struct Env {
    pub vars: BTreeMap<String, String>,
}

impl Env {
    pub fn from_process() -> Self {
        Env {
            vars: std::env::vars().collect(),
        }
    }
}

impl MoltPaths {
    /// Resolve from the environment and the OS conventions above.
    pub fn resolve(env: &Env) -> Result<Self, MoltError> {
        todo!("WP-S6 (directories crate)")
    }

    /// Explicit folders (tests, portable setups).
    pub fn at(config_dir: impl Into<PathBuf>, data_dir: impl Into<PathBuf>) -> Self {
        let config_dir = config_dir.into();
        MoltPaths {
            config_file: config_dir.join("config.json"),
            config_dir,
            data_dir: data_dir.into(),
        }
    }

    pub fn state_file(&self) -> PathBuf {
        self.config_dir.join("state.json")
    }
    pub fn window_state_file(&self) -> PathBuf {
        self.config_dir.join("window-state.json")
    }
    pub fn activity_file(&self) -> PathBuf {
        self.config_dir.join("activity.jsonl")
    }
    pub fn check_cache_file(&self) -> PathBuf {
        self.data_dir.join("check-cache.json")
    }
    pub fn release_cache_dir(&self) -> PathBuf {
        self.data_dir.join("release-cache")
    }
    pub fn staging_dir(&self) -> PathBuf {
        self.data_dir.join("staging")
    }
    pub fn self_update_dir(&self) -> PathBuf {
        self.data_dir.join("self-update")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.config_dir.join("logs")
    }
    pub fn lock_file(&self) -> PathBuf {
        self.config_dir.join("update.lock")
    }
}

/// Molt's files, read and written whole.
#[derive(Debug, Clone)]
pub struct Store {
    paths: MoltPaths,
}

impl Store {
    pub fn new(paths: MoltPaths) -> Self {
        Store { paths }
    }

    pub fn paths(&self) -> &MoltPaths {
        &self.paths
    }

    /// The config, or `Config::default()` if there is none yet. A newer `version` is
    /// `MoltError::Config { NewerVersion }`: refused, never overwritten. Invalid JSON is
    /// `MoltError::Config { Syntax }` with line and column (D8). Validation is
    /// `molt_core::config::validate`, called by the engine.
    pub fn load_config(&self) -> Result<Config, MoltError> {
        todo!("WP-S6")
    }

    /// Back up the current file (keeping [`BACKUPS_KEPT`]), then write atomically.
    pub fn save_config(&self, config: &Config) -> Result<(), MoltError> {
        todo!("WP-S6")
    }

    /// Restore last backup (Q14, D8): replace config.json with the newest backup that
    /// parses and validates, keeping the broken file beside it as
    /// `config.broken-{timestamp}.json`. Returns the restored config, or `NoConfigBackup`.
    pub fn restore_config_backup(&self, now: Timestamp) -> Result<Config, MoltError> {
        todo!("WP-S6")
    }

    /// A corrupt state file is moved aside and an empty one returned (git-updater starts
    /// fresh too), with the problem logged.
    pub fn load_state(&self) -> Result<StateFile, MoltError> {
        todo!("WP-S6")
    }

    pub fn save_state(&self, state: &StateFile) -> Result<(), MoltError> {
        todo!("WP-S6")
    }

    pub fn load_check_cache(&self) -> Result<CheckCache, MoltError> {
        todo!("WP-S6")
    }

    pub fn save_check_cache(&self, cache: &CheckCache) -> Result<(), MoltError> {
        todo!("WP-S6")
    }

    /// Append one entry; the log is trimmed to `molt_core::activity::ACTIVITY_KEPT`.
    pub fn append_activity(&self, entry: &ActivityEntry) -> Result<(), MoltError> {
        todo!("WP-S6")
    }

    /// Newest last.
    pub fn load_activity(&self) -> Result<Vec<ActivityEntry>, MoltError> {
        todo!("WP-S6")
    }

    pub fn load_window_state(&self) -> Option<WindowState> {
        todo!("WP-S6")
    }

    pub fn save_window_state(&self, state: &WindowState) -> Result<(), MoltError> {
        todo!("WP-S6")
    }

    /// Take the cross-process update lock (GUI and CLI never update at once). A lock left by
    /// a dead process is taken over; a live holder is `UpdateLocked { pid }`. Checks don't
    /// need it; installs, relocations and state writes do.
    pub fn acquire_update_lock(&self) -> Result<UpdateLock, MoltError> {
        todo!("WP-S6")
    }

    /// Non-blocking probe for banner B6: the pid holding the lock, if it is a live process
    /// other than this one.
    pub fn update_lock_holder(&self) -> Option<u32> {
        todo!("WP-S6")
    }
}

/// Held while updating; released on drop.
#[derive(Debug)]
pub struct UpdateLock {
    path: PathBuf,
}

impl UpdateLock {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        // WP-S6: release the OS lock / remove the lock file, best effort, never panic.
    }
}

/// `window-state.json`: window geometry and view preferences that don't belong in the
/// config (which is backed up on every save).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    #[serde(default)]
    pub maximized: bool,
    /// Collapsed sidebar categories, by name (git-updater kept this in localStorage).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed_categories: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The GitHub token's home: the OS credential store (Credential Manager, Keychain, Secret
/// Service). A trait so the engine's tests never touch the real keyring.
pub trait SecretStore: Send + Sync + 'static {
    fn get_token(&self) -> Result<Option<String>, MoltError>;
    /// `NoCredentialStore` when the OS has none.
    fn set_token(&self, token: &str) -> Result<(), MoltError>;
    fn clear_token(&self) -> Result<(), MoltError>;
}

/// The real store (`keyring` crate), service name `Molt Updater`.
#[derive(Debug, Default)]
pub struct Keyring;

impl SecretStore for Keyring {
    fn get_token(&self) -> Result<Option<String>, MoltError> {
        todo!("WP-S6")
    }
    fn set_token(&self, token: &str) -> Result<(), MoltError> {
        todo!("WP-S6")
    }
    fn clear_token(&self) -> Result<(), MoltError> {
        todo!("WP-S6")
    }
}
