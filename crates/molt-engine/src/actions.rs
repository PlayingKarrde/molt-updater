//! Commands that don't change the config: jobs, cancel, the installer window, the token
//! and the desktop actions. They run straight on the command loop.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use molt_core::config::{AppDef, ConfigError, ConfigProblem, effective_dir, find_category};
use molt_core::inventory::{InventoryRecord, pick_launch_file};
use molt_core::status::RowState;
use molt_core::{AppKey, AppType, MoltError};
use molt_platform::Platform;
use molt_platform::detect::{LaunchLookup, launch_lookup};
use molt_store::SecretStore;

use crate::Ack;
use crate::command::{CancelTarget, Command, Place, Selection, UpdateScope};
use crate::engine::{Bk, Inner};
use crate::event::{BannerKind, Event, ToastKind, ToastLevel, TokenStatus};
use crate::jobs::Kind;
use molt_github::ReleaseSource;

/// Files under `dir`, `depth` levels deep, relative and `/`-separated (git-updater
/// `shallowFiles`).
fn shallow_files(dir: &Path, depth: usize) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let rel = path
                .strip_prefix(base)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            // A macOS bundle is one launchable thing, not a folder to walk.
            if path.is_dir() && !rel.ends_with(".app") {
                if depth > 1 {
                    walk(base, &path, depth - 1, out);
                }
            } else {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, depth, &mut out);
    out
}

