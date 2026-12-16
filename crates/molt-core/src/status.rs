//! The per-app row state machine, exactly as the UX spec defines it
//! (`docs/ux/row-states.md`, WP-U1, signed off).
//!
//! A row is in one [`RowState`] at a time, shown with [`RowFlags`] beside it. Variant names
//! serialize to U1's state IDs (`waiting-github`, `update-available`, …), so the spec, the
//! code and the JSON protocol use the same words.
//!
//! - **Idle** (`loading`, `not-checked`, `not-installed`) and **result** states (`current`
//!   … `paused`) are what Molt last learned. Results persist through the check cache.
//! - **Working** states belong to a running job and never persist. When a job ends, is
//!   cancelled, or Molt restarts, the row returns to a result state. Cancelling, or
//!   stopping a wait, returns the row to its **previous result** (kept by the engine).
//! - **Failure** states need the user. [`RowState::for_failure`] maps an error to one.
//!
//! The transition tables are row-states.md §7. They are the spec for
//! [`RowState::can_become`] (WP-O5).

use serde::{Deserialize, Serialize};

use crate::config::InstallerKind;
use crate::error::{ChooseAssetReason, MoltError, RateLimitKind, WindowReason};
use crate::host::Flavor;
use crate::outcome::RetypeNotice;
use crate::release::Verification;
use crate::state::LatestRelease;
use crate::{AppKey, AppType, Timestamp};

/// The kinds of work a job does for an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
    Check,
    /// Update an installed app.
    Update,
    /// Install an app that isn't installed yet (an explicit, separate choice).
    Install,
    /// Move a portable app's folder after a category or folder change.
    Relocate,
    /// Close the running app (graceful, or forced after a second confirmation).
    CloseApp,
}

/// Why a `queued` job waits; the details pane's detail line (copy.md §2.4 `work.queued.*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QueueReason {
    /// "Waiting for a download slot."
    DownloadSlot,
    /// "Waiting for another installer to finish." (install lane)
    InstallLane,
    /// "Waiting for the molt command to finish updating." (another process holds the
    /// cross-process update lock; banner B6 shows too)
    UpdateLock,
}

/// How an install is being done; picks `work.install.silent` vs `work.install.swap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum InstallMethod {
    /// Portable: extract and swap.
    Swap,
    /// A silent installer of this kind is running.
    Silent { kind: InstallerKind },
}

/// One row's state: U1's catalogue (row-states.md §2), in its order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum RowState {
    // ---- §2.1 idle and loading -------------------------------------------------------------
    /// Launch, no cached result, inventory scan not finished.
    Loading,
    /// Present, never checked.
    NotChecked,
    /// Not present, never checked.
    NotInstalled,

    // ---- §2.2 working -------------------------------------------------------------------------
    /// A check is running or waiting for a network slot.
    Checking,
    /// The API quota is exhausted (or GitHub asked Molt to slow down); the job resumes at
    /// `resume_at` (live countdown). `throttled` = secondary limit. `op` is the job that
    /// resumes (`checking` for a check, `queued` for an update or install).
    WaitingGithub {
        resume_at: Option<Timestamp>,
        throttled: bool,
        op: Operation,
    },
    /// An update or install waits for a slot, a lane, or another process's lock.
    Queued {
        op: Operation,
        reason: QueueReason,
    },
    /// Close & retry is closing the running app.
    ClosingApp,
    /// Bytes arrive as `Progress` events, not as state changes.
    Downloading,
    /// `method`: how it is being checked (digest, checksums file, or nothing to check).
    Verifying {
        method: Verification,
    },
    Installing {
        method: InstallMethod,
    },
    /// An installer is open in its own window; Molt watches this app's inventory entry
    /// with backoff (P6) and gives up after 10 minutes (`installer-unfinished`).
    WaitingInstaller {
        since: Timestamp,
        why: WindowReason,
    },
    /// The app's folder is moving after a category or folder change (or an undo of one).
    Moving {
        to: String,
    },

    // ---- §2.3 results -------------------------------------------------------------------------
    Current,
    /// Present and the latest release is newer.
    UpdateAvailable,
    /// Not present; the latest release has a download for this computer.
    AvailableToInstall,
    /// An update finished this session.
    Updated,
    /// An install finished this session (the app was not present).
    Installed,
    /// Present, update available, and it is the skipped version.
    Skipped,
    /// Paused, and the check found an update. (A paused app that is up to date or not
    /// installed shows that state with the `paused` flag instead.)
    Paused,

    // ---- §2.4 failures and states needing the user ----------------------------------------------
    /// Any failure without a more specific state.
    Failed {
        error: MoltError,
    },
    /// Running before the download or before the swap, or Windows files in use.
    AppRunning {
        error: MoltError,
    },
    ChooseDownload {
        reason: ChooseAssetReason,
    },
    /// A `waiting-github` wait was cancelled or could not be resumed.
    RateLimited {
        limit: RateLimitKind,
    },
    BadToken {
        error: MoltError,
    },
    RepoMissing,
    /// `error` is `NoReleases` and says which kind (none, none with the prefix, only
    /// pre-releases while beta is off).
    NoReleases {
        error: MoltError,
    },
    /// Only the other type is published and the automatic retype did not apply.
    TypeUnavailable {
        ships: AppType,
    },
    /// `waiting-installer` timed out after 10 minutes without a version change.
    InstallerUnfinished,
    /// macOS licence dmg: Molt opened it; the user accepts the licence and copies the app.
    FinishByHand,
}

