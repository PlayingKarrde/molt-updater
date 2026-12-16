//! Queries: read-only answers. Each runs on its own task and is dropped when its caller
//! stops waiting.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use molt_core::assets::{asset_choices, pick_asset};
use molt_core::config::{AppDef, Config, default_portable_dir};
use molt_core::release::ReleaseQuery;
use molt_core::{AppKey, AppType, MoltError, RepoRef};
use molt_github::ReleaseSource;
use molt_platform::{InventoryScope, Platform};

use crate::Reply;
use crate::command::{
    AssetSummary, CatalogListing, EngineSnapshot, Query, ReleaseNotes, TypeOffer, ValidatePreview,
};
use crate::engine::{Bk, Inner};
use crate::jobs::latest_of;

impl<B: Bk> Inner<B> {
    pub(crate) async fn query(self: &Arc<Self>, query: Query) -> Result<Reply, MoltError> {
        match query {
            Query::Snapshot => Ok(Reply::Snapshot(Box::new(self.snapshot()))),
            Query::Validate { repo, query } => self.validate_repo(repo, query).await,
            Query::AssetChoices { key } => {
                let def = self
                    .def_of(&key)
                    .ok_or(MoltError::UnknownApp { app: key.clone() })?;
                let release = self.release_for(&def).await?;
                let flavor = self
                    .st()
                    .rows
                    .get(&key)
                    .and_then(|r| r.installed.as_ref().and_then(|i| i.flavor));
                Ok(Reply::AssetChoices(Box::new(asset_choices(
                    &def,
                    &release.tag,
                    &release.assets,
                    self.platform.host(),
                    flavor,
                ))))
            }
            Query::ScanInstalled => {
                let records = self.platform.installed_apps(InventoryScope::Full).await?;
                let tracked: BTreeSet<RepoRef> =
                    self.st().config.apps.iter().map(AppDef::repo_ref).collect();
                Ok(Reply::Scan(molt_catalog::match_installed(
                    &records,
                    &tracked,
                    self.os(),
                )))
            }
            Query::Catalog => {
                let os = self.os();
                let tracked: BTreeSet<RepoRef> =
                    self.st().config.apps.iter().map(AppDef::repo_ref).collect();
                Ok(Reply::Catalog(
                    molt_catalog::entries()
                        .iter()
                        .filter(|e| molt_catalog::on_platform(e, os))
                        .map(|e| CatalogListing {
                            name: e.name.clone(),
                            repo: e.repo.clone(),
                            tracked: tracked.contains(&e.repo),
                        })
                        .collect(),
                ))
            }
            Query::FindImportSources => {
                let env: BTreeMap<String, String> = std::env::vars().collect();
                Ok(Reply::ImportSources(molt_import::find_sources(&env)))
            }
            Query::ImportPreview { source } => {
                let config = self.st().config.clone();
                let preview = tokio::task::spawn_blocking(move || {
                    molt_import::read_source(&source).map(|raw| molt_import::map(&raw, &config))
                })
                .await
                .map_err(|e| MoltError::Internal {
                    detail: e.to_string(),
                })??;
                Ok(Reply::ImportPreview(Box::new(preview)))
            }
            Query::Quota { candidate } => {
                let quota = {
                    let _permit = self.sched.net.acquire().await;
                    self.releases.quota(candidate.as_ref()).await?
                };
                if candidate.is_none() {
                    self.st().quota = Some(quota);
                }
                Ok(Reply::Quota(quota))
            }
            Query::Activity { app, limit } => {
                let store = self.store.clone();
                let mut entries = tokio::task::spawn_blocking(move || store.load_activity())
                    .await
                    .map_err(|e| MoltError::Internal {
                        detail: e.to_string(),
                    })??;
                if let Some(app) = app {
                    entries.retain(|e| activity_mentions(&e.kind, &app));
                }
                // Newest first, `limit` of them.
                entries.reverse();
                if limit > 0 {
                    entries.truncate(limit);
                }
                Ok(Reply::Activity(entries))
            }
            Query::SelfUpdateCheck => Ok(Reply::SelfUpdate(self.self_update_info().await?)),
            Query::ReleaseNotesSince { key } => {
                let def = self
                    .def_of(&key)
                    .ok_or(MoltError::UnknownApp { app: key.clone() })?;
                let installed = {
                    let st = self.st();
                    st.state
                        .apps
                        .get(&key)
                        .map(|r| r.tag.clone())
                        .or_else(|| {
                            st.rows
                                .get(&key)
                                .and_then(|r| r.installed.as_ref().and_then(|i| i.version.clone()))
                        })
                        .unwrap_or_default()
                };
                let query = ReleaseQuery {
                    prerelease: def.prerelease,
                    tag_prefix: def.tag_prefix.clone(),
                };
                let releases = {
                    let _permit = self.sched.net.acquire().await;
                    self.releases
                        .releases_since(&def.repo_ref(), &query, &installed)
                        .await
                };
                self.note_quota();
                Ok(Reply::ReleaseNotes(
                    releases?
                        .iter()
                        .map(|r| ReleaseNotes {
                            release: latest_of(r),
                        })
                        .collect(),
                ))
            }
            Query::PortableRootImpact { root } => {
                let old = self.st().config.clone();
                let mut new = old.clone();
                new.portable_root = root.filter(|r| !r.is_empty());
                let mut moves = crate::config_ops::root_moves(&old, &new);
                moves.retain(|m| self.dir_has_files(&m.from));
                Ok(Reply::PortableRootImpact(moves))
            }
            Query::QuitImpact => Ok(Reply::QuitImpact(self.quit_impact())),
        }
    }

