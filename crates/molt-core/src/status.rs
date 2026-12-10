//! The per-app row state machine (PLAN §4.2–4.4).
//!
//! A row shows exactly one [`RowState`]. While a job runs it is the job's phase; when the
//! job ends it is the result, which stays until the next action ("Row status … until next
//! action", §4.4). The engine owns transitions; the GUI and CLI only render them.
//!
//! ```text
//!   (launch) ── Unknown | cached result
//!        │
//!   Check ─▶ Queued(Check) ─▶ [WaitingForQuota ─▶] Checking ─┬▶ Current | Available
//!                                                            ├▶ NotInstalled | Skipped | Paused
//!                                                            ├▶ NeedsChooseDownload
//!                                                            └▶ Failed
//!   Update ─▶ Queued(Update) ─▶ Checking ─▶ Downloading ─▶ Verifying ─▶ Installing ─┬▶ Updated | Installed
//!                                                                                   ├▶ WaitingForInstaller ─▶ (re-probe) ─▶ Current | Updated
//!                                                                                   └▶ Failed | NeedsChooseDownload
//!   Relocate ─▶ Relocating ─▶ previous result | Failed
//!   Close app ─▶ Closing ─▶ previous result | Failed
//!   Cancel (any busy state) ─▶ Cancelled
//! ```

// Signatures are the O1 contract; bodies are `todo!()` until their work package lands.
// Remove this allow with the last `todo!()` in this module.
#![allow(unused_variables)]

use serde::{Deserialize, Serialize};

use crate::error::{ChooseAssetReason, MoltError};
use crate::host::Flavor;
use crate::outcome::RetypeNotice;
use crate::state::LatestRelease;
use crate::{AppKey, Timestamp};

/// The kinds of work a job does for an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
    Check,
    /// Update an installed app.
    Update,
    /// Install an app that isn't installed yet (an explicit, separate choice, PLAN §4.2).
    Install,
    /// Move a portable app's folder after a category or folder change.
    Relocate,
    /// Close the running app (graceful, or forced after a second confirmation).
    CloseApp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RowState {
    // ---- idle: no job, no known result ----------------------------------------------------
    /// Never checked and nothing cached.
    Unknown,

    // ---- busy: a job owns the row ----------------------------------------------------------
    Queued {
        op: Operation,
    },
    /// Queued network work is paused until the rate limit resets (PLAN §5.3).
    WaitingForQuota {
        reset: Option<Timestamp>,
    },
    Checking,
    /// Bytes arrive as `Progress` events, not as row-state changes.
    Downloading,
    Verifying,
    Installing,
    Relocating,
    Closing,
    /// An installer window is open; Molt re-probes this app's inventory entry with backoff
    /// and moves on when the version changes (PLAN §5.3, P6).
    WaitingForInstaller,

    // ---- results ---------------------------------------------------------------------------
    /// Installed and up to date.
    Current,
    /// A newer release is available.
    Available {
        version: String,
    },
    /// Not installed; `latest` once known.
    NotInstalled {
        latest: Option<String>,
    },
    /// Newer release, but the user skipped this version.
    Skipped {
        version: String,
    },
    /// Updates paused for this app; `available` if a newer release exists.
    Paused {
        available: Option<String>,
    },
    Updated {
        from: Option<String>,
        to: String,
    },
    /// Freshly installed (was not installed before).
    Installed {
        version: String,
    },
    /// No download fits automatically: the row offers Choose download….
    NeedsChooseDownload {
        reason: ChooseAssetReason,
    },
    /// Failed; `error.action()` gives the row's button (Retry, Close app & retry, …).
    Failed {
        error: MoltError,
    },
    Cancelled,
}

impl RowState {
    /// A job owns this row.
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            RowState::Queued { .. }
                | RowState::WaitingForQuota { .. }
                | RowState::Checking
                | RowState::Downloading
                | RowState::Verifying
                | RowState::Installing
                | RowState::Relocating
                | RowState::Closing
                | RowState::WaitingForInstaller
        )
    }

    /// Whether folder, type and category edits are refused right now (PLAN §5.3). From the
    /// moment an update/install/relocation is queued until it ends: the job holds a
    /// snapshot of the app's folder, and moving it underneath would swap into the wrong
    /// place. A check or an open installer window does not lock them.
    pub fn locks_install_fields(&self) -> bool {
        matches!(
            self,
            RowState::Queued {
                op: Operation::Update | Operation::Install | Operation::Relocate
            } | RowState::Downloading
                | RowState::Verifying
                | RowState::Installing
                | RowState::Relocating
        )
    }

    /// Whether the engine may move a row from `self` to `next`; the table above, made
    /// checkable for O5's property tests.
    pub fn can_become(&self, next: &RowState) -> bool {
        todo!("WP-O5: encode the transition table in this module's docs")
    }
}

/// Where the "Current" version came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InstalledSource {
    /// Molt's own install record (portable apps).
    Record,
    /// The OS inventory (installers; portable apps installed by hand).
    Inventory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledInfo {
    /// Aligned to the tag scheme when needed (Brave).
    pub version: String,
    pub source: InstalledSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flavor: Option<Flavor>,
}

/// Everything a row shows for one app. Sent whole on every change (`AppState` event),
/// never as a partial diff, so a consumer never has to merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub key: AppKey,
    pub state: RowState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<InstalledInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<LatestRelease>,
    /// The asset an update would install, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<Timestamp>,
    /// Set by the check that retyped this app; shown until the next action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retyped: Option<RetypeNotice>,
}
