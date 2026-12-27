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
//!
//! # What lives where
//!
//! | File | Folder | Notes |
//! |---|---|---|
//! | `config.json`, `config.json.<stamp>.bak` | config (or beside `MOLT_CONFIG`) | last [`BACKUPS_KEPT`] backups |
//! | `state.json`, `window-state.json`, `activity.jsonl` | config | activity is a ring of 500 |
//! | `update.lock`, `update.lock.pid` | config | the GUI/CLI lock; see [`UpdateLock`] |
//! | `check-cache.json` | data | the last result per app |
//! | `release-cache/` | data | the ETag + body cache; `molt-github` owns what is inside |
//! | `journal/` | data | swap and relocation journals; `molt-install` owns what is inside |
//!
//! `Store` writes only the files above, and the `*.tmp-*`, `*.corrupt-*` and
//! `*.broken-*` files its own atomic writes and recovery make beside them.

mod config_io;
mod fsutil;
mod lock;
mod paths;
mod secret;
mod state_io;

use molt_core::Extra;
use serde::{Deserialize, Serialize};

pub use lock::UpdateLock;
pub use paths::{Env, MoltPaths};
pub use secret::{KEYRING_ACCOUNT, KEYRING_SERVICE, Keyring, MemorySecretStore, SecretStore};

/// Config backups kept (`config.json.<stamp>.bak`); older ones are deleted (U15).
pub const BACKUPS_KEPT: usize = 10;

/// Molt's files, read and written whole. The methods are spread over the modules by file:
/// config and its backups (`config_io`), state, check cache, activity and window state
/// (`state_io`), and the update lock (`lock`).
#[derive(Debug, Clone)]
pub struct Store {
    pub(crate) paths: MoltPaths,
}

impl Store {
    pub fn new(paths: MoltPaths) -> Self {
        Store { paths }
    }

    pub fn paths(&self) -> &MoltPaths {
        &self.paths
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
    /// The column the table is sorted by; none for the user's own order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(default)]
    pub sort_reversed: bool,
    #[serde(default)]
    pub details_hidden: bool,
    /// When Activity was last looked at, in Unix milliseconds: failures after it are new.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_seen: Option<i64>,
    #[serde(flatten)]
    pub extra: Extra,
}