#[cfg(unix)]
fn is_exec(dir: &Path, rel: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(dir.join(rel)).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_exec(_dir: &Path, _rel: &str) -> bool {
    false
}

impl<B: Bk> Inner<B> {
    pub(crate) async fn command(self: &Arc<Self>, command: Command) -> Result<Ack, MoltError> {
        match command {
            Command::Check { apps } => self.start_jobs(apps, Kind::Check),
            Command::Update {
                apps,
                scope,
                include_held,
                dry_run,
            } => {
                // These two scopes pick by "is it installed", which a command sent right
                // after `Ready` would judge before the launch scan has said (and from a
                // stale cached row). Wait for the scan, which is shared with the one
                // already running.
                if matches!(
                    scope,
                    UpdateScope::UpdatesOnly | UpdateScope::InstallMissing
                ) {
                    let keys = match &apps {
                        Selection::All => self.st().config.apps.iter().map(AppDef::key).collect(),
                        Selection::Apps(keys) => keys.clone(),
                    };
                    self.refresh_installed(keys, None).await;
                }
                self.start_jobs(
                    apps,
                    Kind::Update {
                        scope,
                        include_held,
                        dry_run,
                    },
                )
            }
            Command::Cancel { target } => {
                self.cancel(&target);
                Ok(Ack::Done)
            }
            Command::CloseApp { key, force } => {
                if self.def_of(&key).is_none() {
                    return Err(MoltError::UnknownApp { app: key });
                }
                let me = self.clone();
                tokio::spawn(me.close_app(key, force));
                Ok(Ack::Done)
            }
            Command::StopWaiting { key } => {
                let mut st = self.st();
                let row = st
                    .rows
                    .get_mut(&key)
                    .ok_or(MoltError::UnknownApp { app: key.clone() })?;
                if let Some(w) = row.watch.take() {
                    w.token.cancel();
                }
                if matches!(row.state, RowState::WaitingInstaller { .. }) {
                    let prev = row.prev.clone();
                    row.set(prev);
                }
                self.emit_row_locked(&st, &key);
                Ok(Ack::Done)
            }
            Command::ReopenInstaller { key } => {
                let kept = self
                    .st()
                    .rows
                    .get(&key)
                    .ok_or(MoltError::UnknownApp { app: key.clone() })?
                    .kept
                    .clone();
                let Some(kept) = kept else {
                    return Err(MoltError::Internal {
                        detail: format!("{key} has no installer to reopen"),
                    });
                };
                if kept.installer {
                    self.platform.open_installer(&kept.file).await?;
                    self.start_watching(&key, None, kept);
                } else {
                    self.platform.open(&kept.file.to_string_lossy()).await?;
                }
                Ok(Ack::Done)
            }
            Command::DismissNotice { key } => {
                let mut st = self.st();
                let row = st
                    .rows
                    .get_mut(&key)
                    .ok_or(MoltError::UnknownApp { app: key.clone() })?;
                row.notice = None;
                self.emit_row_locked(&st, &key);
                Ok(Ack::Done)
            }
            Command::SetToken { token } => self.set_token(token).await,
            Command::LaunchApp { key } => {
                let target = self.launch_target(&key).await?;
                self.platform.launch(&target).await?;
                Ok(Ack::Done)
            }
            Command::OpenFolder { key } => {
                let def = self
                    .def_of(&key)
                    .ok_or(MoltError::UnknownApp { app: key.clone() })?;
                let dir = match def.app_type {
                    AppType::Portable => effective_dir(&self.st().config, &def),
                    AppType::Installer => self
                        .installed_record(&key)
                        .await
                        .and_then(|r| r.location.filter(|l| !l.is_empty())),
                };
                let dir = dir.ok_or(MoltError::PortableFolderUnset)?;
                self.platform.open(&dir).await?;
                Ok(Ack::Done)
            }
            Command::OpenReleasePage { key } => {
                let def = self
                    .def_of(&key)
                    .ok_or(MoltError::UnknownApp { app: key.clone() })?;
                let url = self
                    .st()
                    .rows
                    .get(&key)
                    .and_then(|r| r.latest.as_ref().and_then(|l| l.html_url.clone()))
                    .unwrap_or_else(|| format!("https://github.com/{}/releases", def.repo_ref()));
                self.platform.open(&url).await?;
                Ok(Ack::Done)
            }
            Command::OpenLog => {
                let dir = self.store.paths().logs_dir();
                let _ = std::fs::create_dir_all(&dir);
                self.platform.open(&dir.to_string_lossy()).await?;
                Ok(Ack::Done)
            }
            Command::OpenPlace { place } => {
                let paths = self.store.paths();
                let target = match place {
                    Place::PortableRoot => self
                        .st()
                        .config
                        .portable_root
                        .clone()
                        .ok_or(MoltError::PortableFolderUnset)?,
                    Place::Category(name) => find_category(&self.st().config, &name)
                        .map(|c| c.dir.clone())
                        .ok_or(MoltError::Config(ConfigError {
                            at: None,
                            problem: ConfigProblem::UnknownCategory { name },
                        }))?,
                    Place::ConfigFile => paths.config_file.to_string_lossy().into_owned(),
                    Place::ConfigFolder => paths.config_dir.to_string_lossy().into_owned(),
                    Place::DataFolder => paths.data_dir.to_string_lossy().into_owned(),
                };
                self.platform.open(&target).await?;
                Ok(Ack::Done)
            }
            Command::SelfUpdate => Err(MoltError::SelfUpdate {
                detail:
                    "this Molt can't apply its own update yet; download it from the release page"
                        .into(),
            }),
            Command::Shutdown => Ok(Ack::Done),
            other => self.config_command(other).await,
        }
    }

    fn cancel(&self, target: &CancelTarget) {
        let st = self.st();
        for entry in st.jobs.values() {
            let hit = match target {
                CancelTarget::All => true,
                CancelTarget::Job(id) => entry.info.id == *id,
                CancelTarget::Batch(b) => entry.info.batch == Some(*b),
                CancelTarget::App(key) => entry.info.app.as_ref() == Some(key),
            };
            // Past the point of no return an install finishes (row-states.md §6).
            if hit && !entry.installing {
                entry.cancel.cancel();
            }
        }
    }

    async fn set_token(&self, token: Option<molt_github::GithubToken>) -> Result<Ack, MoltError> {
        match token {
            Some(token) => {
                // Test it first: a token GitHub refuses is never saved.
                let quota = {
                    let _permit = self.sched.net.acquire().await;
                    self.releases.quota(Some(&token)).await?
                };
                self.secrets.set_token(token.expose())?;
                self.releases.set_token(Some(token));
                self.st().token = TokenStatus::Saved;
                self.st().quota = Some(quota);
                self.emit(Event::TokenChanged {
                    status: TokenStatus::Saved,
                });
                self.emit(Event::Quota { quota });
                self.clear_banner(BannerKind::BadToken);
                // A pause for the anonymous quota is over: the token has its own.
                if self.sched.gate.end() {
                    self.emit(Event::RateLimitResumed);
                    self.clear_banner(BannerKind::RateLimited);
                }
                self.toast(ToastLevel::Success, ToastKind::TokenSaved { quota }, None);
            }
            None => {
                self.secrets.clear_token()?;
                self.releases.set_token(None);
                let status = self.no_saved_token(TokenStatus::None);
                self.st().token = status;
                self.emit(Event::TokenChanged { status });
                self.clear_banner(BannerKind::BadToken);
            }
        }
        Ok(Ack::Done)
    }

    async fn installed_record(&self, key: &AppKey) -> Option<InventoryRecord> {
        let def = self.def_of(key)?;
        let needle = def.detect_name().to_owned();
        let records = self.platform.probe_installed(&needle).await.ok()?;
        molt_core::inventory::best_match(&records, &needle, self.os()).cloned()
    }

    /// git-updater `app:launch`: a managed portable copy from its manifest, else the OS's
    /// record of the app.
    async fn launch_target(&self, key: &AppKey) -> Result<PathBuf, MoltError> {
        let def = self
            .def_of(key)
            .ok_or(MoltError::UnknownApp { app: key.clone() })?;
        let os = self.os();
        let not_found = || MoltError::Io {
            op: "find the program to open".into(),
            path: def.repo.clone(),
            detail: format!(
                "couldn't find {}'s program to open; try Open folder",
                def.repo
            ),
        };
        let (config, record) = {
            let st = self.st();
            (st.config.clone(), st.state.apps.get(key).cloned())
        };
        if def.app_type == AppType::Portable
            && let Some(dir) = effective_dir(&config, &def)
            && self.dir_has_files(&dir)
        {
            let dir = PathBuf::from(dir);
            let files = match record.map(|r| r.files) {
                Some(f) if !f.is_empty() => f,
                _ => shallow_files(&dir, 3),
            };
            let exec = |rel: &str| is_exec(&dir, rel);
            let rel = pick_launch_file(&files, &def.repo, os, Some(&exec)).ok_or_else(not_found)?;
            let abs = dir.join(rel);
            return if abs.exists() {
                Ok(abs)
            } else {
                Err(not_found())
            };
        }
        let needle = def.detect_name().to_owned();
        let records = self.platform.probe_installed(&needle).await?;
        let target = match launch_lookup(&records, &needle, os) {
            LaunchLookup::NotInstalled => None,
            LaunchLookup::Known(t) => Some(t),
            LaunchLookup::NeedsLookup(record) => self.platform.launch_target_for(record).await?,
        }
        .ok_or_else(not_found)?;
        if let Some(path) = target.path.filter(|p| Path::new(p).exists()) {
            return Ok(PathBuf::from(path));
        }
        if let Some(location) = target.location.filter(|l| Path::new(l).exists()) {
            let location = PathBuf::from(location);
            let files = shallow_files(&location, 2);
            if let Some(rel) = pick_launch_file(&files, &def.repo, os, None) {
                return Ok(location.join(rel));
            }
        }
        Err(not_found())
    }
}
