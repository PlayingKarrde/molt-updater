//! The on-disk journal: one small JSON file per operation in flight, in Molt's data dir.
//!
//! Every write is [`FsOps::write_atomic`], so a journal is always a complete record of one
//! phase or another. A journal that exists means an operation may be unfinished; removing
//! it is the last step of every operation and of every recovery.

use std::io;
use std::path::{Path, PathBuf};

use molt_core::{AppKey, MoltError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::fs::{FsOps, atomic_tmp_path};

/// Bumped if a field's meaning changes. A journal of any other version is refused rather
/// than guessed at ([`Read::Unsupported`]): it is never cleared, and nothing it might name
/// is pruned.
pub const JOURNAL_VERSION: u32 = 1;

/// File name prefix of a portable swap's journal (`swap-<hash>.json`).
pub const SWAP_PREFIX: &str = "swap-";
/// File name of the relocation journal (relocations are serialised by the config save).
pub const RELOCATE_FILE: &str = "relocate.json";

/// Where a portable swap stands. Each phase is written *before* the steps it covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SwapPhase {
    /// Staging: the stage folder is being created and filled (extraction, carry-over). The
    /// target has not been touched.
    Prepare,
    /// The stage is complete; the target may be parked and the payload may be in its place.
    /// Not yet verified or committed: recovery rolls back to the old version.
    Swap,
    /// The new version is in place and accepted; only cleanup remains. Recovery rolls
    /// forward.
    Commit,
}

/// The journal of one portable swap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwapRecord {
    pub version: u32,
    pub phase: SwapPhase,
    /// The app folder.
    pub target: PathBuf,
    /// Where the old version is parked (`<target>.molt-old`).
    pub parked: PathBuf,
    /// The stage folder beside the target, removed at the end.
    pub stage: PathBuf,
    /// The folder inside the stage that becomes the target (after flattening). Set from
    /// [`SwapPhase::Swap`] on.
    pub payload: Option<PathBuf>,
    /// Whether the target existed when the swap phase began.
    pub had_old: bool,
}

/// Where a relocation stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RelocPhase {
    /// Folders are moving. The config has not been saved: recovery puts them back.
    Applying,
    /// Every folder moved; the engine is saving the config. Recovery asks which config
    /// landed.
    Applied,
    /// The config save failed and the moves are being put back.
    Undoing,
    /// The config is saved; cross-volume originals are being deleted. Recovery rolls
    /// forward.
    Committing,
}

/// What happened to one folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MoveState {
    /// Written before the rename or copy starts.
    Moving,
    Renamed,
    /// Copied across volumes; the original is still there until commit.
    Copied,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveEntry {
    pub key: AppKey,
    pub from: PathBuf,
    pub to: PathBuf,
    /// Something was at `to` when the move started (an empty folder that couldn't be
    /// removed, or one whose listing failed). It is not ours, so undo never deletes it.
    pub to_existed: bool,
    pub state: MoveState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelocRecord {
    pub version: u32,
    pub phase: RelocPhase,
    pub moves: Vec<MoveEntry>,
}

/// The journal file of a swap of `target`: a stable 64-bit FNV-1a hash of the path, so
/// swaps of different folders never share a journal.
pub fn swap_journal_path(journal_dir: &Path, target: &Path) -> PathBuf {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in target.as_os_str().as_encoded_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    journal_dir.join(format!("{SWAP_PREFIX}{h:016x}.json"))
}

pub fn relocate_journal_path(journal_dir: &Path) -> PathBuf {
    journal_dir.join(RELOCATE_FILE)
}

/// What [`read`] found.
#[derive(Debug)]
pub enum Read<T> {
    Missing,
    Found(T),
    /// Valid JSON with a `version` this Molt doesn't read, almost always a journal written
    /// by a newer Molt. Its other fields may mean anything, so it is neither recovered from
    /// nor deleted (D9; R2 F4): the folders it names might be the only copy of an app.
    Unsupported(u32),
    /// Unreadable, or not a journal at all.
    Corrupt(String),
}

/// Just the `version` of a journal, read before the rest so that a newer Molt's record,
/// whose other fields may have changed, is told apart from a damaged one.
#[derive(Deserialize)]
struct VersionOnly {
    version: u32,
}

pub fn read<F: FsOps, T: DeserializeOwned + HasVersion>(fs: &F, path: &Path) -> Read<T> {
    let bytes = match fs.read_file(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Read::Missing,
        Err(e) => return Read::Corrupt(e.to_string()),
    };
    match serde_json::from_slice::<VersionOnly>(&bytes) {
        Ok(v) if v.version != JOURNAL_VERSION => return Read::Unsupported(v.version),
        Ok(_) => {}
        Err(e) => return Read::Corrupt(e.to_string()),
    }
    match serde_json::from_slice::<T>(&bytes) {
        Ok(r) if r.version() == JOURNAL_VERSION => Read::Found(r),
        Ok(r) => Read::Unsupported(r.version()),
        Err(e) => Read::Corrupt(e.to_string()),
    }
}

pub fn write<F: FsOps, T: Serialize>(fs: &F, path: &Path, record: &T) -> Result<(), MoltError> {
    let bytes = serde_json::to_vec_pretty(record).map_err(|e| MoltError::Internal {
        detail: format!("couldn't encode the journal: {e}"),
    })?;
    fs.write_atomic(path, &bytes)
        .map_err(|e| io_err("writing the journal", path, &e))
}

/// Removes a journal (and a stale temp file from an interrupted write).
pub fn clear<F: FsOps>(fs: &F, path: &Path) -> Result<(), MoltError> {
    let _ = fs.remove_file(&atomic_tmp_path(path));
    fs.remove_file(path)
        .map_err(|e| io_err("removing the journal", path, &e))
}

pub trait HasVersion {
    fn version(&self) -> u32;
}

impl HasVersion for SwapRecord {
    fn version(&self) -> u32 {
        self.version
    }
}

impl HasVersion for RelocRecord {
    fn version(&self) -> u32 {
        self.version
    }
}

/// The error for a journal this Molt can't read ([`Read::Unsupported`]).
pub(crate) fn unsupported_err(op: &str, path: &Path, version: u32) -> MoltError {
    MoltError::Io {
        op: op.to_owned(),
        path: path.display().to_string(),
        detail: format!(
            "the journal is version {version}, written by a different Molt; this one reads \
             version {JOURNAL_VERSION}. It was left alone."
        ),
    }
}

pub(crate) fn io_err(op: &str, path: &Path, e: &io::Error) -> MoltError {
    MoltError::Io {
        op: op.to_owned(),
        path: path.display().to_string(),
        detail: e.to_string(),
    }
}
