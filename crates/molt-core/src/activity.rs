//! The Activity log: every job and every change Molt made on its own, persisted (last 500
//! entries, `molt-store`), shown in the Activity view and per app in the details pane.

use serde::{Deserialize, Serialize};

use crate::config::Relocation;
use crate::outcome::{AppResult, Outcome, RetypeNotice, SummaryCounts};
use crate::status::Operation;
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
        operation: Operation,
        result: AppResult,
    },
    /// Jobs started together have all finished. `results` leaves out the apps that were up
    /// to date; a check of several apps is told by this entry alone.
    Batch {
        operation: Operation,
        counts: SummaryCounts,
        results: Vec<AppResult>,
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

impl ActivityKind {
    /// Whether it tells the user anything: a job that found the app up to date, left it out
    /// or only planned doesn't, and would push out the entries that do.
    pub fn worth_keeping(&self) -> bool {
        match self {
            ActivityKind::Job { result, .. } => result.is_news(),
            _ => true,
        }
    }

    pub fn mentions(&self, app: &AppKey) -> bool {
        use ActivityKind as K;
        match self {
            K::Job { result, .. } => result.key == *app,
            K::Batch { results, .. } => results.iter().any(|r| r.key == *app),
            K::Retyped { from, to, .. } => from == app || to == app,
            K::Relocated { moves } => moves.iter().any(|m| m.key == *app),
            K::Added { app: a } | K::Removed { app: a } => a == app,
            K::Imported { .. } | K::SelfUpdate { .. } | K::RunStopped { .. } => false,
        }
    }
}

impl AppResult {
    /// Something happened, was found or went wrong.
    pub fn is_news(&self) -> bool {
        !matches!(
            self.outcome,
            Outcome::Current | Outcome::Skipped { .. } | Outcome::DryRun { .. }
        )
    }
}
