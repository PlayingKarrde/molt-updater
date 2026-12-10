//! The Activity log: every job and every change Molt made on its own, persisted (last 500
//! entries, `molt-store`), shown in the Activity view and per app in the details pane.

use serde::{Deserialize, Serialize};

use crate::config::Relocation;
use crate::outcome::{AppResult, RetypeNotice};
use crate::{AppKey, Timestamp};

/// Persisted ring size (PLAN §4.4).
pub const ACTIVITY_KEPT: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityEntry {
    /// Monotonic within one log.
    pub id: u64,
    pub at: Timestamp,
    #[serde(flatten)]
    pub kind: ActivityKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ActivityKind {
    /// A check, update or install finished for one app (full error included, copyable).
    Job {
        operation: crate::status::Operation,
        result: AppResult,
    },
    /// A check switched an app's type.
    Retyped {
        from: AppKey,
        to: AppKey,
        notice: RetypeNotice,
    },
    /// Folders moved after a config edit.
    Relocated {
        moves: Vec<Relocation>,
    },
    /// Tracking started or stopped.
    Added {
        app: AppKey,
    },
    Removed {
        app: AppKey,
    },
    /// A git-updater import.
    Imported {
        apps: u32,
        skipped: u32,
    },
    /// Molt updated itself (or failed to).
    SelfUpdate {
        from: String,
        to: String,
        ok: bool,
        detail: Option<String>,
    },
    /// A batch ended early (rate limit, bad token).
    RunStopped {
        error: crate::MoltError,
    },
}
