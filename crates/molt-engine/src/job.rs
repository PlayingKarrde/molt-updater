//! Jobs, batches and progress.
//!
//! Every operation on an app is a job with an id, attached to its row (PLAN §4.1). A
//! user action over several apps (Check all, Update N) is a batch of jobs that ends with one
//! summary and one toast.

use molt_core::status::Operation;
use molt_core::{AppKey, Timestamp};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

/// Identifies one job for the life of the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(pub u64);

/// Identifies one batch (Check all, Update N, a multi-select action).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BatchId(pub u64);

/// Identifies an undoable action (stop tracking, remove category). Valid until the toast
/// that offers it expires, or the engine restarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UndoId(pub u64);

/// The phase a progress report is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Checking,
    Downloading,
    Verifying,
    Installing,
    Relocating,
}

/// A job as the status bar lists it ("2 running · 1 queued [Cancel]").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobInfo {
    pub id: JobId,
    /// `None` for Molt's own update.
    pub app: Option<AppKey>,
    pub op: Operation,
    pub batch: Option<BatchId>,
    pub running: bool,
    pub started_at: Option<Timestamp>,
}

/// The scheduler's handle on a running job: what Cancel reaches. A job owns a snapshot
/// of its app's config taken when it starts (PLAN §5.3), not shown here.
#[derive(Debug, Clone)]
pub struct JobControl {
    pub info: JobInfo,
    pub cancel: CancellationToken,
}

/// Concurrency limits (PLAN §5.3). Install lanes are fixed by OS in the scheduler:
/// Windows has one lane for msiexec (global MSI mutex) and one for other installers;
/// macOS and Linux serialize pkg/deb/rpm; portable swaps run in parallel across distinct
/// folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Concurrent GitHub API calls.
    pub net: usize,
    /// Concurrent downloads.
    pub downloads: usize,
    /// Progress events per second per row, at most.
    pub progress_hz: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            net: 8,
            downloads: 3,
            progress_hz: 10,
        }
    }
}
