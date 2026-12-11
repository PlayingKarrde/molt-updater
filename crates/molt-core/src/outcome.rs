//! Per-app results, the retype decision and the run summary.
//!
//! git-updater: the `{ repo, id, status, from, to, reason, note, retyped, chooseAsset,
//! stopRun }` result objects from `src/runner.js`, `retypeIfUnavailable`, and
//! `core.buildSummary`.

// Signatures are the O1 contract; bodies are `todo!()` until their work package lands.
// Remove this allow with the last `todo!()` in this module.
#![allow(unused_variables)]

use serde::{Deserialize, Serialize};

use crate::host::HostInfo;
use crate::ids::AppType;
use crate::release::{Release, Verification};
use crate::{AppKey, MoltError};

/// A type correction found by a check: the project publishes only the other type. Always
/// reported, never silent (PLAN §2). The note's wording differs by direction, which the
/// consumer derives from `to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetypeNotice {
    pub from: AppType,
    pub to: AppType,
    /// The portable folder it will use (to portable), or the kept `dir` (to installer).
    pub dir: Option<String>,
}

/// The pure half of git-updater's `retypeIfUnavailable`: should this app switch type, given
/// the release? `None` when it has a pinned `asset`, when its type is published, when
/// nothing usable is published at all, or (to portable) when there is no folder.
/// `portable_dir` is the folder the app would use as portable. Persisting the change
/// (`applyRetypes`) is the engine's, and skips it when the target key already exists.
pub fn retype_decision(
    app: &crate::config::AppDef,
    release: &Release,
    host: &HostInfo,
    portable_dir: Option<&str>,
) -> Option<RetypeNotice> {
    // A hand-pinned asset pattern means the user has already said exactly what they want.
    // (An empty pattern is falsy in git-updater, so it does not count.)
    if app.asset.as_ref().is_some_and(|p| !p.as_str().is_empty()) {
        return None;
    }
    // Only the specific "ships the OTHER type" case retypes. "No <platform> <type> asset"
    // means the release has nothing usable at all, which stays an error the user should see.
    match crate::assets::pick_asset(&release.assets, app.app_type, host, None) {
        Err(crate::MoltError::OnlyShipsOtherType { .. }) => {}
        _ => return None,
    }
    let from = app.app_type;
    let to = from.other();
    let pinned = app.dir.as_deref().filter(|d| !d.is_empty());
    if to == AppType::Portable {
        let dir = pinned.or(portable_dir.filter(|d| !d.is_empty()))?;
        return Some(RetypeNotice {
            from,
            to,
            dir: Some(dir.to_owned()),
        });
    }
    // `dir` is kept rather than dropped: it is unused while the entry is an installer, and
    // it means switching back by hand does not lose the chosen folder.
    Some(RetypeNotice {
        from,
        to,
        dir: pinned.map(str::to_owned),
    })
}

/// Why an app was left out of a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SkipReason {
    Paused,
    SkippedVersion,
    /// The run stopped early (rate limit, bad token) before reaching it.
    RunStopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "outcome",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Outcome {
    /// Up to date.
    Current,
    /// Check found a newer release (git-updater reports this as `updated` in check mode).
    Available,
    Updated,
    Installed,
    /// `--dry-run`: what would happen ("extract X -> dir", "install X silently").
    DryRun {
        plan: String,
    },
    /// The installer's own window was opened; the row refreshes when it finishes.
    WaitingForInstaller,
    Skipped {
        reason: SkipReason,
    },
    Failed {
        error: MoltError,
    },
    Cancelled,
}

/// One app's result from a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppResult {
    pub key: AppKey,
    #[serde(flatten)]
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification: Option<Verification>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retyped: Option<RetypeNotice>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryCounts {
    pub current: u32,
    pub available: u32,
    pub updated: u32,
    pub installed: u32,
    pub waiting: u32,
    pub skipped: u32,
    pub failed: u32,
    pub cancelled: u32,
}

/// A batch result: counts for the toast, text for the CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub counts: SummaryCounts,
    /// The error that stopped the run early, if any (`stops_run`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<MoltError>,
    /// The CLI's text summary; `molt check` without `--json` prints it. Its format follows
    /// git-updater's `buildSummary` (header line, then `✓`/`·`/`✗` lines).
    pub text: String,
}

pub fn build_summary(results: &[AppResult]) -> Summary {
    todo!("WP-S3: port core.buildSummary, extended with Molt's outcomes")
}
