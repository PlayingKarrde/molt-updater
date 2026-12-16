//! Rows: what the engine keeps per app beyond the config, and how a row's result state is
//! derived (row-states.md §2.3, §7.1).

use std::path::PathBuf;

use molt_core::config::AppDef;
use molt_core::error::WindowReason;
use molt_core::state::{CheckCache, LatestRelease};
use molt_core::status::{AppSnapshot, InstalledInfo, Notice, Operation, RowFlags, RowState};
use molt_core::version::{cmp_version, is_numeric_tag, norm_tag};
use molt_core::{AppKey, Timestamp};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::engine::St;
use crate::job::JobId;

/// The key in `check-cache.json` under which Molt keeps each row's last result state.
/// `CheckCacheEntry` has room for the release only; the state rides in the cache's
/// `extra` so launch can show failures and results as they were (PLAN §5.3, P7).
pub(crate) const ROWS_KEY: &str = "moltRows";

/// A downloaded installer (or disk image) Molt opened in its own window and kept, so
/// "Open installer again" can reopen it.
#[derive(Debug, Clone)]
pub(crate) struct Kept {
    pub file: PathBuf,
    pub why: WindowReason,
    /// Installer window (`open_installer`) rather than a disk image (`open`).
    pub installer: bool,
    /// The version installed before, so the watcher can see it change.
    pub before: Option<String>,
}

/// A running installer watcher.
#[derive(Debug)]
pub(crate) struct Watch {
    pub id: u64,
    pub token: CancellationToken,
}

#[derive(Debug)]
pub(crate) struct Row {
    pub state: RowState,
    /// The previous result: where a cancel or "Stop waiting" returns to.
    pub prev: RowState,
    pub stale: bool,
    pub installed: Option<InstalledInfo>,
    pub latest: Option<LatestRelease>,
    pub asset: Option<String>,
    pub releases_behind: Option<u32>,
    pub checked_at: Option<Timestamp>,
    pub notice: Option<Notice>,
    pub job: Option<JobId>,
    /// The last update-type operation, for Close & retry.
    pub last_op: Option<Operation>,
    pub kept: Option<Kept>,
    /// The installer watcher, while one runs (`waiting-installer`).
    pub watch: Option<Watch>,
}

impl Row {
    pub fn new(state: RowState) -> Self {
        Row {
            prev: state.clone(),
            state,
            stale: false,
            installed: None,
            latest: None,
            asset: None,
            releases_behind: None,
            checked_at: None,
            notice: None,
            job: None,
            last_op: None,
            kept: None,
            watch: None,
        }
    }

    /// Move to `next`. A state no job owns becomes the new previous result.
    pub fn set(&mut self, next: RowState) {
        if !next.is_working() {
            self.prev = next.clone();
        }
        self.state = next;
    }

    pub fn present(&self) -> bool {
        self.installed.is_some()
    }
}

/// The row as the UI sees it.
pub(crate) fn snapshot(st: &St, key: &AppKey) -> Option<AppSnapshot> {
    let def = st.config.apps.iter().find(|a| a.key() == *key)?;
    let row = st.rows.get(key)?;
    Some(AppSnapshot {
        key: def.key(),
        state: row.state.clone(),
        flags: RowFlags {
            beta: def.prerelease,
            paused: def.paused,
            stale: row.stale,
            locked: row.state.locks_install_fields(),
        },
        installed: row.installed.clone(),
        latest: row.latest.clone(),
        releases_behind: row.releases_behind,
        asset: row.asset.clone(),
        skip_version: def.skip_version.clone(),
        checked_at: row.checked_at,
        notice: row.notice.clone(),
    })
}

/// Whether `latest` is newer than what is installed (git-updater `handleRepo`'s `isNew`
/// without the folder rule): newer by version, not installed at all, or (non-numeric tags)
/// a different tag from the one Molt installed.
pub(crate) fn is_newer(latest: &str, installed: Option<&str>, record_tag: Option<&str>) -> bool {
    let baseline = installed.or(record_tag).unwrap_or("");
    let tracked = installed.is_some() || record_tag.is_some();
    let mut new = cmp_version(latest, baseline).is_gt() || !tracked;
    if !new
        && !norm_tag(latest).starts_with(|c: char| c.is_ascii_digit())
        && record_tag.is_some_and(|t| norm_tag(latest) != norm_tag(t))
    {
        new = true;
    }
    new
}

/// The app skips this release: it compares at or below the skipped tag (tag identity for
/// non-numeric tags).
pub(crate) fn is_skipped(def: &AppDef, latest: &str) -> bool {
    let Some(skip) = def.skip_version.as_deref().filter(|s| !s.is_empty()) else {
        return false;
    };
    if is_numeric_tag(latest) && is_numeric_tag(skip) {
        cmp_version(latest, skip).is_le()
    } else {
        norm_tag(latest) == norm_tag(skip)
    }
}

