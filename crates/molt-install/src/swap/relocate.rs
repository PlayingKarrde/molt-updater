//! Moving app folders all or nothing (git-updater `relocate()` in `electron/main.js`),
//! journaled so a crash puts every folder where the saved config says it is.

use std::io;
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};

use molt_core::config::Relocation;
use molt_core::error::RelocationFailure;
use molt_core::{AppKey, MoltError};

use super::journal::{
    self, MoveEntry, MoveState, Read, RelocPhase, RelocRecord, io_err, relocate_journal_path,
};
use super::retry::is_locked;
use crate::fs::FsOps;
use crate::{RelocationNote, RelocationTxn};

/// What [`recover_relocation`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelocationRecovery {
    /// No relocation was in flight.
    Clean,
    /// The config was not saved: every folder is back where it was.
    RolledBack,
    /// The config was saved: the moves stand and cross-volume originals were deleted.
    Completed { notes: Vec<RelocationNote> },
}

/// `!!dir && existsSync(dir) && readdirSync(dir).length > 0`, any error being false.
fn dir_has_files<F: FsOps>(fs: &F, dir: &Path) -> bool {
    !dir.as_os_str().is_empty()
        && fs.exists(dir)
        && fs.read_dir(dir).is_ok_and(|names| !names.is_empty())
}

/// [`dir_has_files`] for a move's source, where a folder that is there but can't be listed
/// is an error, not "not installed" (D8-F17: git-updater skipped the move and saved a
/// config pointing at an empty folder).
fn source_has_files<F: FsOps>(fs: &F, dir: &Path) -> io::Result<bool> {
    if dir.as_os_str().is_empty() || !fs.exists(dir) {
        return Ok(false);
    }
    fs.read_dir(dir).map(|names| !names.is_empty())
}

/// git-updater's guard, as written: `to.toLowerCase().startsWith(from.toLowerCase() + sep)`.
fn inside(to: &Path, from: &Path) -> bool {
    let to = to.to_string_lossy().to_lowercase();
    let from = from.to_string_lossy().to_lowercase();
    to.starts_with(&format!("{from}{MAIN_SEPARATOR_STR}"))
}

fn failure(e: &io::Error) -> RelocationFailure {
    if is_locked(e) {
        RelocationFailure::InUse
    } else {
        RelocationFailure::Io {
            detail: e.to_string(),
        }
    }
}

/// See [`crate::relocate`].
pub fn relocate<F: FsOps>(
    fs: &F,
    journal_dir: &Path,
    moves: &[Relocation],
) -> Result<RelocationTxn, MoltError> {
    let jp = relocate_journal_path(journal_dir);
    if fs.exists(&jp) {
        return Err(MoltError::Internal {
            detail: "an interrupted folder move hasn't been recovered yet".to_owned(),
        });
    }
    fs.create_dir_all(journal_dir)
        .map_err(|e| io_err("creating the journal folder", journal_dir, &e))?;
    let mut record = RelocRecord {
        version: journal::JOURNAL_VERSION,
        phase: RelocPhase::Applying,
        moves: Vec::new(),
    };
    journal::write(fs, &jp, &record)?;

    let mut notes = Vec::new();
    for m in moves {
        let from = PathBuf::from(&m.from);
        let to = PathBuf::from(&m.to);
        match source_has_files(fs, &from) {
            Ok(true) => {}
            Ok(false) => continue, // not installed yet: it simply installs in the new place
            Err(e) => {
                // All or nothing: put back every folder already moved.
                let _ = undo_record(fs, &jp, &mut record);
                return Err(MoltError::RelocationFailed {
                    app: m.key.clone(),
                    to: m.to.clone(),
                    why: failure(&e),
                });
            }
        }
        if dir_has_files(fs, &to) {
            notes.push(RelocationNote::TargetHadFiles {
                app: m.key.clone(),
                old_copy: m.from.clone(),
            });
            continue;
        }
        if let Err(why) = move_one(fs, &jp, &mut record, &m.key, &from, &to) {
            // All or nothing: put back every folder already moved.
            let _ = undo_record(fs, &jp, &mut record);
            return Err(MoltError::RelocationFailed {
                app: m.key.clone(),
                to: m.to.clone(),
                why,
            });
        }
    }

    record.phase = RelocPhase::Applied;
    if let Err(e) = journal::write(fs, &jp, &record) {
        let _ = undo_record(fs, &jp, &mut record);
        return Err(e);
    }
    let moved = record
        .moves
        .iter()
        .map(|e| Relocation {
            key: e.key.clone(),
            from: e.from.to_string_lossy().into_owned(),
            to: e.to.to_string_lossy().into_owned(),
        })
        .collect();
    Ok(RelocationTxn {
        moved,
        notes,
        journal: jp,
        record,
    })
}

