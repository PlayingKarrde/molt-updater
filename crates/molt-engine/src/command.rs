//! What the GUI and CLI ask of the engine.
//!
//! [`Command`]s change things or start jobs and are acknowledged with an [`Ack`] as soon
//! as the engine has accepted them (jobs then report through events). [`Query`]s read and
//! answer with a [`Reply`]; a query whose caller has dropped the reply future is abandoned
//! (the Add sheet's debounced `Validate` relies on that).

use molt_catalog::CatalogMatch;
use molt_core::activity::ActivityEntry;
use molt_core::assets::AssetChoices;
use molt_core::config::{AppDef, AppPatch, Config, Relocation};
use molt_core::release::ReleaseQuery;
use molt_core::state::LatestRelease;
use molt_core::status::AppSnapshot;
use molt_core::{AppKey, AppType, RepoRef};
use molt_github::{GithubToken, Quota};
use molt_import::{ImportPreview, ImportReport, ImportSource};
use serde::{Deserialize, Serialize};

use crate::event::Banner;
use crate::job::{BatchId, JobId, JobInfo, UndoId};

/// Which apps an action covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    All,
    Apps(Vec<AppKey>),
}

/// What *Update* covers (PLAN §4.2, U8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateScope {
    /// Update N: installed apps with a known update, not paused, not skipped.
    UpdatesOnly,
    /// "Install 2 not-installed apps": the explicit, separate choice.
    InstallMissing,
    /// `--force`: reinstall the latest even when current (git-updater `force`).
    Force,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelTarget {
    Job(JobId),
    Batch(BatchId),
    App(AppKey),
    All,
}

/// Global preferences edited in Settings. `None` leaves a field alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsPatch {
    pub portable_root: Option<Option<String>>,
    pub check_on_open: Option<bool>,
    pub self_update_prerelease: Option<bool>,
}

#[derive(Debug, Clone)]
pub enum Command {
    // ---- jobs ------------------------------------------------------------------------------
    /// Check for updates. Never installs. Retypes are persisted and reported.
    Check {
        apps: Selection,
    },
    /// Update (or install) and report per row. `dry_run` plans without downloading.
    Update {
        apps: Selection,
        scope: UpdateScope,
        dry_run: bool,
    },
    Cancel {
        target: CancelTarget,
    },
    /// Close the running app: graceful first; `force` after the UI's second confirmation.
    CloseApp {
        key: AppKey,
        force: bool,
    },

    // ---- tracking ----------------------------------------------------------------------------
    /// Start tracking; `install` = the Add sheet's "Add & install".
    AddApp {
        def: Box<AppDef>,
        install: bool,
    },
    /// Details-pane edit. Folder/type/category edits on an app whose update is running are
    /// refused with `AppBusy`; a folder or category change moves files (all or nothing).
    EditApp {
        key: AppKey,
        patch: AppPatch,
    },
    /// Stop tracking (files kept). Acked with an undo id offered by a toast.
    RemoveApps {
        keys: Vec<AppKey>,
    },
    Undo {
        id: UndoId,
    },
    /// The full new order (drag, `Alt+↑/↓`). Keys missing from `order` keep their relative
    /// order at the end.
    ReorderApps {
        order: Vec<AppKey>,
    },
    /// Drag onto a category, or the keyboard equivalent; `None` removes the category.
    MoveToCategory {
        keys: Vec<AppKey>,
        category: Option<String>,
    },
    /// "Skip 17.0.0"; `None` un-skips.
    SkipVersion {
        key: AppKey,
        tag: Option<String>,
    },
    SetPaused {
        key: AppKey,
        paused: bool,
    },

    // ---- categories ---------------------------------------------------------------------------
    AddCategory {
        name: String,
        dir: String,
    },
    /// Rename rewrites every app's `category`; a new `dir` moves the apps' folders.
    EditCategory {
        name: String,
        rename: Option<String>,
        dir: Option<String>,
    },
    /// Its apps become uncategorized (and their folders move back under `portableRoot`).
    /// Undoable.
    RemoveCategory {
        name: String,
    },
    ReorderCategories {
        order: Vec<String>,
    },

    // ---- settings ------------------------------------------------------------------------------
    SetSettings {
        patch: SettingsPatch,
    },
    /// Validates the token against GitHub first, then stores it in the OS credential store.
    /// `None` removes it.
    SetToken {
        token: Option<GithubToken>,
    },