/// A found release that is newer than the skip ends it (row-states.md §7.2).
pub(crate) fn skip_is_over(def: &AppDef, latest: &str) -> bool {
    def.skip_version
        .as_deref()
        .is_some_and(|s| !s.is_empty() && !is_skipped(def, latest))
}

/// The result state for an app whose latest release is known (§2.3).
pub(crate) fn result_state(def: &AppDef, present: bool, newer: bool, latest: &str) -> RowState {
    if !present {
        return RowState::AvailableToInstall;
    }
    if !newer {
        RowState::Current
    } else if is_skipped(def, latest) {
        RowState::Skipped
    } else if def.paused {
        RowState::Paused
    } else {
        RowState::UpdateAvailable
    }
}

/// Result states whose meaning depends on `present` or on skip/pause, and so are
/// recomputed when those change.
pub(crate) fn is_derived(state: &RowState) -> bool {
    matches!(
        state,
        RowState::Current
            | RowState::UpdateAvailable
            | RowState::AvailableToInstall
            | RowState::Skipped
            | RowState::Paused
            | RowState::NotChecked
            | RowState::NotInstalled
            | RowState::Loading
    )
}

/// Recompute a derived state from what the row knows now.
pub(crate) fn rederive(def: &AppDef, row: &Row, record_tag: Option<&str>) -> RowState {
    let present = row.present();
    match &row.latest {
        Some(latest) if row.checked_at.is_some() => {
            let installed = row.installed.as_ref().and_then(|i| i.version.as_deref());
            let newer = is_newer(&latest.tag, installed, record_tag);
            result_state(def, present, newer, &latest.tag)
        }
        _ if present => RowState::NotChecked,
        _ => RowState::NotInstalled,
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedRow {
    state: RowState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    installed: Option<InstalledInfo>,
}

/// The cache to write: releases per app, plus each row's last result.
pub(crate) fn cache_with_rows(st: &St) -> CheckCache {
    let mut cache = st.cache.clone();
    let mut rows = serde_json::Map::new();
    for (key, entry) in &st.rows {
        if !cache.apps.contains_key(key) {
            continue;
        }
        // Working states never persist; `updated`/`installed` last for the session.
        let state = match &entry.prev {
            RowState::Updated | RowState::Installed => RowState::Current,
            s if s.is_persistable() => s.clone(),
            _ => continue,
        };
        let persisted = PersistedRow {
            state,
            installed: entry.installed.clone(),
        };
        if let Ok(value) = serde_json::to_value(persisted) {
            rows.insert(key.to_string(), value);
        }
    }
    cache
        .extra
        .insert(ROWS_KEY.into(), serde_json::Value::Object(rows));
    cache
}

/// The row a launch shows for `def` before the inventory scan (§7.1): the cached result
/// marked `stale`, or `loading`.
pub(crate) fn launch_row(st: &St, def: &AppDef) -> Row {
    let key = def.key();
    let mut row = Row::new(RowState::Loading);
    if let Some(entry) = st.cache.apps.get(&key) {
        row.latest = Some(entry.latest.clone());
        row.asset = entry.asset.clone();
        row.checked_at = Some(entry.checked_at);
        let persisted = st
            .cache
            .extra
            .get(ROWS_KEY)
            .and_then(|m| m.get(key.to_string()))
            .and_then(|v| serde_json::from_value::<PersistedRow>(v.clone()).ok());
        if let Some(p) = persisted
            && !p.state.is_working()
            && !matches!(p.state, RowState::Loading)
        {
            row.installed = p.installed;
            row.set(p.state);
            row.stale = true;
        }
    }
    if let Some(err) = st.journal_blocked.get(&key) {
        row.set(RowState::Failed { error: err.clone() });
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use molt_core::{AppType, RepoRef};

    fn def() -> AppDef {
        AppDef::new(RepoRef::new("o", "r"), AppType::Portable)
    }

    #[test]
    fn newer_follows_handle_repo() {
        assert!(is_newer("v1.2.0", Some("1.1.0"), None));
        assert!(!is_newer("v1.2.0", Some("1.2.0"), None));
        // Not installed at all: an update (install).
        assert!(is_newer("v1.0.0", None, None));
        // Non-numeric tags fall back to tag identity.
        assert!(is_newer("nightly-b", None, Some("nightly-a")));
        assert!(!is_newer("nightly-a", None, Some("nightly-a")));
    }

    #[test]
    fn skip_hides_up_to_and_including_the_tag() {
        let mut d = def();
        d.skip_version = Some("v17.0.0".into());
        assert!(is_skipped(&d, "v17.0.0"));
        assert!(is_skipped(&d, "16.9"));
        assert!(!is_skipped(&d, "v17.0.1"));
        assert!(skip_is_over(&d, "v17.0.1"));
        assert_eq!(result_state(&d, true, true, "v17.0.0"), RowState::Skipped);
        d.paused = true;
        assert_eq!(result_state(&d, true, true, "v18"), RowState::Paused);
        assert_eq!(
            result_state(&d, false, true, "v18"),
            RowState::AvailableToInstall
        );
    }
}