fn move_one<F: FsOps>(
    fs: &F,
    jp: &Path,
    record: &mut RelocRecord,
    key: &AppKey,
    from: &Path,
    to: &Path,
) -> Result<(), RelocationFailure> {
    if inside(to, from) {
        return Err(RelocationFailure::InsideOld);
    }
    if let Some(parent) = to.parent() {
        fs.create_dir_all(parent).map_err(|e| failure(&e))?;
    }
    let _ = fs.remove_dir(to); // an empty folder already there would block the rename
    let to_existed = fs.exists(to);
    // A file or a broken link, and not ours. Windows renames a folder over a file, losing it;
    // elsewhere the rename would fail.
    if to_existed && !fs.is_dir(to) {
        return Err(RelocationFailure::Io {
            detail: "something that isn't a folder is already there".to_owned(),
        });
    }

    record.moves.push(MoveEntry {
        key: key.clone(),
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        to_existed,
        state: MoveState::Moving,
    });
    journal::write(fs, jp, record).map_err(|e| RelocationFailure::Io {
        detail: e.to_string(),
    })?;

    let state = match fs.rename(from, to) {
        Ok(()) => MoveState::Renamed,
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            // Across volumes: copy now, delete the original only on commit.
            if let Err(ce) = fs.copy_tree(from, to) {
                if !to_existed {
                    let _ = fs.remove_dir_all(to);
                }
                return Err(failure(&ce));
            }
            MoveState::Copied
        }
        Err(e) => return Err(failure(&e)),
    };
    if let Some(last) = record.moves.last_mut() {
        last.state = state;
    }
    // If this write fails the journal still says Moving, which recovery reads from the
    // folders themselves; the move stands.
    let _ = journal::write(fs, jp, record);
    Ok(())
}

/// Puts one folder back. Read from the folders, not the recorded state, so it is right
/// whatever step a crash interrupted: the original still there means a copy (whole or
/// partial) or nothing happened, and the destination goes if this move created it; the
/// original gone means the rename happened, and it is renamed back.
fn undo_move<F: FsOps>(fs: &F, e: &MoveEntry) -> io::Result<()> {
    if fs.exists(&e.from) {
        // Only a folder this move created is ours to remove.
        if !e.to_existed && fs.is_dir(&e.to) {
            fs.remove_dir_all(&e.to)?;
        }
        Ok(())
    } else if fs.exists(&e.to) {
        fs.rename(&e.to, &e.from)
    } else {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "neither {} nor {} is there",
                e.from.display(),
                e.to.display()
            ),
        ))
    }
}

/// Journals [`RelocPhase::Undoing`], puts every folder back (last moved first) and removes
/// the journal. If a folder can't be put back the journal stays, so the next start tries
/// again.
fn undo_record<F: FsOps>(fs: &F, jp: &Path, record: &mut RelocRecord) -> Result<(), MoltError> {
    record.phase = RelocPhase::Undoing;
    let _ = journal::write(fs, jp, record);
    let mut first_err = None;
    for e in record.moves.iter().rev() {
        if let Err(err) = undo_move(fs, e) {
            first_err.get_or_insert_with(|| io_err("putting a folder back", &e.to, &err));
        }
    }
    match first_err {
        Some(err) => Err(err),
        None => journal::clear(fs, jp),
    }
}

