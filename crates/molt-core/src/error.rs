//! The error taxonomy shared by every crate.
//!
//! git-updater signals failure kinds with flags on `Error` objects (`chooseAsset`,
//! `rateLimited`, `badToken`, `locked`, `elevation`, `licenceAgreement`, `signature`,
//! `networkError`, `status`) and builds the user-facing sentence at the throw site. Molt
//! makes each kind a variant carrying its data, so the engine can decide what to do
//! ([`MoltError::stops_run`]), the UI can offer the right button ([`MoltError::action`]),
//! and the JSON-lines protocol can carry it as `{"code": "...", ...}`.
//!
//! The `Display` strings are plain-English fallbacks for logs and the CLI. The GUI words
//! its own copy from the variant (WP-U3), so these are not the final UX text.

use serde::{Deserialize, Serialize};

use crate::Timestamp;
use crate::config::ConfigError;
use crate::ids::{AppKey, AppType};
use crate::release::DigestAlgo;

/// Every failure Molt reports. Serialized internally tagged: `{"code": "rateLimited", ...}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(
    tag = "code",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum MoltError {
    // ---- release resolution -------------------------------------------------------------
    /// Nothing in the release fits automatically, or a saved pattern stopped matching or
    /// became ambiguous. The row offers **Choose download…** instead of a dead end.
    /// `from`/`to` keep the versions visible in the row (git-updater: `e.chooseAsset` with
    /// `from`/`to`, `core.resolveAsset`). `available` is every asset name in the release.
    #[error("{reason}")]
    ChooseAsset {
        reason: ChooseAssetReason,
        from: Option<String>,
        to: Option<String>,
        available: Vec<String>,
    },
    /// The project publishes only the other package type. Its fix is changing the type
    /// (git-updater: "this app only ships an installer — … change its type"), so it is
    /// deliberately not a `ChooseAsset`. At check time the retype normally handles it.
    #[error("this app only ships {} builds; change its type to {}", .ships.as_str(), .ships.as_str())]
    OnlyShipsOtherType { ships: AppType },
    /// The repository is gone: deleted, renamed or private (a 404 on the repo itself).
    #[error("repository not found (deleted, renamed, or private)")]
    RepoMissing,
    /// The repository exists but has no (matching) releases.
    #[error("no releases found{}", .tag_prefix.as_ref().map(|p| format!(" with tag prefix \"{p}\"")).unwrap_or_default())]
    NoReleases { tag_prefix: Option<String> },

    // ---- GitHub / network ---------------------------------------------------------------
    /// Quota exhausted (primary) or requests too fast (secondary). Stops the run.
    #[error("GitHub rate limit hit")]
    RateLimited {
        limit: RateLimitKind,
        /// Whether a token was in use; without one the fix is adding a token.
        authenticated: bool,
    },
    /// GitHub rejected the token (401 while authenticated). Stops the run.
    #[error("GitHub rejected the access token (expired or revoked?)")]
    BadToken { token: TokenSource },
    /// A non-success HTTP status not covered above.
    #[error("GitHub {status} for {url}")]
    Http { status: u16, url: String },
    /// DNS, TLS, reset or refused connection, after automatic retries.
    #[error("network error reaching {host}: {detail}")]
    Network {
        host: String,
        detail: String,
        /// The network's certificate isn't trusted (a TLS-inspecting proxy, usually).
        tls_untrusted: bool,
    },
    /// The asset is over the download cap (git-updater: 500 MB).
    #[error("asset too large: {bytes} bytes (cap {cap})")]
    AssetTooLarge { bytes: u64, cap: u64 },

    // ---- verification ---------------------------------------------------------------------
    /// The download's hash differs from GitHub's digest or the release's checksums file.
    #[error("checksum mismatch (expected {expected}…, got {actual}…)")]
    VerificationFailed {
        algo: DigestAlgo,
        /// First 12 hex characters of each, as git-updater reports them.
        expected: String,
        actual: String,
    },
    /// macOS: the app verified before the swap and not after; the previous version was
    /// restored (git-updater: `err.signature`, differential `codesign --verify --strict`).
    #[error(
        "the updated app failed signature verification ({reason}); the previous version has been restored"
    )]
    SignatureBroken { reason: String },

    // ---- running apps ------------------------------------------------------------------------
    /// The app is running. Checked before the download and again before the swap.
    #[error("{process} is running; close it, then Retry")]
    AppRunning { process: String, when: RunningCheck },
    /// Windows: the swap's rename failed with EBUSY/EPERM after retries (git-updater:
    /// `err.locked` from `swapDir`).
    #[error("app files are in use; close the app and Retry")]
    FilesInUse,

    // ---- install ----------------------------------------------------------------------------
    /// This install has to happen in the installer's own window: it needs elevation, its
    /// kind can't be identified from its bytes, or (macOS) the dmg has a licence agreement.
    /// The engine catches this, opens the window and moves the row to
    /// `WaitingForInstaller`; it surfaces as an error only when nothing could be opened.
    #[error("this installer has to run in its own window ({why})")]
    InstallerNeedsWindow { why: WindowReason },
    /// A silent installer exited non-zero for a reason other than elevation.
    #[error("installer failed{}: {message}", .exit_code.map(|c| format!(" (exit {c})")).unwrap_or_default())]
    InstallerFailed {
        exit_code: Option<i32>,
        message: String,
    },
    /// A disk image whose payload is a `.pkg`: refused with advice to switch to Installer.
    #[error("this disk image holds an installer package; change the app's type to Installer")]
    DmgContainsPkg,
    /// Extraction failed or produced nothing.
    #[error("couldn't unpack the download: {detail}")]
    Extract { detail: String },

    // ---- config, folders, relocation ---------------------------------------------------------
    /// The config is invalid. `at` locates it (`apps[3]`, `categories[1]`).
    #[error("{0}")]
    Config(ConfigError),
    /// A portable app has no folder: no `dir`, no category, no `portableRoot`.
    #[error("set a portable apps folder first")]
    PortableFolderUnset,
    /// Moving an app's folder (category or folder change) failed; every move was put back
    /// and the config was not saved.
    #[error("couldn't move {app} to {to}: {why}")]
    RelocationFailed {
        app: AppKey,
        to: String,
        why: RelocationFailure,
    },
    /// An edit touched an install-affecting field (folder, type, category) of an app whose
    /// update job is running (PLAN §5.3, per-app locking).
    #[error("wait for {app} to finish updating, then change its folder, type or category")]
    AppBusy { app: AppKey },
    /// The cross-process update lock is held by another Molt (GUI or CLI).
    #[error("another update is already in progress")]
    UpdateLocked { pid: Option<u32> },
    /// An app with this key is already tracked.
    #[error("{app} is already tracked")]
    AlreadyTracked { app: AppKey },
    /// No tracked app has this key.
    #[error("{app} is not tracked")]
    UnknownApp { app: AppKey },

    // ---- other ---------------------------------------------------------------------------------
    /// The user or a newer command cancelled the job.
    #[error("cancelled")]
    Cancelled,
    /// No OS credential store to keep the token in (git-updater: safeStorage unavailable).
    #[error("this system has no secure credential store; set GITHUB_TOKEN instead")]
    NoCredentialStore,
    /// Importing from git-updater failed as a whole (single entries are skipped, not errors).
    #[error("couldn't import from git-updater: {detail}")]
    Import { detail: String },
    /// Molt's own update failed. The running version is untouched.
    #[error("Molt's update failed: {detail}")]
    SelfUpdate { detail: String },
    /// A filesystem or process operation failed. `op` says what was being done.
    #[error("{op} failed for {path}: {detail}")]
    Io {
        op: String,
        path: String,
        detail: String,
    },
    /// A bug or an impossible state. Always logged with context.
    #[error("internal error: {detail}")]
    Internal { detail: String },
}

