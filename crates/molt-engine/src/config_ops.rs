//! Config changes: the one pipeline every edit goes through, and the commands built on it.
//!
//! Every change is: take the config lock (in process, then the cross-process
//! `config.lock` file shared with the CLI), read config.json afresh (refusing to save over
//! one that doesn't load), apply the edit to that fresh copy, validate it (a portable app
//! with no folder is reported per app, D8-F20), move any folders the edit implies (all or
//! nothing, journaled, under the update lock), save, then commit or undo the moves
//! straight after the save (R2 carry-forward).

use std::collections::{BTreeSet, HashSet};
use std::fs::{File, OpenOptions};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use fs4::{FileExt, TryLockError};
use molt_core::activity::ActivityKind;
use molt_core::config::{
    AppDef, AppPatch, Category, Config, ConfigError, Relocation, default_portable_dir,
    effective_dir, find_category, plan_relocations, validate,
};
use molt_core::outcome::RetypeNotice;
use molt_core::status::{Notice, RowState};
use molt_core::{AppKey, AppType, MoltError};
use molt_install::RelocationNote;
use tokio::sync::RwLockWriteGuard;

use crate::Ack;
use crate::command::{Command, PortableRootChange, Selection, UpdateScope};
use crate::engine::{Bk, Inner, UndoData};
use crate::event::{Banner, BannerKind, Event, ToastAction, ToastKind, ToastLevel, UndoAction};
use crate::jobs::{Kind, io_error};
use crate::rows;

/// How long a config save waits for the other Molt process to finish its own.
const CONFIG_LOCK_WAIT: Duration = Duration::from_secs(10);

/// Commands that change the config (or Molt's other files) run on the config worker, in
/// order.
pub(crate) fn is_config_command(command: &Command) -> bool {
    matches!(
        command,
        Command::AddApp { .. }
            | Command::EditApp { .. }
            | Command::RemoveApps { .. }
            | Command::Undo { .. }
            | Command::ReorderApps { .. }
            | Command::MoveToCategory { .. }
            | Command::SkipVersion { .. }
            | Command::SetPaused { .. }
            | Command::AddCategory { .. }
            | Command::EditCategory { .. }
            | Command::RemoveCategory { .. }
            | Command::ReorderCategories { .. }
            | Command::SetSettings { .. }
            | Command::SetPortableRoot { .. }
            | Command::RestoreConfigBackup
            | Command::ReloadConfig
            | Command::Import { .. }
            | Command::ClearActivity
    )
}

/// Validate, reporting portable apps with no folder per app instead of refusing the whole
/// config (D8-F20). Returns those apps.
pub(crate) fn validate_lenient(config: &Config) -> Result<BTreeSet<AppKey>, ConfigError> {
    let mut probe = config.clone();
    let mut unset = BTreeSet::new();
    for app in &mut probe.apps {
        if app.app_type == AppType::Portable && effective_dir(config, app).is_none() {
            unset.insert(app.key());
            app.dir = Some("folder-unset".into());
        }
    }
    validate(&probe)?;
    Ok(unset)
}

/// The cross-process config lock: `config.lock` beside Molt's other files.
#[derive(Debug)]
pub(crate) struct ConfigFileLock(File);

impl Drop for ConfigFileLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}

fn try_config_lock(dir: &Path) -> std::io::Result<Option<ConfigFileLock>> {
    std::fs::create_dir_all(dir)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("config.lock"))?;
    match FileExt::try_lock(&file) {
        Ok(()) => Ok(Some(ConfigFileLock(file))),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// What a config change did.
#[derive(Debug, Default)]
pub(crate) struct Changed {
    pub moved: Vec<Relocation>,
    pub notes: Vec<RelocationNote>,
}

/// A config edit and what goes with it.
pub(crate) struct Edit<'a> {
    pub edit: &'a mut (dyn FnMut(&mut Config) -> Result<(), MoltError> + Send),
    /// Also move the portable apps whose folder comes from `portableRoot` (D6 "Move").
    pub root_moves: bool,
    /// Rows to carry to a new key (a retype or type change), so they keep their place and
    /// their running job.
    pub rekeys: Vec<(AppKey, AppKey)>,
}

/// The moves a new `portableRoot` implies: apps with no pin and no category.
pub(crate) fn root_moves(old: &Config, new: &Config) -> Vec<Relocation> {
    let mut moves = Vec::new();
    for app in &new.apps {
        if app.app_type != AppType::Portable
            || app.dir.as_deref().is_some_and(|d| !d.is_empty())
            || app.category.as_deref().is_some_and(|c| !c.is_empty())
        {
            continue;
        }
        let (Some(from), Some(to)) = (
            default_portable_dir(old, app),
            default_portable_dir(new, app),
        ) else {
            continue;
        };
        if from != to {
            moves.push(Relocation {
                key: app.key(),
                from,
                to,
            });
        }
    }
    moves
}

/// Fields locked while the app's update runs: everything but beta, skip and pause
/// (row-states.md §1 "install fields", §5).
fn touches_locked_fields(patch: &AppPatch) -> bool {
    patch.touches_install_fields()
        || patch.tag_prefix.is_some()
        || patch.asset.is_some()
        || patch.strip.is_some()
        || patch.installer_kind.is_some()
        || patch.installer_args.is_some()
        || patch.detect.is_some()
        || patch.process.is_some()
}

