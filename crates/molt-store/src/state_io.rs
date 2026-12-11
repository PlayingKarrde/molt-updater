//! `state.json`, `check-cache.json`, `activity.jsonl` and `window-state.json`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use molt_core::activity::{ACTIVITY_KEPT, ActivityEntry};
use molt_core::config::{ConfigError, ConfigProblem};
use molt_core::ids::AppKey;
use molt_core::state::{CheckCache, InstalledRecord, STATE_SCHEMA_VERSION, StateFile};
use molt_core::{Extra, MoltError};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::fsutil::{atomic_write, io_err, now_millis, read_optional, stamp};
use crate::{Store, WindowState};

fn to_json<T: Serialize>(what: &str, value: &T) -> Result<Vec<u8>, MoltError> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|e| MoltError::Internal {
        detail: format!("serializing {what}: {e}"),
    })?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Moves a file we can't use aside as `<stem>.corrupt-<stamp>.<ext>` (never over an
/// earlier one) so the user can still look at it.
fn move_aside(path: &Path) -> Option<std::path::PathBuf> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) => (stem.to_string(), format!(".{ext}")),
        None => (name, String::new()),
    };
    let mut millis = now_millis();
    let target = loop {
        let candidate = path.with_file_name(format!("{stem}.corrupt-{}{ext}", stamp(millis)));
        if !candidate.exists() {
            break candidate;
        }
        millis += 1;
    };
    fs::rename(path, &target).ok().map(|()| target)
}

/// `state.json` with its `apps` entries still raw, so one entry that can't be read (a key
/// that isn't `owner/repo#type`, a record of the wrong shape) is dropped on its own
/// instead of costing the user every other app's installed version (D8-F19).
#[derive(Deserialize)]
struct RawState {
    version: u32,
    #[serde(default)]
    apps: std::collections::BTreeMap<String, Value>,
    #[serde(flatten)]
    extra: Extra,
}

impl RawState {
    fn into_state(self, path: &Path) -> StateFile {
        let mut apps = std::collections::BTreeMap::new();
        for (key, record) in self.apps {
            let parsed = key
                .parse::<AppKey>()
                .map_err(|e| e.to_string())
                .and_then(|k| {
                    serde_json::from_value::<InstalledRecord>(record)
                        .map(|r| (k, r))
                        .map_err(|e| e.to_string())
                });
            match parsed {
                Ok((key, record)) => {
                    apps.insert(key, record);
                }
                Err(problem) => tracing::warn!(
                    "dropping the entry \"{key}\" of {} ({problem}); the other apps are kept",
                    path.display()
                ),
            }
        }
        StateFile {
            version: self.version,
            apps,
            extra: self.extra,
        }
    }
}

impl Store {
    /// A corrupt state file is moved aside and an empty one returned (git-updater starts
    /// fresh too), with the problem logged. A state file from a newer Molt is refused
    /// (`Config { NewerVersion }`, at `state.json`) and left alone. A readable file with
    /// one bad `apps` entry keeps every other entry; only that one is dropped, with a
    /// warning (D8-F19).
    pub fn load_state(&self) -> Result<StateFile, MoltError> {
        let path = self.paths.state_file();
        let Some(bytes) = read_optional(&path)? else {
            return Ok(StateFile::default());
        };
        let parsed = std::str::from_utf8(&bytes)
            .map_err(|e| e.to_string())
            .and_then(|text| serde_json::from_str::<RawState>(text).map_err(|e| e.to_string()));
        match parsed {
            Ok(raw) if raw.version > STATE_SCHEMA_VERSION => Err(MoltError::Config(ConfigError {
                at: Some("state.json".into()),
                problem: ConfigProblem::NewerVersion {
                    found: raw.version,
                    supported: STATE_SCHEMA_VERSION,
                },
            })),
            Ok(raw) => Ok(raw.into_state(&path)),
            Err(problem) => {
                let kept = move_aside(&path);
                tracing::warn!(
                    "state file {} is unreadable ({problem}); starting empty{}",
                    path.display(),
                    kept.map(|k| format!(", the old file is now {}", k.display()))
                        .unwrap_or_default()
                );
                Ok(StateFile::default())
            }
        }
    }

    pub fn save_state(&self, state: &StateFile) -> Result<(), MoltError> {
        atomic_write(&self.paths.state_file(), &to_json("the state", state)?)
    }