/// Journals [`RelocPhase::Committing`], deletes the cross-volume originals and removes the
/// journal. A copy whose original can't be deleted is a note, not a failure.
fn commit_record<F: FsOps>(fs: &F, jp: &Path, record: &mut RelocRecord) -> Vec<RelocationNote> {
    record.phase = RelocPhase::Committing;
    let _ = journal::write(fs, jp, record);
    let mut notes = Vec::new();
    // Every move finished before the config was saved, so a move still marked Moving
    // (its state write failed) with both folders present was a copy.
    let copied = |e: &&MoveEntry| {
        e.state == MoveState::Copied
            || (e.state == MoveState::Moving && fs.exists(&e.from) && fs.exists(&e.to))
    };
    for e in record.moves.iter().filter(copied) {
        if let Err(err) = fs.remove_dir_all(&e.from) {
            notes.push(RelocationNote::OldCopyNotDeleted {
                app: e.key.clone(),
                path: e.from.to_string_lossy().into_owned(),
                detail: err.to_string(),
            });
        }
    }
    let _ = journal::clear(fs, jp);
    notes
}

impl RelocationTxn {
    /// Make the moves final (delete cross-volume originals). Returns any new notes.
    pub fn commit<F: FsOps>(mut self, fs: &F) -> Vec<RelocationNote> {
        commit_record(fs, &self.journal, &mut self.record)
    }

    /// Put every moved folder back.
    pub fn undo<F: FsOps>(mut self, fs: &F) {
        let _ = undo_record(fs, &self.journal, &mut self.record);
    }
}

/// Finishes or undoes a relocation a crash interrupted. Run at startup, after loading the
/// config and before anything else touches app folders.
///
/// - [`RelocPhase::Applying`] / [`RelocPhase::Undoing`]: the config was not saved (it is
///   saved only after every folder moved); every folder goes back.
/// - [`RelocPhase::Committing`]: the config was saved; originals of copies are deleted.
/// - [`RelocPhase::Applied`]: the config save may or may not have landed.
///   `saved_folder_of(key)` answers from the config on disk (the app's resolved portable
///   folder); if it names a move's destination the moves stand, otherwise they go back.
pub fn recover_relocation<F: FsOps>(
    fs: &F,
    journal_dir: &Path,
    saved_folder_of: impl Fn(&AppKey) -> Option<PathBuf>,
) -> Result<RelocationRecovery, MoltError> {
    let jp = relocate_journal_path(journal_dir);
    let mut record = match journal::read::<F, RelocRecord>(fs, &jp) {
        Read::Missing => {
            let _ = journal::clear(fs, &jp);
            return Ok(RelocationRecovery::Clean);
        }
        Read::Unsupported(version) => {
            return Err(journal::unsupported_err(
                "reading the relocation journal",
                &jp,
                version,
            ));
        }
        Read::Corrupt(why) => {
            return Err(MoltError::Io {
                op: "reading the relocation journal".to_owned(),
                path: jp.display().to_string(),
                detail: why,
            });
        }
        Read::Found(r) => r,
    };
    let forward = match record.phase {
        RelocPhase::Applying | RelocPhase::Undoing => false,
        RelocPhase::Committing => true,
        RelocPhase::Applied => record
            .moves
            .iter()
            .any(|e| saved_folder_of(&e.key).is_some_and(|d| d == e.to)),
    };
    if forward {
        let notes = commit_record(fs, &jp, &mut record);
        Ok(RelocationRecovery::Completed { notes })
    } else {
        undo_record(fs, &jp, &mut record)?;
        Ok(RelocationRecovery::RolledBack)
    }
}