/// The row's single button (row-states.md §3). The label also depends on `present`
/// ("Retry install"), which the GUI applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PrimaryAction {
    Check,
    Install,
    Update,
    Cancel,
    Open,
    Retry,
    CloseAndRetry,
    Choose,
    FixToken,
    ChangeRepo,
    SwitchType {
        to: AppType,
    },
    /// Shown disabled with this label ("Closing…", "Installing…", "Moving…").
    Busy {
        label: BusyLabel,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BusyLabel {
    Closing,
    Installing,
    Moving,
}

impl RowState {
    /// The row state an error leads to (row-states.md §2.4). `None` for errors that refuse
    /// a command rather than end a job (`AppBusy`, `AlreadyTracked`, …): those go to a
    /// toast and leave the row as it was. Also `None` for `Cancelled` (previous result).
    pub fn for_failure(error: &MoltError) -> Option<RowState> {
        use MoltError as E;
        Some(match error {
            E::ChooseAsset { reason, .. } => RowState::ChooseDownload {
                reason: reason.clone(),
            },
            E::AppRunning { .. } | E::FilesInUse => RowState::AppRunning {
                error: error.clone(),
            },
            E::RateLimited { limit, .. } => RowState::RateLimited { limit: *limit },
            E::BadToken { .. } => RowState::BadToken {
                error: error.clone(),
            },
            E::RepoMissing => RowState::RepoMissing,
            E::NoReleases { .. } => RowState::NoReleases {
                error: error.clone(),
            },
            E::OnlyShipsOtherType { ships } => RowState::TypeUnavailable { ships: *ships },
            E::InstallerNeedsWindow {
                why: WindowReason::LicenceAgreement,
                ..
            } => RowState::FinishByHand,
            E::InstallerTimedOut => RowState::InstallerUnfinished,
            E::Cancelled => return None,
            e if e.refuses_command() => return None,
            _ => RowState::Failed {
                error: error.clone(),
            },
        })
    }

    /// A job owns this row (§2.2).
    pub fn is_working(&self) -> bool {
        matches!(
            self,
            RowState::Checking
                | RowState::WaitingGithub { .. }
                | RowState::Queued { .. }
                | RowState::ClosingApp
                | RowState::Downloading
                | RowState::Verifying { .. }
                | RowState::Installing { .. }
                | RowState::WaitingInstaller { .. }
                | RowState::Moving { .. }
        )
    }

    /// Install fields locked (row-states.md §5): closing, downloading, verifying,
    /// installing, waiting for the installer, moving. Not while checking, waiting for
    /// GitHub or queued: the job snapshots the config when it starts, so queued edits apply.
    pub fn locks_install_fields(&self) -> bool {
        matches!(
            self,
            RowState::ClosingApp
                | RowState::Downloading
                | RowState::Verifying { .. }
                | RowState::Installing { .. }
                | RowState::WaitingInstaller { .. }
                | RowState::Moving { .. }
        )
    }

    /// Stop tracking is refused in exactly the states that lock install fields (§4.1
    /// item 15, §5).
    pub fn blocks_stop_tracking(&self) -> bool {
        self.locks_install_fields()
    }

    /// Whether Cancel applies (§4.1 item 5).
    pub fn is_cancellable(&self) -> bool {
        matches!(
            self,
            RowState::Checking
                | RowState::WaitingGithub { .. }
                | RowState::Queued { .. }
                | RowState::Downloading
                | RowState::Verifying { .. }
        )
    }

    /// Persisted in the check cache (results and failures; never working or `loading`).
    pub fn is_persistable(&self) -> bool {
        !self.is_working() && !matches!(self, RowState::Loading)
    }

    /// The primary action (row-states.md §3). `present`: the app is installed. `can_open`:
    /// Molt can find its program (for `updated`/`installed`).
    pub fn primary_action(&self, present: bool, can_open: bool) -> Option<PrimaryAction> {
        use PrimaryAction as A;
        use RowState as S;
        let action = match self {
            S::Loading => return None,
            S::NotChecked => A::Check,
            S::NotInstalled | S::AvailableToInstall => A::Install,
            S::Checking
            | S::WaitingGithub { .. }
            | S::Queued { .. }
            | S::Downloading
            | S::Verifying { .. } => A::Cancel,
            S::ClosingApp => A::Busy {
                label: BusyLabel::Closing,
            },
            S::Installing { .. } => A::Busy {
                label: BusyLabel::Installing,
            },
            S::Moving { .. } => A::Busy {
                label: BusyLabel::Moving,
            },
            S::WaitingInstaller { .. }
            | S::Current
            | S::NoReleases { .. }
            | S::InstallerUnfinished
            | S::FinishByHand => A::Check,
            S::UpdateAvailable | S::Skipped | S::Paused => A::Update,
            S::Updated | S::Installed if can_open => A::Open,
            S::Updated | S::Installed => A::Check,
            S::Failed { .. } | S::RateLimited { .. } => A::Retry,
            S::AppRunning { .. } => A::CloseAndRetry,
            S::ChooseDownload { .. } => A::Choose,
            S::BadToken { .. } => A::FixToken,
            S::RepoMissing => A::ChangeRepo,
            S::TypeUnavailable { ships } => A::SwitchType { to: *ships },
        };
        // "Whenever present is false, the label is Install" (§3 notes). Retry keeps its
        // meaning; the GUI labels it "Retry install".
        Some(match action {
            A::Update if !present => A::Install,
            a => a,
        })
    }

    /// Whether the engine may move a row from `self` to `next` (row-states.md §7), made
    /// checkable for O5's property tests.
    ///
    /// The tables name events; this checks the states on either side. Rules:
    ///
    /// - A row may always be re-sent in the state it is in.
    /// - From a state no job owns (idle, result, failure; §7.1, §7.2, §7.3, §7.5), a job
    ///   starts with `checking`, `queued` or `moving`; Close & retry starts `closing-app`
    ///   from `app-running`. Every other non-working state is reachable directly: launch
    ///   recomputes, skip/pause toggles, a dismissed wait.
    /// - A working state ends in any non-working state: its result, its failure, or the
    ///   previous result after a cancel (§7.2–§7.4). Besides that, each working state moves
    ///   only along its own pipeline: `checking` ↔ `waiting-github`; `queued` →
    ///   `waiting-github` / `downloading` / `installing` (after a lane or lock wait);
    ///   `downloading` → `verifying`; `verifying` → `installing` or back to `queued` for an
    ///   install lane or the update lock; `installing` → `waiting-installer`;
    ///   `waiting-installer` → `checking`; `closing-app` → `queued`.
    /// - `installing` ends only in `updated`, `installed` or a failure: never in another
    ///   result, and never by cancel (it can't stop part-way).
    pub fn can_become(&self, next: &RowState) -> bool {
        use RowState as S;
        if std::mem::discriminant(self) == std::mem::discriminant(next) {
            return true;
        }
        let is_failure = |s: &RowState| {
            matches!(
                s,
                S::Failed { .. }
                    | S::AppRunning { .. }
                    | S::ChooseDownload { .. }
                    | S::RateLimited { .. }
                    | S::BadToken { .. }
                    | S::RepoMissing
                    | S::NoReleases { .. }
                    | S::TypeUnavailable { .. }
                    | S::InstallerUnfinished
                    | S::FinishByHand
            )
        };
        if !self.is_working() {
            return match next {
                S::Checking | S::Queued { .. } | S::Moving { .. } => true,
                S::ClosingApp => matches!(self, S::AppRunning { .. }),
                n => !n.is_working(),
            };
        }
        match self {
            S::Installing { .. } => {
                matches!(next, S::Updated | S::Installed | S::WaitingInstaller { .. })
                    || is_failure(next)
            }
            _ if !next.is_working() => true,
            S::Checking => matches!(next, S::WaitingGithub { .. }),
            S::WaitingGithub { .. } => matches!(next, S::Checking | S::Queued { .. }),
            S::Queued { .. } => matches!(
                next,
                S::WaitingGithub { .. } | S::Downloading | S::Installing { .. }
            ),
            S::Downloading => matches!(next, S::Verifying { .. }),
            // An installer Molt can't identify opens in its own window straight after it is
            // verified: no silent install runs, so there is no `installing` step.
            S::Verifying { .. } => matches!(
                next,
                S::Installing { .. } | S::Queued { .. } | S::WaitingInstaller { .. }
            ),
            S::WaitingInstaller { .. } => matches!(next, S::Checking),
            S::ClosingApp => matches!(next, S::Queued { .. }),
            _ => false,
        }
    }
}

/// Shown alongside the state (row-states.md §6). The `notice` flag is
/// [`AppSnapshot::notice`] being set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RowFlags {
    /// Follows pre-releases.
    pub beta: bool,
    /// Excluded from Update N / Install N (still checked). The badge is hidden in the
    /// `paused` state, whose status already says it.
    pub paused: bool,
    /// The result comes from the cache and hasn't been confirmed this session.
    pub stale: bool,
    /// Install fields are locked ([`RowState::locks_install_fields`]).
    pub locked: bool,
}

