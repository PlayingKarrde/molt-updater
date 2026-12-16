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
use molt_core::config::{Config, ConfigError};
use molt_core::error::TokenSource;
use molt_core::outcome::{AppResult, RetypeNotice, Summary, SummaryCounts};
use molt_core::status::{AppSnapshot, Operation};
use molt_core::{AppKey, AppType, MoltError, Timestamp};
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
    /// config.json couldn't be read. `at_launch`: there is no last good version, so the
    /// GUI shows D8 in place of the table; otherwise Molt keeps the last good config and
    /// shows banner B1. Cleared by the next `ConfigChanged`.
    ConfigUnreadable {
        error: ConfigError,
        at_launch: bool,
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

    /// The token's status changed (Settings › GitHub access).
    TokenChanged {
        status: TokenStatus,
    },
    /// The single-level undo on offer changed (`None`: nothing to undo).
    UndoChanged {
        undo: Option<UndoOffer>,
    },

    // ---- GitHub quota -----------------------------------------------------------------------------
    /// After any response that carried rate-limit headers, and once at launch from the
    /// free `/rate_limit` call (status bar, Q5).
    Quota {
        quota: Quota,
    },
    /// Quota hit zero, or GitHub asked Molt to slow down: API-needing jobs wait (rows show
    /// `waiting-github`); downloads continue.
    RateLimitPaused {
        reset: Option<Timestamp>,
        throttled: bool,
    },
    RateLimitResumed,

    /// `Shutdown` accepted: cancellable work is cancelled; `installs` installs are
    /// finishing ("Finishing 1 install…"). Repeated as the count falls.
    ShuttingDown {
        installs: u32,
    },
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
    Retry {
        app: AppKey,
    },
    /// Settings › GitHub access ("Add a token…").
    AddToken,
    /// Select and reveal the app ("Show").
    Show {
        app: AppKey,
    },
    OpenFolder {
        app: AppKey,
    },
    /// Open Activity (filtered to the batch).
    ViewActivity {
        batch: Option<BatchId>,
    },
}

/// Which token is in use, for Settings › GitHub access (settings.md §3 states).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TokenStatus {
    None,
    Saved,
    /// No saved token is in use and `GITHUB_TOKEN` is set, so that is used. A saved token
    /// wins over the variable, as in git-updater.
    Env,
    /// A token is saved but the credential store can't return it (locked keyring, key
    /// changed): treated as no token, with a warning in Settings.
    Unreadable,
    /// No secure credential store (Linux without Secret Service): the field is disabled.
    NoStore,
}

/// The single-level undo on offer, for the toast and Edit › Undo {action} (T2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoOffer {
    pub id: UndoId,
    pub action: UndoAction,
}

/// What an undo would undo: the rows of dialogs-and-toasts.md T2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UndoAction {
    StopTracking {
        apps: Vec<AppKey>,
    },
    /// `category: None` = removed from its category. `moved`: portable files moved.
    MoveToCategory {
        apps: Vec<AppKey>,
        category: Option<String>,
        moved: bool,
    },
    ChangeFolder {
        app: AppKey,
        path: String,
    },
    ChangeCategoryFolder {
        category: String,
        path: String,
        apps: u32,
    },
    RenameCategory {
        from: String,
        to: String,
    },
    RemoveCategory {
        name: String,
    },
    ChangeType {
        app: AppKey,
        to: AppType,
    },
    ChangeRepo {
        app: AppKey,
    },
    /// `pattern: None` = went back to automatic.
    DownloadChoice {
        app: AppKey,
        pattern: Option<String>,
    },
    SkipVersion {
        app: AppKey,
        version: String,
    },
    Pause {
        apps: Vec<AppKey>,
    },
    ClearActivity,
    /// D6 "Move {n} apps".
    MovePortableRoot {
        path: String,
        apps: u32,
    },
}

/// Conditions that need the user, shown until resolved or dismissed: U1's banners B1–B8
/// (dialogs-and-toasts.md § Banners). B7's four phases are one banner kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Banner {
    /// B1: config.json changed on disk and is invalid; the last good version is in use.
    ConfigInvalid { error: ConfigError },
    /// B2: after a self-update the running version isn't the one expected
    /// (`last-apply.json`).
    SelfUpdateMismatch { expected: String, running: String },
    /// B3: the token was rejected during a run.
    BadToken { token: TokenSource },
    /// B4: quota exhausted or throttled; API-needing jobs wait.
    RateLimited {
        reset: Option<Timestamp>,
        throttled: bool,
        authenticated: bool,
    },
    /// B5: no portable apps folder, and `apps` portable apps have no category or own
    /// folder.
    PortableFolderUnset { apps: u32 },
    /// B6: another Molt process (the `molt` command) holds the update lock. Updates here
    /// are `queued` with reason `updateLock` until it is released.
    UpdateLocked { pid: Option<u32> },
    /// B7a–d.
    SelfUpdate {
        version: String,
        phase: SelfUpdatePhase,
    },
    /// B8: first run or after import, apps not checked yet.
    CheckSuggested { apps: u32, after_import: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "phase",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SelfUpdatePhase {
    /// B7a. `can_apply: false` shows Download instead of Update.
    Available { can_apply: bool },
    /// B7b.
    Downloading { percent: u8 },
    /// B7c.
    Restarting,
    /// B7d. The current version is untouched.
    Failed { reason: String },
}

impl Banner {
    pub fn kind(&self) -> BannerKind {
        match self {
            Banner::ConfigInvalid { .. } => BannerKind::ConfigInvalid,
            Banner::SelfUpdateMismatch { .. } => BannerKind::SelfUpdateMismatch,
            Banner::BadToken { .. } => BannerKind::BadToken,
            Banner::RateLimited { .. } => BannerKind::RateLimited,
            Banner::PortableFolderUnset { .. } => BannerKind::PortableFolderUnset,
            Banner::UpdateLocked { .. } => BannerKind::UpdateLocked,
            Banner::SelfUpdate { .. } => BannerKind::SelfUpdate,
            Banner::CheckSuggested { .. } => BannerKind::CheckSuggested,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BannerKind {
    ConfigInvalid,
    SelfUpdateMismatch,
    BadToken,
    RateLimited,
    PortableFolderUnset,
    UpdateLocked,
    SelfUpdate,
    CheckSuggested,
}