    /// The last-check cache. Not authoritative, so a file that can't be read as one is
    /// logged and treated as empty; the next check rewrites it.
    pub fn load_check_cache(&self) -> Result<CheckCache, MoltError> {
        let path = self.paths.check_cache_file();
        let Some(bytes) = read_optional(&path)? else {
            return Ok(CheckCache::default());
        };
        match serde_json::from_slice(&bytes) {
            Ok(cache) => Ok(cache),
            Err(e) => {
                tracing::warn!(
                    "check cache {} is unreadable ({e}); starting empty",
                    path.display()
                );
                Ok(CheckCache::default())
            }
        }
    }

    pub fn save_check_cache(&self, cache: &CheckCache) -> Result<(), MoltError> {
        atomic_write(
            &self.paths.check_cache_file(),
            &to_json("the check cache", cache)?,
        )
    }

    /// Append one entry; the log is trimmed to `molt_core::activity::ACTIVITY_KEPT`.
    ///
    /// One JSON object per line. While the log has room this is a single append; once it
    /// is full the oldest lines are dropped and the file is rewritten atomically.
    /// The GUI and CLI may both append; two appends at once are both kept, but a trim that
    /// races an append can lose that one entry.
    pub fn append_activity(&self, entry: &ActivityEntry) -> Result<(), MoltError> {
        let path = self.paths.activity_file();
        let mut line = serde_json::to_string(entry).map_err(|e| MoltError::Internal {
            detail: format!("serializing an activity entry: {e}"),
        })?;
        line.push('\n');
        let existing = read_optional(&path)?.unwrap_or_default();
        let lines = existing
            .split(|b| *b == b'\n')
            .filter(|l| !l.iter().all(u8::is_ascii_whitespace))
            .count();
        if lines < ACTIVITY_KEPT {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir).map_err(io_err("create folder", dir))?;
            }
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(io_err("open the activity log", &path))?;
            // One write, so a concurrent append can't land between the pieces. A log whose
            // last line was cut short gets a newline first.
            let mut buf = Vec::with_capacity(line.len() + 1);
            if existing.last().is_some_and(|b| *b != b'\n') {
                buf.push(b'\n');
            }
            buf.extend_from_slice(line.as_bytes());
            return file
                .write_all(&buf)
                .map_err(io_err("append to the activity log", &path));
        }
        let mut kept: Vec<&[u8]> = existing
            .split(|b| *b == b'\n')
            .filter(|l| !l.iter().all(u8::is_ascii_whitespace))
            .collect();
        kept.push(line.trim_end().as_bytes());
        let mut out = Vec::new();
        for l in &kept[kept.len() - ACTIVITY_KEPT..] {
            out.extend_from_slice(l);
            out.push(b'\n');
        }
        atomic_write(&path, &out)
    }

    /// Newest last. Lines that don't parse (a torn write, a hand edit) are skipped.
    pub fn load_activity(&self) -> Result<Vec<ActivityEntry>, MoltError> {
        let path = self.paths.activity_file();
        let Some(bytes) = read_optional(&path)? else {
            return Ok(Vec::new());
        };
        let mut entries: Vec<ActivityEntry> = bytes
            .split(|b| *b == b'\n')
            .filter(|l| !l.iter().all(u8::is_ascii_whitespace))
            .filter_map(|l| match serde_json::from_slice(l) {
                Ok(entry) => Some(entry),
                Err(e) => {
                    tracing::warn!("skipping an unreadable line in {}: {e}", path.display());
                    None
                }
            })
            .collect();
        let excess = entries.len().saturating_sub(ACTIVITY_KEPT);
        entries.drain(..excess);
        Ok(entries)
    }

    /// The saved window, or `None` for a first run or a file that can't be read. A saved
    /// size of zero is dropped (git-updater: no usable size means no saved window); the
    /// rest is kept. Whether the position is still on a connected display is for the GUI.
    pub fn load_window_state(&self) -> Option<WindowState> {
        let bytes = fs::read(self.paths.window_state_file()).ok()?;
        let mut state: WindowState = serde_json::from_slice(&bytes).ok()?;
        if state.width == Some(0) || state.height == Some(0) {
            state.width = None;
            state.height = None;
        }
        Some(state)
    }

    pub fn save_window_state(&self, state: &WindowState) -> Result<(), MoltError> {
        atomic_write(
            &self.paths.window_state_file(),
            &to_json("the window state", state)?,
        )
    }
}