/// An unread message attached to an app, shown in the details pane until dismissed
/// (copy.md §3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Notice {
    Retyped {
        notice: RetypeNotice,
    },
    /// The new folder already had files, so those are used; the old copy is still there.
    RelocationUsedExisting {
        path: String,
        old: String,
    },
    /// Copied across volumes, but the old copy couldn't be deleted.
    RelocationCopyNotDeleted {
        path: String,
        old: String,
        reason: String,
    },
    /// The last install wasn't verified: the release publishes no checksum.
    Unverified,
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

/// The app is present. `version: None` is U1's **Unknown** ("Installed, but Molt couldn't
/// detect which version").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledInfo {
    /// Aligned to the tag scheme when needed (Brave).
    pub version: Option<String>,
    pub source: InstalledSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flavor: Option<Flavor>,
}

/// Everything a row shows for one app. Sent whole on every change (`AppState` event),
/// never as a partial diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub key: AppKey,
    pub state: RowState,
    pub flags: RowFlags,
    /// `Some` = present; `None` = not installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<InstalledInfo>,
    /// The Available column. Kept through failures (row-states.md §2.4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<LatestRelease>,
    /// How many releases the installed version is behind, when known (Q7: "You're 3
    /// releases behind. Show all notes"). ARCHITECTURE.md explains when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub releases_behind: Option<u32>,
    /// The asset an update would install, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    /// The saved skip (for "Stop skipping {v}").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<Notice>,
}