    fn snapshot(&self) -> EngineSnapshot {
        let st = self.st();
        let apps = st
            .config
            .apps
            .iter()
            .filter_map(|a| crate::rows::snapshot(&st, &a.key()))
            .collect();
        EngineSnapshot {
            config: st.config.clone(),
            config_error: st.config_error.clone(),
            apps,
            jobs: st.jobs.values().map(|j| j.info.clone()).collect(),
            quota: st.quota,
            banners: st.banners.clone(),
            token: st.token,
            undo: st.undo.as_ref().map(|(offer, _)| offer.clone()),
        }
    }

    async fn release_for(&self, def: &AppDef) -> Result<molt_core::release::Release, MoltError> {
        let query = ReleaseQuery {
            prerelease: def.prerelease,
            tag_prefix: def.tag_prefix.clone(),
        };
        let release = {
            let _permit = self.sched.net.acquire().await;
            self.releases.latest_release(&def.repo_ref(), &query).await
        };
        self.note_quota();
        release
    }

    /// The Add sheet's preview: the latest release and what each type would download.
    async fn validate_repo(&self, repo: RepoRef, query: ReleaseQuery) -> Result<Reply, MoltError> {
        let release = {
            let _permit = self.sched.net.acquire().await;
            self.releases.latest_release(&repo, &query).await
        };
        self.note_quota();
        let release = release?;
        let host = self.platform.host();
        let offer = |t: AppType| match pick_asset(&release.assets, t, host, None) {
            Ok(a) => TypeOffer::Asset {
                name: a.name.clone(),
                size: a.size,
            },
            Err(MoltError::ChooseAsset { available, .. }) => TypeOffer::NeedsChoice {
                candidates: available.len() as u32,
            },
            Err(_) => TypeOffer::NotPublished,
        };
        let config: Config = self.st().config.clone();
        let tracked_as = config
            .apps
            .iter()
            .filter(|a| a.repo_ref() == repo)
            .map(|a| a.app_type)
            .collect();
        let probe = AppDef::new(repo.clone(), AppType::Portable);
        Ok(Reply::Validate(Box::new(ValidatePreview {
            latest: latest_of(&release),
            assets: release
                .assets
                .iter()
                .map(|a| AssetSummary {
                    name: a.name.clone(),
                    size: a.size,
                })
                .collect(),
            portable: offer(AppType::Portable),
            installer: offer(AppType::Installer),
            tracked_as,
            default_dir: default_portable_dir(&config, &probe),
            repo,
        })))
    }
}

fn activity_mentions(kind: &molt_core::activity::ActivityKind, app: &AppKey) -> bool {
    use molt_core::activity::ActivityKind as K;
    match kind {
        K::Job { result, .. } => result.key == *app,
        K::Retyped { from, to, .. } => from == app || to == app,
        K::Relocated { moves } => moves.iter().any(|m| m.key == *app),
        K::Added { app: a } | K::Removed { app: a } => a == app,
        K::Imported { .. } | K::SelfUpdate { .. } | K::RunStopped { .. } => false,
    }
}