    // ---- desktop actions ----------------------------------------------------------------------
    LaunchApp {
        key: AppKey,
    },
    OpenFolder {
        key: AppKey,
    },
    OpenReleasePage {
        key: AppKey,
    },
    OpenLog,

    // ---- import, self-update, lifecycle ---------------------------------------------------------
    /// Apply a preview the user confirmed (re-runnable: merges by key).
    Import {
        preview: Box<ImportPreview>,
    },
    /// Download, verify and stage Molt's own update, then hand off and exit (PLAN §5.5).
    SelfUpdate,
    /// Cancel running jobs, flush state, stop. Events end with `Stopped`.
    Shutdown,
}

/// Successful acknowledgement of a [`Command`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ack {
    Done,
    /// Jobs were queued; results arrive as events.
    Started {
        batch: Option<BatchId>,
        jobs: Vec<JobId>,
    },
    /// Done, and undoable until the toast goes.
    Undoable {
        undo: UndoId,
    },
    /// Done, and these folders moved.
    Relocated {
        moves: Vec<Relocation>,
    },
    Imported {
        report: ImportReport,
    },
}

#[derive(Debug, Clone)]
pub enum Query {
    /// Everything needed to draw the window: config, every row, jobs, quota, banners. Sent
    /// once after subscribing; events keep it current from then on.
    Snapshot,
    /// The Add sheet's live preview for `owner/repo` (PLAN §4.3).
    Validate {
        repo: RepoRef,
        query: ReleaseQuery,
    },
    /// The download chooser for one app.
    AssetChoices {
        key: AppKey,
    },
    /// Scan this PC (Windows/macOS; empty on Linux).
    ScanInstalled,
    /// Browse all known apps for this OS, with tracked ones flagged.
    Catalog,
    FindImportSources,
    /// Preview an import from a found or user-picked source.
    ImportPreview {
        source: ImportSource,
    },
    /// Quota now; with `candidate`, test a token before saving it.
    Quota {
        candidate: Option<GithubToken>,
    },
    /// Activity entries, newest last; `app` filters for the details pane.
    Activity {
        app: Option<AppKey>,
        limit: usize,
    },
    /// Is there a newer Molt? (Also runs as part of Check all.)
    SelfUpdateCheck,
}

#[derive(Debug, Clone)]
pub enum Reply {
    Snapshot(Box<EngineSnapshot>),
    Validate(Box<ValidatePreview>),
    AssetChoices(Box<AssetChoices>),
    Scan(Vec<CatalogMatch>),
    Catalog(Vec<CatalogListing>),
    ImportSources(Vec<ImportSource>),
    ImportPreview(Box<ImportPreview>),
    Quota(Quota),
    Activity(Vec<ActivityEntry>),
    SelfUpdate(Option<SelfUpdateInfo>),
}

/// The window's starting state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSnapshot {
    pub config: Config,
    /// In config order.
    pub apps: Vec<AppSnapshot>,
    pub jobs: Vec<JobInfo>,
    pub quota: Option<Quota>,
    pub banners: Vec<Banner>,
}

/// What the Add sheet shows before anything is added. The type picker disables a type the
/// project doesn't publish, so the retype surprise can't happen at add time (U9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatePreview {
    pub repo: RepoRef,
    pub latest: LatestRelease,
    /// Every asset in the release (also what `molt list-assets` prints).
    pub assets: Vec<AssetSummary>,
    pub portable: TypeOffer,
    pub installer: TypeOffer,
    /// Types this repo is already tracked as.
    pub tracked_as: Vec<AppType>,
    /// Where a portable copy would go with no category chosen.
    pub default_dir: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetSummary {
    pub name: String,
    pub size: u64,
}

/// Whether one package type is available for this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "offer",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TypeOffer {
    /// Auto-pick would install this file.
    Asset { name: String, size: u64 },
    /// Files exist but none fits automatically: adding works, then Choose download….
    NeedsChoice { candidates: u32 },
    /// The project publishes no build of this type for this platform.
    NotPublished,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogListing {
    pub name: String,
    pub repo: RepoRef,
    pub tracked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfUpdateInfo {
    pub version: String,
    /// False where Molt can't apply in place (dev build, unwritable install folder); the
    /// banner then links to the release page.
    pub can_apply: bool,
    pub notes: Option<String>,
}