impl AppSnapshot {
    pub fn present(&self) -> bool {
        self.installed.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::TokenSource;

    #[test]
    fn state_ids_are_u1s() {
        let id = |s: &RowState| serde_json::to_value(s).unwrap()["state"].clone();
        assert_eq!(
            id(&RowState::WaitingGithub {
                resume_at: None,
                throttled: false,
                op: Operation::Check
            }),
            "waiting-github"
        );
        assert_eq!(id(&RowState::UpdateAvailable), "update-available");
        assert_eq!(id(&RowState::AvailableToInstall), "available-to-install");
        assert_eq!(id(&RowState::InstallerUnfinished), "installer-unfinished");
        assert_eq!(id(&RowState::ClosingApp), "closing-app");
        assert_eq!(
            id(&RowState::TypeUnavailable {
                ships: AppType::Installer
            }),
            "type-unavailable"
        );
    }

    #[test]
    fn failures_map_to_u1_states_and_actions() {
        let bad_token = MoltError::BadToken {
            token: TokenSource::Saved,
        };
        let s = RowState::for_failure(&bad_token).unwrap();
        assert!(matches!(s, RowState::BadToken { .. }));
        assert_eq!(s.primary_action(true, false), Some(PrimaryAction::FixToken));

        let lic = MoltError::InstallerNeedsWindow {
            why: WindowReason::LicenceAgreement,
            file: "App.dmg".into(),
        };
        assert_eq!(RowState::for_failure(&lic), Some(RowState::FinishByHand));

        // Command refusals and cancellation never become a row state.
        assert_eq!(RowState::for_failure(&MoltError::Cancelled), None);
        let busy = MoltError::AppBusy {
            app: "a/b#portable".parse().unwrap(),
        };
        assert_eq!(RowState::for_failure(&busy), None);

        // Not present: Update reads Install; Retry stays Retry.
        assert_eq!(
            RowState::UpdateAvailable.primary_action(false, false),
            Some(PrimaryAction::Install)
        );
        let running = RowState::for_failure(&MoltError::FilesInUse).unwrap();
        assert_eq!(
            running.primary_action(true, false),
            Some(PrimaryAction::CloseAndRetry)
        );
    }

    #[test]
    fn locking_matches_row_states_section_5() {
        let queued = RowState::Queued {
            op: Operation::Update,
            reason: QueueReason::DownloadSlot,
        };
        assert!(queued.is_working() && !queued.locks_install_fields());
        assert!(RowState::Downloading.locks_install_fields());
        assert!(RowState::ClosingApp.blocks_stop_tracking());
        assert!(!RowState::Checking.locks_install_fields());
        assert!(
            !RowState::Installing {
                method: InstallMethod::Swap
            }
            .is_cancellable()
        );
    }

    #[test]
    fn transitions_follow_section_7() {
        use crate::error::ChooseAssetReason;
        let queued = RowState::Queued {
            op: Operation::Update,
            reason: QueueReason::DownloadSlot,
        };
        let installing = RowState::Installing {
            method: InstallMethod::Swap,
        };
        let failed = RowState::Failed {
            error: MoltError::FilesInUse,
        };
        let choose = RowState::ChooseDownload {
            reason: ChooseAssetReason::PatternMatchesNothing {
                pattern: "x".into(),
            },
        };
        // §7.2: a check starts from any non-working state and ends in a result.
        assert!(RowState::Current.can_become(&RowState::Checking));
        assert!(RowState::Checking.can_become(&RowState::UpdateAvailable));
        assert!(RowState::Checking.can_become(&choose));
        // §7.3: the update pipeline.
        assert!(RowState::UpdateAvailable.can_become(&queued));
        assert!(queued.can_become(&RowState::Downloading));
        assert!(RowState::Downloading.can_become(&RowState::Verifying {
            method: crate::release::Verification::Skipped { why: "x".into() }
        }));
        assert!(installing.can_become(&RowState::Updated));
        assert!(installing.can_become(&failed));
        // An installer in its own window: after a refused silent install, or straight
        // after verification when Molt can't identify the installer.
        let window = RowState::WaitingInstaller {
            since: crate::Timestamp(0),
            why: crate::error::WindowReason::UnknownKind,
        };
        assert!(installing.can_become(&window));
        assert!(
            RowState::Verifying {
                method: crate::release::Verification::Skipped { why: "x".into() }
            }
            .can_become(&window)
        );
        assert!(!RowState::Downloading.can_become(&window));
        // Cancel returns to the previous result, except while installing.
        assert!(RowState::Downloading.can_become(&RowState::UpdateAvailable));
        assert!(!installing.can_become(&RowState::UpdateAvailable));
        // No skipping phases, and no starting mid-pipeline.
        assert!(!RowState::Current.can_become(&RowState::Downloading));
        assert!(!queued.can_become(&RowState::Verifying {
            method: crate::release::Verification::Skipped { why: "x".into() }
        }));
        assert!(!RowState::Checking.can_become(&RowState::Downloading));
        assert!(!RowState::Downloading.can_become(&installing));
        // Close & retry only from app-running.
        let running = RowState::for_failure(&MoltError::FilesInUse).unwrap();
        assert!(running.can_become(&RowState::ClosingApp));
        assert!(!RowState::Current.can_become(&RowState::ClosingApp));
        assert!(RowState::ClosingApp.can_become(&queued));
    }
}