impl<B: Bk> Inner<B> {
    async fn config_file_lock(&self) -> Result<ConfigFileLock, MoltError> {
        let dir = self.store.paths().config_dir.clone();
        let deadline = tokio::time::Instant::now() + CONFIG_LOCK_WAIT;
        loop {
            let d = dir.clone();
            let got = tokio::task::spawn_blocking(move || try_config_lock(&d))
                .await
                .map_err(|e| MoltError::Internal {
                    detail: e.to_string(),
                })?
                .map_err(|e| io_error("take the config lock", &dir, &e))?;
            if let Some(lock) = got {
                return Ok(lock);
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(MoltError::Io {
                    op: "take the config lock".into(),
                    path: dir.join("config.lock").display().to_string(),
                    detail: "another Molt process is saving the config".into(),
                });
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// config.json can't be used. With a good config from earlier this session, Molt keeps
    /// it and shows B1; otherwise the GUI shows D8.
    pub(crate) fn config_went_bad(&self, error: ConfigError) {
        let had_good = {
            let mut st = self.st();
            st.config_error = Some(error.clone());
            st.good
        };
        self.emit(Event::ConfigUnreadable {
            error: error.clone(),
            at_launch: !had_good,
        });
        if had_good {
            self.banner(Banner::ConfigInvalid { error });
        }
    }

    fn refuse_if_bad(&self) -> Result<(), MoltError> {
        let st = self.st();
        if st.good {
            return Ok(());
        }
        Err(MoltError::Config(st.config_error.clone().unwrap_or(
            ConfigError {
                at: None,
                problem: molt_core::config::ConfigProblem::Syntax {
                    line: 0,
                    column: 0,
                    detail: "config.json could not be read".into(),
                },
            },
        )))
    }

    /// The pipeline (module docs).
    pub(crate) async fn change(self: &Arc<Self>, edit: Edit<'_>) -> Result<Changed, MoltError> {
        let _serial = self.cfg_mutex.lock().await;
        // Never save over a config that failed to load.
        self.refuse_if_bad()?;
        let _file_lock = self.config_file_lock().await?;
        let store = self.store.clone();
        let fresh = match tokio::task::spawn_blocking(move || store.load_config()).await {
            Ok(Ok(c)) => c,
            Ok(Err(MoltError::Config(e))) => {
                self.config_went_bad(e.clone());
                return Err(MoltError::Config(e));
            }
            Ok(Err(e)) => return Err(e),
            Err(e) => {
                return Err(MoltError::Internal {
                    detail: e.to_string(),
                });
            }
        };
        if let Err(e) = validate_lenient(&fresh) {
            self.config_went_bad(e.clone());
            return Err(MoltError::Config(e));
        }
        let mut next = fresh.clone();
        (edit.edit)(&mut next)?;
        let unset = validate_lenient(&next).map_err(MoltError::Config)?;
        let os = self.os();
        let plan = plan_relocations(&fresh, &next, os);
        let mut next = plan.config;
        let mut moves = plan.moves;
        if edit.root_moves {
            for m in root_moves(&fresh, &next) {
                if !moves.iter().any(|x| x.key == m.key) {
                    moves.push(m);
                }
            }
        }
        // A move whose source has nothing in it is just a new folder for a later install.
        moves.retain(|m| self.dir_has_files(&m.from));

        let mut changed = Changed::default();
        // Held until the new config is in use: a job that waited for the move must see it.
        let mut _gate = None;
        if moves.is_empty() {
            self.save_config_blocking(next.clone()).await?;
        } else {
            changed.moved = moves.clone();
            let (notes, gate) = self.relocate_and_save(&moves, &mut next).await?;
            changed.notes = notes;
            _gate = Some(gate);
        }
        self.adopt(fresh, next, unset, &edit.rekeys);
        Ok(changed)
    }

    async fn save_config_blocking(&self, config: Config) -> Result<(), MoltError> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || store.save_config(&config))
            .await
            .map_err(|e| MoltError::Internal {
                detail: e.to_string(),
            })?
    }

    /// Move folders, save, then commit (or undo when the save fails). Locked rows refuse;
    /// the rows show `moving` meanwhile. Swaps stay out until the returned guard is dropped.
    async fn relocate_and_save<'a>(
        self: &'a Arc<Self>,
        moves: &[Relocation],
        next: &mut Config,
    ) -> Result<(Vec<RelocationNote>, RwLockWriteGuard<'a, ()>), MoltError> {
        {
            let st = self.st();
            for m in moves {
                if st.rows.get(&m.key).is_some_and(|r| {
                    r.state.locks_install_fields()
                        || r.job
                            .is_some_and(|j| st.jobs.get(&j).is_some_and(|e| e.installing))
                }) {
                    return Err(MoltError::AppBusy { app: m.key.clone() });
                }
            }
        }
        // No swap runs while folders move, and no move starts while one runs.
        let gate = self.swap_gate.write().await;
        let _share = self.lock_share().await?;
        let restore: Vec<(AppKey, RowState)> = {
            let mut st = self.st();
            let mut restore = Vec::new();
            for m in moves {
                if let Some(row) = st.rows.get_mut(&m.key) {
                    restore.push((m.key.clone(), row.state.clone()));
                    row.state = RowState::Moving { to: m.to.clone() };
                }
            }
            for m in moves {
                self.emit_row_locked(&st, &m.key);
            }
            restore
        };
        let put_back = |me: &Self| {
            let mut st = me.st();
            for (key, state) in &restore {
                if let Some(row) = st.rows.get_mut(key) {
                    row.state = state.clone();
                }
            }
            for (key, _) in &restore {
                me.emit_row_locked(&st, key);
            }
        };
        let me = self.clone();
        let journal = self.store.paths().journal_dir();
        let list = moves.to_vec();
        let txn =
            tokio::task::spawn_blocking(move || molt_install::relocate(&me.fs, &journal, &list))
                .await
                .map_err(|e| MoltError::Internal {
                    detail: e.to_string(),
                })?;
        let txn = match txn {
            Ok(t) => t,
            Err(e) => {
                put_back(self);
                return Err(e);
            }
        };
        let mut notes = txn.notes.clone();
        let saved = self.save_config_blocking(next.clone()).await;
        let me = self.clone();
        let committed = tokio::task::spawn_blocking(move || match saved {
            Ok(()) => Ok(txn.commit(&me.fs)),
            Err(e) => {
                txn.undo(&me.fs);
                Err(e)
            }
        })
        .await
        .map_err(|e| MoltError::Internal {
            detail: e.to_string(),
        })?;
        put_back(self);
        match committed {
            Ok(more) => {
                notes.extend(more);
                self.relocation_notices(&notes);
                self.activity(ActivityKind::Relocated {
                    moves: moves.to_vec(),
                });
                Ok((notes, gate))
            }
            Err(e) => Err(e),
        }
    }

