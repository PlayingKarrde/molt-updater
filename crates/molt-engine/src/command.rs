//! What the GUI and CLI ask of the engine.
//!
//! [`Command`]s change things or start jobs and are acknowledged with an [`Ack`] as soon
//! as the engine has accepted them (jobs then report through events). [`Query`]s read and
//! answer with a [`Reply`]; a query whose caller has dropped the reply future is abandoned
//! (the Add sheet's debounced `Validate` relies on that).

use molt_catalog::CatalogMatch;
use molt_core::activity::ActivityEntry;
use molt_core::assets::AssetChoices;
use molt_core::config::{AppDef, AppPatch, Config, ConfigError, Relocation};
use molt_core::release::ReleaseQuery;
use molt_core::state::LatestRelease;
use molt_core::status::AppSnapshot;
use molt_core::{AppKey, AppType, RepoRef};
use molt_github::{GithubToken, Quota};
use molt_import::{ImportPreview, ImportReport, ImportSource};
use serde::{Deserialize, Serialize};

use crate::event::{Banner, TokenStatus, UndoOffer};
use crate::job::{BatchId, JobId, JobInfo, UndoId};

/// Which apps an action covers. The engine never sees filters: the GUI resolves the
/// visible set (scope + status chip + search) or the 2+ selection into an explicit key
/// list, in visible order (U1 Q2, interactions.md §6). Jobs are queued in that order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    /// The whole library ("Check all" with nothing filtered; the CLI's default). A check of
    /// `All` also checks Molt's own release.
    All,
    /// Exactly these apps, in this order. Apps already busy are skipped, not restarted.
    Apps(Vec<AppKey>),
}

/// What *Update* covers (PLAN §4.2, U8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateScope {
    /// Installed apps with a known update. Paused and skipped apps are left out unless the
    /// command's `include_held` is set.
    UpdatesOnly,
    /// "Install 2 not-installed apps": the explicit, separate choice.
    InstallMissing,
    /// `--force`: reinstall the latest even when current (git-updater `force`).
    Force,
    /// git-updater's `update` (the CLI's default): update installed apps that have a newer
    /// release and install the ones that aren't installed yet. Added by O5.
    UpdatesAndInstalls,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelTarget {
    Job(JobId),
    Batch(BatchId),
    App(AppKey),
    All,
}

/// Global preferences edited in Settings. `None` leaves a field alone. The portable apps
/// folder is not here: it has its own command, [`Command::SetPortableRoot`], because
/// changing it may move apps (D6).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsPatch {
    pub check_on_open: Option<bool>,
    pub self_update_prerelease: Option<bool>,
}

/// What the window can open besides an app's own folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// `PortableFolderUnset` when there is none.
    PortableRoot,
    /// A category's folder, by its name.
    Category(String),
    /// config.json, in whatever edits it.
    ConfigFile,
    ConfigFolder,
    DataFolder,
}

/// D6's answer when a new portable apps folder would change the folder of installed apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PortableRootChange {
    /// "Move {n} apps": change the folder and move the apps, all or nothing; undoable.
    Move,
    /// "Leave them": change the folder only (git-updater's behaviour). Those apps then show
    /// as not installed until they are installed in the new folder.
    Leave,
}

