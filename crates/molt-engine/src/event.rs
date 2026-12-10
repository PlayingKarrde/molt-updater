//! What the engine tells the GUI and CLI.
//!
//! One stream, in order. The GUI applies each event as a model diff (no full re-render,
//! P5); `molt --json` writes each one as a JSON line ([`crate::protocol`]). Every variant
//! is a struct variant so the internally tagged JSON form (`{"event": "appState", ...}`)
//! always works.
//!
//! Feedback has one home per kind (PLAN §4.4): row state in `AppState`, batch outcomes in
//! `Toast`, history in `Activity`, conditions needing action in `Banner`. Retype notices,
//! chooser prompts and rate-limit stops appear in each place that fits, as separate
//! structured events, never as one concatenated sentence.

use molt_core::activity::ActivityEntry;
use molt_core::config::Config;
use molt_core::outcome::{AppResult, RetypeNotice, Summary, SummaryCounts};
use molt_core::status::{AppSnapshot, Operation};
use molt_core::{AppKey, MoltError, Timestamp};
use molt_github::Quota;
use serde::{Deserialize, Serialize};

use crate::job::{BatchId, JobId, Phase, UndoId};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "event",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    /// Always first. `protocol` is [`crate::protocol::PROTOCOL_VERSION`].
    Hello {
        protocol: u32,
        molt_version: String,
    },
    /// Initial `AppState`s have all been sent (cached state; nothing checked yet).
    Ready,

    // ---- rows ------------------------------------------------------------------------------
    /// The whole row, whenever anything in it changes.
    AppState {
        app: AppSnapshot,
    },
    AppRemoved {
        key: AppKey,
    },
    /// A check retyped an app, so its key changed. The row keeps its place.
    AppRekeyed {
        from: AppKey,
        to: AppKey,
        notice: RetypeNotice,
    },
    /// The config changed (an edit, a retype, an import, a relocation). Sent whole; it is
    /// small.
    ConfigChanged {
        config: Box<Config>,
    },

    // ---- jobs --------------------------------------------------------------------------------
    BatchStarted {
        batch: BatchId,
        op: Operation,
        apps: u32,
    },
    JobStarted {
        job: JobId,
        batch: Option<BatchId>,
        /// `None` for Molt's own update.
        app: Option<AppKey>,
        op: Operation,
    },
    /// Coalesced to about 10 Hz per row. `total` is unknown without Content-Length.
    Progress {
        job: JobId,
        app: Option<AppKey>,
        phase: Phase,
        bytes: u64,
        total: Option<u64>,
    },
    JobFinished {
        job: JobId,
        result: AppResult,
    },
    BatchFinished {
        batch: BatchId,
        summary: Summary,
    },

    // ---- feedback -------------------------------------------------------------------------------
    Toast {
        toast: Toast,
    },
    Activity {
        entry: ActivityEntry,
    },
    Banner {
        banner: Banner,
    },
    BannerCleared {
        kind: BannerKind,
    },

    // ---- GitHub quota -----------------------------------------------------------------------------
    /// After any response that carried rate-limit headers (status bar, U14).
    Quota {
        quota: Quota,
    },
    /// Quota hit zero: queued network work waits until `reset` (rows show WaitingForQuota).
    RateLimitPaused {
        reset: Option<Timestamp>,
    },
    RateLimitResumed,

    /// The engine has shut down; nothing follows.
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Toast {
    /// Lets the GUI replace or dismiss a toast.
    pub id: u64,
    pub level: ToastLevel,
    pub kind: ToastKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<ToastAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

/// What a toast is about. The GUI words it (WP-U3); the data is all here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ToastKind {
    /// "4 updated, 1 failed".
    BatchFinished {
        op: Operation,
        counts: SummaryCounts,
    },
    /// "Stopped tracking ShareX (files kept)".
    StoppedTracking {
        apps: Vec<AppKey>,
    },
    CategoryRemoved {
        name: String,
    },
    /// A check switched an app's type.
    Retyped {
        from: AppKey,
        to: AppKey,
        notice: RetypeNotice,
    },
    /// Some apps need Choose download….
    NeedsChoice {
        apps: Vec<AppKey>,
    },
    /// The run stopped early (rate limit, bad token).
    RunStopped {
        error: MoltError,
    },
    /// Folders moved after an edit.
    Relocated {
        apps: Vec<AppKey>,
    },
    Imported {
        apps: u32,
        skipped: u32,
    },
    TokenSaved {
        quota: Quota,
    },
    /// A command was refused (`AppBusy`, a bad edit). The row/dialog shows the detail.
    Refused {
        error: MoltError,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ToastAction {
    Undo {
        undo: UndoId,
    },
    /// Open Activity (filtered to the batch).
    ViewActivity {
        batch: Option<BatchId>,
    },
}

/// Conditions that need the user, shown until resolved or dismissed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Banner {
    SelfUpdateAvailable {
        version: String,
        can_apply: bool,
    },
    /// After a self-update, the version that came up isn't the one expected
    /// (`last-apply.json`).
    SelfUpdateMismatch {
        expected: String,
        running: String,
    },
    QuotaExhausted {
        reset: Option<Timestamp>,
        authenticated: bool,
    },
    /// Portable apps are tracked but there is no folder to put them in.
    PortableFolderUnset,
    /// A saved token exists but couldn't be read from the credential store.
    TokenUnreadable,
}

impl Banner {
    pub fn kind(&self) -> BannerKind {
        match self {
            Banner::SelfUpdateAvailable { .. } => BannerKind::SelfUpdateAvailable,
            Banner::SelfUpdateMismatch { .. } => BannerKind::SelfUpdateMismatch,
            Banner::QuotaExhausted { .. } => BannerKind::QuotaExhausted,
            Banner::PortableFolderUnset => BannerKind::PortableFolderUnset,
            Banner::TokenUnreadable => BannerKind::TokenUnreadable,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BannerKind {
    SelfUpdateAvailable,
    SelfUpdateMismatch,
    QuotaExhausted,
    PortableFolderUnset,
    TokenUnreadable,
}