    fn relocation_notices(&self, notes: &[RelocationNote]) {
        let mut st = self.st();
        for note in notes {
            let (key, notice) = match note {
                RelocationNote::TargetHadFiles { app, old_copy } => (
                    app,
                    Notice::RelocationUsedExisting {
                        path: String::new(),
                        old: old_copy.clone(),
                    },
                ),
                RelocationNote::OldCopyNotDeleted { app, path, detail } => (
                    app,
                    Notice::RelocationCopyNotDeleted {
                        path: String::new(),
                        old: path.clone(),
                        reason: detail.clone(),
                    },
                ),
            };
            if let Some(row) = st.rows.get_mut(key) {
                row.notice = Some(notice);
            }
        }
    }

    /// Make `next` the config in use and bring the rows in line with it.
    pub(crate) fn adopt(
        self: &Arc<Self>,
        before: Config,
        next: Config,
        unset: BTreeSet<AppKey>,
        rekeys: &[(AppKey, AppKey)],
    ) {
        let mut added = Vec::new();
        {
            let mut st = self.st();
            let previous = std::mem::replace(&mut st.config, next.clone());
            let _ = before;
            st.good = true;
            st.config_error = None;
            st.folder_unset = unset;
            for (from, to) in rekeys {
                if let Some(row) = st.rows.remove(from) {
                    st.rows.insert(to.clone(), row);
                }
                if let Some(entry) = st.cache.apps.remove(from) {
                    st.cache.apps.insert(to.clone(), entry);
                }
            }
            let keep: HashSet<AppKey> = next.apps.iter().map(AppDef::key).collect();
            let gone: Vec<AppKey> = st
                .rows
                .keys()
                .filter(|k| !keep.contains(*k))
                .cloned()
                .collect();
            for key in gone {
                if let Some(row) = st.rows.remove(&key) {
                    if let Some(job) = row.job
                        && let Some(entry) = st.jobs.get(&job)
                    {
                        entry.cancel.cancel();
                    }
                    if let Some(w) = row.watch {
                        w.token.cancel();
                    }
                }
                self.emit(Event::AppRemoved { key });
            }
            self.emit(Event::ConfigChanged {
                config: Box::new(next.clone()),
            });
            for def in &next.apps {
                let key = def.key();
                if !st.rows.contains_key(&key) {
                    let row = rows::launch_row(&st, def);
                    st.rows.insert(key.clone(), row);
                    added.push(key.clone());
                    continue;
                }
                let old = previous.apps.iter().find(|a| a.key() == key);
                if old == Some(def) {
                    continue;
                }
                let record_tag = st.state.apps.get(&key).map(|r| r.tag.clone());
                if let Some(row) = st.rows.get_mut(&key)
                    && row.job.is_none()
                    && rows::is_derived(&row.state)
                    && !matches!(row.state, RowState::Loading)
                {
                    let next_state = rows::rederive(def, row, record_tag.as_deref());
                    row.set(next_state);
                }
                self.emit_row_locked(&st, &key);
            }
        }
        self.clear_banner(BannerKind::ConfigInvalid);
        self.update_folder_banner();
        if !added.is_empty() {
            let me = self.clone();
            tokio::spawn(async move { me.refresh_installed(added, None).await });
        }
    }

    /// B5: portable apps with no folder.
    pub(crate) fn update_folder_banner(&self) {
        let n = self.st().folder_unset.len() as u32;
        if n == 0 {
            self.clear_banner(BannerKind::PortableFolderUnset);
        } else {
            self.banner(Banner::PortableFolderUnset { apps: n });
        }
    }

    /// Fill in rows' Current column from the inventory (§7.1) and recompute the states
    /// that depend on it. `generation`: scan for it, else use the last scan.
    pub(crate) async fn refresh_installed(
        self: &Arc<Self>,
        keys: Vec<AppKey>,
        generation: Option<u64>,
    ) {
        self.reload_state();
        let records = match generation {
            Some(g) => self.inv.all(&self.platform, g).await.ok(),
            None => match self.inv.last().await {
                Some(r) => Some(r),
                None => self.inv.all(&self.platform, 0).await.ok(),
            },
        };
        for key in keys {
            let Some(def) = self.def_of(&key) else {
                continue;
            };
            let own = self.inv.own(&key, generation.unwrap_or(0)).await;
            let info = self.installed_info(
                &def,
                own.as_ref().or(records.as_ref()).map(|r| r.as_slice()),
            );
            let mut st = self.st();
            let record_tag = st.state.apps.get(&key).map(|r| r.tag.clone());
            let Some(row) = st.rows.get_mut(&key) else {
                continue;
            };
            row.installed = info;
            if row.job.is_none() && rows::is_derived(&row.state) {
                let next = rows::rederive(&def, row, record_tag.as_deref());
                row.set(next);
            }
            self.emit_row_locked(&st, &key);
        }
    }