#[derive(Debug, Clone)]
pub enum Command {
    // ---- jobs ------------------------------------------------------------------------------
    /// Check for updates. Never installs. Retypes are persisted and reported.
    Check {
        apps: Selection,
    },
    /// Update (or install) and report per row. `dry_run` plans without downloading.
    /// `include_held` also updates paused and skipped apps: the GUI sets it for a row's own
    /// Update button and for a 2+ selection (row-states.md §2.3, §4.2), not for Update N
    /// over the visible set (Q3).
    Update {
        apps: Selection,
        scope: UpdateScope,
        include_held: bool,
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
    /// `waiting-installer` › Stop waiting: stop watching; the row returns to its previous
    /// result.
    StopWaiting {
        key: AppKey,
    },
    /// Open installer again (`installer-unfinished`) or Open disk image again
    /// (`finish-by-hand`): reopen the kept file and go back to watching.
    ReopenInstaller {
        key: AppKey,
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
    /// Single-level undo (Q13, T2): undoes the most recent undoable action. `expect` is the
    /// id the toast was showing; if a newer undoable action has replaced it, the command is
    /// refused with `UndoUnavailable` instead of undoing something else. `Ctrl+Z` sends
    /// `None`.
    Undo {
        expect: Option<UndoId>,
    },
    /// Dismiss the app's notice (retype, relocation, unverified install).
    DismissNotice {
        key: AppKey,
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
    /// Remove an empty category; undoable. A category that still has apps is refused with
    /// `CategoryNotEmpty` (Q18).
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
    /// Change the portable apps folder. `apps` is D6's answer; the engine ignores it when
    /// no installed app is affected ([`Query::PortableRootImpact`] says whether to ask).
    /// With `Move` the affected rows go to `moving`, and the change is undoable.
    SetPortableRoot {
        root: Option<String>,
        apps: PortableRootChange,
    },
    /// D8 / B1 "Restore last backup" (Q14): replace config.json with the newest backup that
    /// parses and validates, keep the broken file beside it as
    /// `config.broken-{timestamp}.json`, and reload. Refused with `NoConfigBackup`.
    RestoreConfigBackup,
    /// D8 "Try again": reload config.json. The engine also watches the file and reloads on
    /// its own when it changes.
    ReloadConfig,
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
    /// Open a folder or file Molt uses.
    OpenPlace {
        place: Place,
    },
    /// Settings: clear the Activity history (undoable).
    ClearActivity,

    // ---- import, self-update, lifecycle ---------------------------------------------------------
    /// Apply a preview the user confirmed (re-runnable: merges by key).
    Import {
        preview: Box<ImportPreview>,
    },
    /// Download, verify and stage Molt's own update, then hand off and exit (PLAN §5.5).
    SelfUpdate,
    /// Quit (Q6, D3): cancel checks, queued jobs, downloads, verifications, waits for
    /// GitHub, and stop watching installer windows, all at once; let installs already
    /// running finish (they can't stop part-way); flush state; then stop. Emits
    /// `ShuttingDown` with the installs left, then `Stopped`. The GUI asks
    /// [`Query::QuitImpact`] first to decide whether to show D3.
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

/// The undo on offer now. Undoable commands ack with [`Ack::Undoable`]; the offer is also
/// pushed as `Event::UndoChanged`, so `Ctrl+Z` and Edit › Undo {action} work after the
/// toast has gone.
pub type CurrentUndo = Option<UndoOffer>;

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
    /// Details pane, Q7 "Show all notes": every release after the installed version up to
    /// the latest, newest first (one API call). `AppSnapshot::releases_behind` says when it
    /// is worth offering.
    ReleaseNotesSince {
        key: AppKey,
    },
    /// Which installed portable apps a new portable apps folder would move (D6). Empty:
    /// change silently.
    PortableRootImpact {
        root: Option<String>,
    },
    /// What quitting now would interrupt (D3). All zero, or only checks: quit without asking.
    QuitImpact,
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
    ReleaseNotes(Vec<ReleaseNotes>),
    PortableRootImpact(Vec<Relocation>),
    QuitImpact(QuitImpact),
}

/// One release's notes for the details pane's "Show all notes".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseNotes {
    pub release: LatestRelease,
}

/// D3's body lines.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuitImpact {
    /// Checks running or waiting: lost harmlessly, no dialog on their own.
    pub checks: u32,
    /// Queued, downloading or verifying: cancelled; nothing is installed from them.
    pub downloads: u32,
    /// Installing: finish before Molt quits.
    pub installs: u32,
    /// Installer windows Molt stops watching ("Check {name} when you next open Molt").
    pub watching: Vec<AppKey>,
}

impl QuitImpact {
    /// D3 is needed unless only checks (or nothing) are running.
    pub fn needs_confirmation(&self) -> bool {
        self.downloads > 0 || self.installs > 0 || !self.watching.is_empty()
    }
}

/// The window's starting state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSnapshot {
    /// The config in use. When config.json couldn't be read at launch (`config_error` is
    /// `Some` and there is no last good version this session) it is empty and the GUI shows
    /// D8 in place of the table.
    pub config: Config,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_error: Option<ConfigError>,
    /// In config order.
    pub apps: Vec<AppSnapshot>,
    pub jobs: Vec<JobInfo>,
    /// Fetched once at launch with the free `/rate_limit` call (Q5), then kept current by
    /// `Quota` events. `None` until that call returns.
    pub quota: Option<Quota>,
    pub banners: Vec<Banner>,
    pub token: TokenStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: CurrentUndo,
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