/// Why no asset could be chosen automatically.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ChooseAssetReason {
    /// Auto-pick found nothing for this platform and type.
    #[error("no {platform} {app_type} asset in release")]
    NothingForPlatform { platform: String, app_type: AppType },
    /// The saved `asset` pattern matches nothing (the project renamed its files).
    #[error("no asset matched \"{pattern}\"")]
    PatternMatchesNothing { pattern: String },
    /// The saved pattern matches several assets.
    #[error("pattern \"{pattern}\" matched {count} assets; tighten it")]
    PatternAmbiguous { pattern: String, count: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RateLimitKind {
    /// `X-RateLimit-Remaining: 0`. Resumes at `reset`.
    Primary { reset: Option<Timestamp> },
    /// 429, or 403 with `Retry-After`, while quota remains.
    Secondary { retry_after_secs: Option<u64> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TokenSource {
    /// Saved in Settings (OS credential store).
    Saved,
    /// The `GITHUB_TOKEN` environment variable.
    Env,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunningCheck {
    BeforeDownload,
    /// The user launched the app while it downloaded.
    BeforeSwap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "camelCase")]
pub enum WindowReason {
    #[error("it needs administrator rights")]
    NeedsElevation,
    #[error("its installer type couldn't be identified")]
    UnknownKind,
    #[error("its disk image has a licence agreement to accept")]
    LicenceAgreement,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RelocationFailure {
    /// EPERM/EBUSY/EACCES: almost always the app is running.
    #[error("is it running? Close it and try again")]
    InUse,
    #[error("the new folder is inside the old one")]
    InsideOld,
    #[error("{detail}")]
    Io { detail: String },
}

/// What the user can do about an error; drives the row's primary action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UserAction {
    Retry,
    /// Close the app (graceful, then force after a second confirmation) and retry.
    CloseAppAndRetry,
    ChooseDownload,
    ChangeType {
        to: AppType,
    },
    /// Add a token (unauthenticated) or wait until `reset`.
    AddTokenOrWait {
        reset: Option<Timestamp>,
    },
    WaitAndRetry {
        retry_after_secs: Option<u64>,
    },
    ReplaceToken {
        token: TokenSource,
    },
    SetPortableFolder,
    /// Open the config or the details pane at `at`.
    FixConfig {
        at: Option<String>,
    },
    /// The previous version is intact; the user can retry later or report the project.
    None,
}

impl MoltError {
    /// Errors after which every later API call in the run would fail the same way and burn
    /// more quota: git-updater's `stopRun` (`e.rateLimited || e.badToken`). The engine
    /// stops scheduling new network work. For a primary rate limit it pauses queued
    /// checks until `reset` instead of failing them (PLAN §5.3).
    pub fn stops_run(&self) -> bool {
        matches!(
            self,
            MoltError::RateLimited { .. } | MoltError::BadToken { .. }
        )
    }

    /// Whether this needs the user to do something specific. `None` means nothing the user
    /// can fix from Molt (it is still shown and logged).
    pub fn action(&self) -> Option<UserAction> {
        use MoltError as E;
        Some(match self {
            E::ChooseAsset { .. } => UserAction::ChooseDownload,
            E::OnlyShipsOtherType { ships } => UserAction::ChangeType { to: *ships },
            E::DmgContainsPkg => UserAction::ChangeType {
                to: AppType::Installer,
            },
            E::RateLimited {
                limit: RateLimitKind::Primary { reset },
                ..
            } => UserAction::AddTokenOrWait { reset: *reset },
            E::RateLimited {
                limit: RateLimitKind::Secondary { retry_after_secs },
                ..
            } => UserAction::WaitAndRetry {
                retry_after_secs: *retry_after_secs,
            },
            E::BadToken { token } => UserAction::ReplaceToken { token: *token },
            E::AppRunning { .. } | E::FilesInUse => UserAction::CloseAppAndRetry,
            E::RelocationFailed {
                why: RelocationFailure::InUse,
                ..
            } => UserAction::CloseAppAndRetry,
            E::Network { .. }
            | E::Http { .. }
            | E::VerificationFailed { .. }
            | E::Extract { .. }
            | E::InstallerFailed { .. }
            | E::AppBusy { .. }
            | E::UpdateLocked { .. } => UserAction::Retry,
            E::PortableFolderUnset => UserAction::SetPortableFolder,
            E::Config(c) => UserAction::FixConfig { at: c.at.clone() },
            E::RepoMissing
            | E::NoReleases { .. }
            | E::AssetTooLarge { .. }
            | E::SignatureBroken { .. }
            | E::InstallerNeedsWindow { .. }
            | E::RelocationFailed { .. }
            | E::AlreadyTracked { .. }
            | E::UnknownApp { .. }
            | E::Cancelled
            | E::NoCredentialStore
            | E::Import { .. }
            | E::SelfUpdate { .. }
            | E::Io { .. }
            | E::Internal { .. } => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rate_limit_and_bad_token_stop_the_run() {
        let stop = [
            MoltError::RateLimited {
                limit: RateLimitKind::Primary { reset: None },
                authenticated: false,
            },
            MoltError::BadToken {
                token: TokenSource::Env,
            },
        ];
        assert!(stop.iter().all(MoltError::stops_run));
        let go = [
            MoltError::RepoMissing,
            MoltError::FilesInUse,
            MoltError::Network {
                host: "api.github.com".into(),
                detail: "ECONNRESET".into(),
                tls_untrusted: false,
            },
        ];
        assert!(!go.iter().any(MoltError::stops_run));
    }

    #[test]
    fn serializes_with_a_code_tag() {
        let e = MoltError::ChooseAsset {
            reason: ChooseAssetReason::PatternMatchesNothing {
                pattern: "*-win-x64.zip".into(),
            },
            from: Some("1.0.0".into()),
            to: Some("1.1.0".into()),
            available: vec!["app-1.1.0-linux.tar.gz".into()],
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["code"], "chooseAsset");
        assert_eq!(v["reason"]["kind"], "patternMatchesNothing");
        assert_eq!(serde_json::from_value::<MoltError>(v).unwrap(), e);
        assert_eq!(e.action(), Some(UserAction::ChooseDownload));
    }
}