    /// Persist a retype a check found (git-updater `applyRetypes`). `false` when the app
    /// is already tracked as the other type: correcting would duplicate it, so the miscast
    /// entry is left for the user to untrack.
    pub(crate) async fn apply_retype(
        self: &Arc<Self>,
        key: &AppKey,
        notice: &RetypeNotice,
        job: crate::job::JobId,
    ) -> bool {
        let to_key = AppKey::new(key.repo.clone(), notice.to);
        let (k, n) = (key.clone(), notice.clone());
        let mut edit = move |cfg: &mut Config| -> Result<(), MoltError> {
            if cfg
                .apps
                .iter()
                .any(|a| a.key() == AppKey::new(k.repo.clone(), n.to))
            {
                return Err(MoltError::AlreadyTracked {
                    app: AppKey::new(k.repo.clone(), n.to),
                });
            }
            let Some(i) = cfg.apps.iter().position(|a| a.key() == k) else {
                return Err(MoltError::UnknownApp { app: k.clone() });
            };
            let mut entry = cfg.apps[i].clone();
            entry.app_type = n.to;
            // A folder that is just the default isn't pinned, so the app keeps following
            // its category (git-updater).
            if n.to == AppType::Portable && n.dir != default_portable_dir(cfg, &entry) {
                entry.dir = n.dir.clone();
            }
            cfg.apps[i] = entry;
            Ok(())
        };
        let done = self
            .change(Edit {
                edit: &mut edit,
                root_moves: false,
                rekeys: vec![(key.clone(), to_key.clone())],
            })
            .await;
        if done.is_err() {
            return false;
        }
        {
            let mut st = self.st();
            if let Some(entry) = st.jobs.get_mut(&job) {
                entry.info.app = Some(to_key.clone());
            }
            if let Some(row) = st.rows.get_mut(&to_key) {
                row.notice = Some(Notice::Retyped {
                    notice: notice.clone(),
                });
            }
        }
        self.emit(Event::AppRekeyed {
            from: key.clone(),
            to: to_key.clone(),
            notice: notice.clone(),
        });
        self.toast(
            ToastLevel::Info,
            ToastKind::Retyped {
                from: key.clone(),
                to: to_key.clone(),
                notice: notice.clone(),
            },
            Some(ToastAction::Show {
                app: to_key.clone(),
            }),
        );
        self.activity(ActivityKind::Retyped {
            from: key.clone(),
            to: to_key,
            notice: notice.clone(),
        });
        true
    }

    /// A config edit with no folder moves of its own beyond what the plan finds.
    pub(crate) async fn change_config(
        self: &Arc<Self>,
        edit: &mut (dyn FnMut(&mut Config) -> Result<(), MoltError> + Send),
        rekeys: Vec<(AppKey, AppKey)>,
    ) -> Result<Changed, MoltError> {
        self.change(Edit {
            edit,
            root_moves: false,
            rekeys,
        })
        .await
    }

    fn locked(&self, key: &AppKey) -> bool {
        self.st()
            .rows
            .get(key)
            .is_some_and(|r| r.state.locks_install_fields())
    }

    fn undo_apps(&self, keys: &[AppKey]) -> Vec<(usize, AppDef)> {
        let st = self.st();
        st.config
            .apps
            .iter()
            .enumerate()
            .filter(|(_, a)| keys.contains(&a.key()))
            .map(|(i, a)| (i, a.clone()))
            .collect()
    }

    fn undo_toast(&self, kind: ToastKind, undo: crate::job::UndoId) {
        self.toast(ToastLevel::Info, kind, Some(ToastAction::Undo { undo }));
    }

    /// Run one config command (on the config worker).
    pub(crate) async fn config_command(
        self: &Arc<Self>,
        command: Command,
    ) -> Result<Ack, MoltError> {
        match command {
            Command::AddApp { def, install } => {
                let def = *def;
                let key = def.key();
                let d = def.clone();
                self.change_config(
                    &mut move |cfg| {
                        if cfg.apps.iter().any(|a| a.key() == d.key()) {
                            return Err(MoltError::AlreadyTracked { app: d.key() });
                        }
                        cfg.apps.push(d.clone());
                        Ok(())
                    },
                    Vec::new(),
                )
                .await?;
                self.activity(ActivityKind::Added { app: key.clone() });
                if install {
                    // The row needs its Current column first, so Install vs Update is right.
                    self.refresh_installed(vec![key.clone()], None).await;
                    return self.start_jobs(
                        Selection::Apps(vec![key]),
                        Kind::Update {
                            scope: UpdateScope::UpdatesAndInstalls,
                            include_held: true,
                            dry_run: false,
                        },
                    );
                }
                Ok(Ack::Done)
            }
            Command::EditApp { key, patch } => self.edit_app(key, patch).await,
            Command::RemoveApps { keys } => self.remove_apps(keys).await,
            Command::Undo { expect } => self.undo(expect).await,
            Command::ReorderApps { order } => {
                self.change_config(
                    &mut move |cfg| {
                        let mut apps = std::mem::take(&mut cfg.apps);
                        let mut out = Vec::with_capacity(apps.len());
                        for key in &order {
                            if let Some(i) = apps.iter().position(|a| a.key() == *key) {
                                out.push(apps.remove(i));
                            }
                        }
                        out.extend(apps);
                        cfg.apps = out;
                        Ok(())
                    },
                    Vec::new(),
                )
                .await?;
                Ok(Ack::Done)
            }
            Command::MoveToCategory { keys, category } => {
                for key in &keys {
                    if self.locked(key) {
                        return Err(MoltError::AppBusy { app: key.clone() });
                    }
                }
                let before = self.undo_apps(&keys);
                let (ks, cat) = (keys.clone(), category.clone());
                let changed = self
                    .change_config(
                        &mut move |cfg| {
                            let name = cat.as_ref().map(|c| {
                                find_category(cfg, c)
                                    .map(|x| x.name.clone())
                                    .unwrap_or_else(|| c.clone())
                            });
                            for app in &mut cfg.apps {
                                if ks.contains(&app.key()) {
                                    app.category = name.clone();
                                }
                            }
                            Ok(())
                        },
                        Vec::new(),
                    )
                    .await?;
                let moved = !changed.moved.is_empty();
                let undo = self.offer_undo(
                    UndoAction::MoveToCategory {
                        apps: keys.clone(),
                        category,
                        moved,
                    },
                    UndoData {
                        apps: before,
                        drop_keys: Vec::new(),
                        categories: None,
                        portable_root: None,
                        activity: None,
                    },
                );
                if moved {
                    self.toast(
                        ToastLevel::Success,
                        ToastKind::Relocated { apps: keys },
                        Some(ToastAction::Undo { undo }),
                    );
                    return Ok(Ack::Relocated {
                        moves: changed.moved,
                    });
                }
                Ok(Ack::Undoable { undo })
            }
            Command::SkipVersion { key, tag } => {
                let before = self.undo_apps(std::slice::from_ref(&key));
                let (k, t) = (key.clone(), tag.clone());
                self.change_config(
                    &mut move |cfg| {
                        let app = cfg
                            .apps
                            .iter_mut()
                            .find(|a| a.key() == k)
                            .ok_or(MoltError::UnknownApp { app: k.clone() })?;
                        app.skip_version = t.clone();
                        Ok(())
                    },
                    Vec::new(),
                )
                .await?;
                match tag {
                    Some(version) => Ok(Ack::Undoable {
                        undo: self.offer_undo(
                            UndoAction::SkipVersion { app: key, version },
                            UndoData {
                                apps: before,
                                drop_keys: Vec::new(),
                                categories: None,
                                portable_root: None,
                                activity: None,
                            },
                        ),
                    }),
                    None => Ok(Ack::Done),
                }
            }
            Command::SetPaused { key, paused } => {
                let before = self.undo_apps(std::slice::from_ref(&key));
                let k = key.clone();
                self.change_config(
                    &mut move |cfg| {
                        let app = cfg
                            .apps
                            .iter_mut()
                            .find(|a| a.key() == k)
                            .ok_or(MoltError::UnknownApp { app: k.clone() })?;
                        app.paused = paused;
                        Ok(())
                    },
                    Vec::new(),
                )
                .await?;
                if paused {
                    return Ok(Ack::Undoable {
                        undo: self.offer_undo(
                            UndoAction::Pause { apps: vec![key] },
                            UndoData {
                                apps: before,
                                drop_keys: Vec::new(),
                                categories: None,
                                portable_root: None,
                                activity: None,
                            },
                        ),
                    });
                }
                Ok(Ack::Done)
            }
            Command::AddCategory { name, dir } => {
                self.change_config(
                    &mut move |cfg| {
                        cfg.categories.push(Category {
                            name: name.clone(),
                            dir: dir.clone(),
                            extra: Default::default(),
                        });
                        Ok(())
                    },
                    Vec::new(),
                )
                .await?;
                Ok(Ack::Done)
            }
            Command::EditCategory { name, rename, dir } => {
                self.edit_category(name, rename, dir).await
            }
            Command::RemoveCategory { name } => {
                let (categories, apps) = {
                    let st = self.st();
                    let n = st
                        .config
                        .apps
                        .iter()
                        .filter(|a| {
                            a.category.as_deref().is_some_and(|c| {
                                find_category(&st.config, c).is_some_and(|x| {
                                    x.name.trim().eq_ignore_ascii_case(name.trim())
                                })
                            })
                        })
                        .count();
                    (st.config.categories.clone(), n)
                };
                if apps > 0 {
                    return Err(MoltError::CategoryNotEmpty {
                        category: name,
                        apps,
                    });
                }
                let n = name.clone();
                self.change_config(
                    &mut move |cfg| {
                        let before = cfg.categories.len();
                        cfg.categories
                            .retain(|c| !c.name.trim().eq_ignore_ascii_case(n.trim()));
                        if cfg.categories.len() == before {
                            return Err(MoltError::Config(ConfigError {
                                at: None,
                                problem: molt_core::config::ConfigProblem::UnknownCategory {
                                    name: n.clone(),
                                },
                            }));
                        }
                        Ok(())
                    },
                    Vec::new(),
                )
                .await?;
                let undo = self.offer_undo(
                    UndoAction::RemoveCategory { name: name.clone() },
                    UndoData {
                        apps: Vec::new(),
                        drop_keys: Vec::new(),
                        categories: Some(categories),
                        portable_root: None,
                        activity: None,
                    },
                );
                self.undo_toast(ToastKind::CategoryRemoved { name }, undo);
                Ok(Ack::Undoable { undo })
            }
            Command::ReorderCategories { order } => {
                self.change_config(
                    &mut move |cfg| {
                        let mut cats = std::mem::take(&mut cfg.categories);
                        let mut out = Vec::with_capacity(cats.len());
                        for name in &order {
                            if let Some(i) = cats
                                .iter()
                                .position(|c| c.name.trim().eq_ignore_ascii_case(name.trim()))
                            {
                                out.push(cats.remove(i));
                            }
                        }
                        out.extend(cats);
                        cfg.categories = out;
                        Ok(())
                    },
                    Vec::new(),
                )
                .await?;
                Ok(Ack::Done)
            }
            Command::SetSettings { patch } => {
                self.change_config(
                    &mut move |cfg| {
                        if let Some(v) = patch.check_on_open {
                            cfg.check_on_open = v;
                        }
                        if let Some(v) = patch.self_update_prerelease {
                            cfg.self_update_prerelease = v;
                        }
                        Ok(())
                    },
                    Vec::new(),
                )
                .await?;
                Ok(Ack::Done)
            }
            Command::SetPortableRoot { root, apps } => {
                let (before_root, before_apps) = {
                    let st = self.st();
                    (st.config.portable_root.clone(), st.config.apps.clone())
                };
                let r = root.clone().filter(|r| !r.is_empty());
                let mut edit = move |cfg: &mut Config| -> Result<(), MoltError> {
                    cfg.portable_root = r.clone();
                    Ok(())
                };
                let changed = self
                    .change(Edit {
                        edit: &mut edit,
                        root_moves: apps == PortableRootChange::Move,
                        rekeys: Vec::new(),
                    })
                    .await?;
                if changed.moved.is_empty() {
                    return Ok(Ack::Done);
                }
                let undo = self.offer_undo(
                    UndoAction::MovePortableRoot {
                        path: before_root.clone().unwrap_or_default(),
                        apps: changed.moved.len() as u32,
                    },
                    UndoData {
                        apps: before_apps.into_iter().enumerate().collect(),
                        drop_keys: Vec::new(),
                        categories: None,
                        portable_root: Some(before_root),
                        activity: None,
                    },
                );
                self.toast(
                    ToastLevel::Success,
                    ToastKind::Relocated {
                        apps: changed.moved.iter().map(|m| m.key.clone()).collect(),
                    },
                    Some(ToastAction::Undo { undo }),
                );
                Ok(Ack::Relocated {
                    moves: changed.moved,
                })
            }
            Command::RestoreConfigBackup => {
                let _serial = self.cfg_mutex.lock().await;
                let _file_lock = self.config_file_lock().await?;
                let store = self.store.clone();
                let now = self.now();
                let restored =
                    tokio::task::spawn_blocking(move || store.restore_config_backup(now))
                        .await
                        .map_err(|e| MoltError::Internal {
                            detail: e.to_string(),
                        })??;
                let unset = validate_lenient(&restored).map_err(MoltError::Config)?;
                let before = self.st().config.clone();
                self.adopt(before, restored, unset, &[]);
                Ok(Ack::Done)
            }
            Command::ReloadConfig => {
                let _serial = self.cfg_mutex.lock().await;
                let store = self.store.clone();
                let loaded = tokio::task::spawn_blocking(move || store.load_config())
                    .await
                    .map_err(|e| MoltError::Internal {
                        detail: e.to_string(),
                    })?;
                let config = match loaded {
                    Ok(c) => c,
                    Err(MoltError::Config(e)) => {
                        self.config_went_bad(e.clone());
                        return Err(MoltError::Config(e));
                    }
                    Err(e) => return Err(e),
                };
                match validate_lenient(&config) {
                    Ok(unset) => {
                        let before = self.st().config.clone();
                        self.adopt(before, config, unset, &[]);
                        Ok(Ack::Done)
                    }
                    Err(e) => {
                        self.config_went_bad(e.clone());
                        Err(MoltError::Config(e))
                    }
                }
            }
            Command::Import { preview } => self.import(*preview).await,
            Command::ClearActivity => {
                let entries = self.store.load_activity()?;
                let path = self.store.paths().activity_file();
                match std::fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(io_error("clear the activity log", &path, &e)),
                }
                Ok(Ack::Undoable {
                    undo: self.offer_undo(
                        UndoAction::ClearActivity,
                        UndoData {
                            apps: Vec::new(),
                            drop_keys: Vec::new(),
                            categories: None,
                            portable_root: None,
                            activity: Some(entries),
                        },
                    ),
                })
            }
            other => Err(MoltError::Internal {
                detail: format!("not a config command: {other:?}"),
            }),
        }
    }

    async fn edit_app(self: &Arc<Self>, key: AppKey, patch: AppPatch) -> Result<Ack, MoltError> {
        let Some(old) = self.def_of(&key) else {
            return Err(MoltError::UnknownApp { app: key });
        };
        if touches_locked_fields(&patch) && self.locked(&key) {
            return Err(MoltError::AppBusy { app: key });
        }
        let mut new = old.clone();
        new.apply(&patch);
        let new_key = new.key();
        let rekeys = if new_key != key {
            vec![(key.clone(), new_key.clone())]
        } else {
            Vec::new()
        };
        let before = self.undo_apps(std::slice::from_ref(&key));
        let (k, p) = (key.clone(), patch.clone());
        let changed = self
            .change_config(
                &mut move |cfg| {
                    let i = cfg
                        .apps
                        .iter()
                        .position(|a| a.key() == k)
                        .ok_or(MoltError::UnknownApp { app: k.clone() })?;
                    let mut app = cfg.apps[i].clone();
                    app.apply(&p);
                    if app.key() != k && cfg.apps.iter().any(|a| a.key() == app.key()) {
                        return Err(MoltError::AlreadyTracked { app: app.key() });
                    }
                    cfg.apps[i] = app;
                    Ok(())
                },
                rekeys,
            )
            .await?;
        let data = UndoData {
            apps: before,
            drop_keys: vec![new_key.clone()],
            categories: None,
            portable_root: None,
            activity: None,
        };
        let undo = if patch.app_type.is_some() && new_key != key {
            Some(self.offer_undo(
                UndoAction::ChangeType {
                    app: new_key.clone(),
                    to: new.app_type,
                },
                data,
            ))
        } else if let Some(dir) = &patch.dir {
            Some(self.offer_undo(
                UndoAction::ChangeFolder {
                    app: new_key.clone(),
                    path: dir.clone().unwrap_or_default(),
                },
                data,
            ))
        } else if let Some(asset) = &patch.asset {
            Some(self.offer_undo(
                UndoAction::DownloadChoice {
                    app: new_key.clone(),
                    pattern: asset.as_ref().map(|p| p.0.clone()),
                },
                data,
            ))
        } else if let Some(category) = &patch.category {
            Some(self.offer_undo(
                UndoAction::MoveToCategory {
                    apps: vec![new_key.clone()],
                    category: category.clone(),
                    moved: !changed.moved.is_empty(),
                },
                data,
            ))
        } else {
            None
        };
        // An install-field or beta change starts a check of this app (row-states.md §5);
        // a running check restarts on its own when it sees the new config.
        if touches_locked_fields(&patch) || patch.prerelease.is_some() {
            let _ = self.start_jobs(Selection::Apps(vec![new_key.clone()]), Kind::Check);
        }
        if !changed.moved.is_empty() {
            if let Some(undo) = undo {
                self.toast(
                    ToastLevel::Success,
                    ToastKind::Relocated {
                        apps: vec![new_key],
                    },
                    Some(ToastAction::Undo { undo }),
                );
            }
            return Ok(Ack::Relocated {
                moves: changed.moved,
            });
        }
        Ok(match undo {
            Some(undo) => Ack::Undoable { undo },
            None => Ack::Done,
        })
    }

    async fn remove_apps(self: &Arc<Self>, keys: Vec<AppKey>) -> Result<Ack, MoltError> {
        {
            let st = self.st();
            for key in &keys {
                let Some(row) = st.rows.get(key) else {
                    return Err(MoltError::UnknownApp { app: key.clone() });
                };
                // Allowed while checking, waiting or queued (the job is cancelled); refused
                // from the download on (row-states.md §5).
                if row.state.blocks_stop_tracking()
                    || row
                        .job
                        .is_some_and(|j| st.jobs.get(&j).is_some_and(|e| e.installing))
                {
                    return Err(MoltError::AppBusy { app: key.clone() });
                }
            }
        }
        let before = self.undo_apps(&keys);
        let ks = keys.clone();
        self.change_config(
            &mut move |cfg| {
                cfg.apps.retain(|a| !ks.contains(&a.key()));
                Ok(())
            },
            Vec::new(),
        )
        .await?;
        for key in &keys {
            self.activity(ActivityKind::Removed { app: key.clone() });
        }
        let undo = self.offer_undo(
            UndoAction::StopTracking { apps: keys.clone() },
            UndoData {
                apps: before,
                drop_keys: Vec::new(),
                categories: None,
                portable_root: None,
                activity: None,
            },
        );
        self.undo_toast(ToastKind::StoppedTracking { apps: keys }, undo);
        Ok(Ack::Undoable { undo })
    }

    async fn edit_category(
        self: &Arc<Self>,
        name: String,
        rename: Option<String>,
        dir: Option<String>,
    ) -> Result<Ack, MoltError> {
        let (categories, members) = {
            let st = self.st();
            let Some(cat) = find_category(&st.config, &name) else {
                return Err(MoltError::Config(ConfigError {
                    at: None,
                    problem: molt_core::config::ConfigProblem::UnknownCategory { name },
                }));
            };
            let cat_name = cat.name.clone();
            let members: Vec<AppDef> = st
                .config
                .apps
                .iter()
                .filter(|a| {
                    a.category
                        .as_deref()
                        .and_then(|c| find_category(&st.config, c))
                        .is_some_and(|c| c.name == cat_name)
                })
                .cloned()
                .collect();
            (st.config.categories.clone(), members)
        };
        if dir.is_some() {
            // Refused only if one of this category's apps is locked, naming it.
            for app in &members {
                if self.locked(&app.key()) {
                    return Err(MoltError::AppBusy { app: app.key() });
                }
            }
        }
        let member_keys: Vec<AppKey> = members.iter().map(AppDef::key).collect();
        let before_apps = self.undo_apps(&member_keys);
        let (n, r, d) = (name.clone(), rename.clone(), dir.clone());
        let changed = self
            .change_config(
                &mut move |cfg| {
                    let i = cfg
                        .categories
                        .iter()
                        .position(|c| c.name.trim().eq_ignore_ascii_case(n.trim()))
                        .ok_or_else(|| {
                            MoltError::Config(ConfigError {
                                at: None,
                                problem: molt_core::config::ConfigProblem::UnknownCategory {
                                    name: n.clone(),
                                },
                            })
                        })?;
                    let old_name = cfg.categories[i].name.clone();
                    if let Some(new_name) = &r {
                        // Matched as everywhere else, before the old name is gone.
                        let members: Vec<bool> = cfg
                            .apps
                            .iter()
                            .map(|a| {
                                a.category
                                    .as_deref()
                                    .and_then(|c| find_category(cfg, c))
                                    .is_some_and(|c| c.name == old_name)
                            })
                            .collect();
                        cfg.categories[i].name = new_name.clone();
                        for (app, member) in cfg.apps.iter_mut().zip(members) {
                            if member {
                                app.category = Some(new_name.clone());
                            }
                        }
                    }
                    if let Some(dir) = &d {
                        cfg.categories[i].dir = dir.clone();
                    }
                    Ok(())
                },
                Vec::new(),
            )
            .await?;
        let data = UndoData {
            apps: before_apps,
            drop_keys: Vec::new(),
            categories: Some(categories),
            portable_root: None,
            activity: None,
        };
        let undo = if let Some(path) = &dir {
            self.offer_undo(
                UndoAction::ChangeCategoryFolder {
                    category: rename.clone().unwrap_or(name.clone()),
                    path: path.clone(),
                    apps: changed.moved.len() as u32,
                },
                data,
            )
        } else if let Some(to) = &rename {
            self.offer_undo(
                UndoAction::RenameCategory {
                    from: name.clone(),
                    to: to.clone(),
                },
                data,
            )
        } else {
            return Ok(Ack::Done);
        };
        if !changed.moved.is_empty() {
            self.toast(
                ToastLevel::Success,
                ToastKind::Relocated {
                    apps: changed.moved.iter().map(|m| m.key.clone()).collect(),
                },
                Some(ToastAction::Undo { undo }),
            );
            return Ok(Ack::Relocated {
                moves: changed.moved,
            });
        }
        Ok(Ack::Undoable { undo })
    }

    async fn undo(self: &Arc<Self>, expect: Option<crate::job::UndoId>) -> Result<Ack, MoltError> {
        let Some((offer, data)) = self.st().undo.clone() else {
            return Err(MoltError::UndoUnavailable {
                reason: "there is nothing to undo".into(),
            });
        };
        if expect.is_some_and(|e| e != offer.id) {
            return Err(MoltError::UndoUnavailable {
                reason: "a newer action replaced it".into(),
            });
        }
        for (_, def) in &data.apps {
            if self.locked(&def.key()) {
                return Err(MoltError::UndoUnavailable {
                    reason: format!("{} is updating", def.key()),
                });
            }
        }
        if let Some(entries) = &data.activity {
            for entry in entries {
                self.store.append_activity(entry)?;
            }
        }
        let needs_config =
            !data.apps.is_empty() || data.categories.is_some() || data.portable_root.is_some();
        if needs_config {
            let d = data.clone();
            let mut edit = move |cfg: &mut Config| -> Result<(), MoltError> {
                if let Some(root) = &d.portable_root {
                    cfg.portable_root = root.clone();
                }
                if let Some(categories) = &d.categories {
                    cfg.categories = categories.clone();
                }
                let restoring: Vec<AppKey> = d.apps.iter().map(|(_, a)| a.key()).collect();
                cfg.apps
                    .retain(|a| !d.drop_keys.contains(&a.key()) && !restoring.contains(&a.key()));
                let mut sorted = d.apps.clone();
                sorted.sort_by_key(|(i, _)| *i);
                for (i, app) in sorted {
                    let at = i.min(cfg.apps.len());
                    cfg.apps.insert(at, app);
                }
                Ok(())
            };
            let rekeys: Vec<(AppKey, AppKey)> = data
                .drop_keys
                .iter()
                .filter_map(|dropped| {
                    data.apps
                        .iter()
                        .find(|(_, a)| a.key().repo == dropped.repo && a.key() != *dropped)
                        .map(|(_, a)| (dropped.clone(), a.key()))
                })
                .collect();
            self.change(Edit {
                edit: &mut edit,
                root_moves: data.portable_root.is_some(),
                rekeys,
            })
            .await
            .map_err(|e| MoltError::UndoUnavailable {
                reason: e.to_string(),
            })?;
        }
        self.st().undo = None;
        self.emit(Event::UndoChanged { undo: None });
        Ok(Ack::Done)
    }

    async fn import(
        self: &Arc<Self>,
        preview: molt_import::ImportPreview,
    ) -> Result<Ack, MoltError> {
        // The state write needs the update lock; take it before the config lock so the
        // order is the same everywhere (update lock, then config lock).
        let _share = self.lock_share().await?;
        let state = self.store.load_state()?;
        let report = std::sync::Mutex::new(None);
        let mut edit = |cfg: &mut Config| -> Result<(), MoltError> {
            let mut st = state.clone();
            let r = molt_import::apply(&preview, cfg, &mut st);
            *report
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((r, st));
            Ok(())
        };
        self.change_config(&mut edit, Vec::new()).await?;
        let (report, new_state) = report
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .ok_or(MoltError::Internal {
                detail: "the import produced no report".into(),
            })?;
        // Only what the import added: installs may have saved records since it was read.
        self.change_state(|disk| {
            for (key, record) in new_state.apps {
                if state.apps.get(&key) != Some(&record) {
                    disk.apps.insert(key, record);
                }
            }
        })?;
        self.toast(
            ToastLevel::Success,
            ToastKind::Imported {
                apps: report.apps_added,
                skipped: report.skipped,
            },
            None,
        );
        self.activity(ActivityKind::Imported {
            apps: report.apps_added,
            skipped: report.skipped,
        });
        if report.apps_added > 0 {
            self.banner(Banner::CheckSuggested {
                apps: report.apps_added,
                after_import: true,
            });
        }
        Ok(Ack::Imported { report })
    }
}
