//! The transactional portable swap: stage, park, swap, then commit or restore.
//!
//! See the module docs of [`crate::swap`] for the states and why each crash point recovers.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use molt_core::MoltError;

use super::journal::{self, Read, SwapPhase, SwapRecord, io_err, swap_journal_path};
use super::retry::{is_locked, rename_with_retry};
use crate::fs::{FsOps, unique_suffix};
use crate::{OLD_SUFFIX, Recovery, RetryPolicy, STAGE_PREFIX, is_bundle_dir};

/// How [`Staged::swap_in`] treats the old version.
#[derive(Debug, Clone, Copy)]
pub struct SwapOptions<'a> {
    /// What Molt shipped last time: files in it that the new version dropped are stale and
    /// stay dropped; anything else in the old folder that the new version doesn't ship is a
    /// user file and is carried over.
    pub prev_manifest: &'a [String],
    /// Copy user files from the old version into the new one (git-updater `carryOver`).
    pub carry_over: bool,
    pub retry: &'a RetryPolicy,
}

/// `<target>.molt-old`: where the old version waits while the swap is uncommitted.
pub fn parked_path(target: &Path) -> PathBuf {
    let mut s: OsString = target.as_os_str().to_owned();
    s.push(OLD_SUFFIX);
    PathBuf::from(s)
}

/// A swap whose stage folder exists and is journaled ([`SwapPhase::Prepare`]). Fill
/// [`Staged::stage`], then [`Staged::swap_in`] or [`Staged::abort`]. Dropping it without
/// either leaves the journal for [`recover`] (exactly what a crash leaves).
#[derive(Debug)]
#[must_use = "a staged swap is only finished by swap_in or abort"]
pub struct Staged {
    record: SwapRecord,
    journal: PathBuf,
}

/// The new version is in the target's place, not yet committed ([`SwapPhase::Swap`]).
/// [`Swapped::commit`] or [`Swapped::rollback`].
#[derive(Debug)]
#[must_use = "a swap is only final once committed"]
pub struct Swapped {
    record: SwapRecord,
    journal: PathBuf,
}

fn split(target: &Path) -> Result<(&Path, String), MoltError> {
    match (target.parent(), target.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
            Ok((parent, name.to_string_lossy().into_owned()))
        }
        _ => Err(MoltError::Internal {
            detail: format!(
                "portable folder {} is not an absolute path",
                target.display()
            ),
        }),
    }
}

/// Starts a swap of `target`: recovers anything a crash left, journals the
/// [`SwapPhase::Prepare`] phase, then creates the stage folder beside the target (same
/// volume, so the swap is two renames).
pub fn begin<F: FsOps>(fs: &F, journal_dir: &Path, target: &Path) -> Result<Staged, MoltError> {
    let (parent, base) = split(target)?;
    fs.create_dir_all(journal_dir)
        .map_err(|e| io_err("creating the journal folder", journal_dir, &e))?;
    fs.create_dir_all(parent)
        .map_err(|e| io_err("creating the folder", parent, &e))?;
    recover(fs, journal_dir, target)?;

    let record = SwapRecord {
        version: journal::JOURNAL_VERSION,
        phase: SwapPhase::Prepare,
        target: target.to_path_buf(),
        parked: parked_path(target),
        stage: parent.join(format!("{STAGE_PREFIX}{base}-{}", unique_suffix())),
        payload: None,
        had_old: false,
    };
    let jp = swap_journal_path(journal_dir, target);
    journal::write(fs, &jp, &record)?;
    if let Err(e) = fs.create_dir(&record.stage) {
        let _ = journal::clear(fs, &jp);
        return Err(io_err("creating the staging folder", &record.stage, &e));
    }
    Ok(Staged {
        record,
        journal: jp,
    })
}

impl Staged {
    /// The empty folder to extract the new version into.
    pub fn stage(&self) -> &Path {
        &self.record.stage
    }

    pub fn target(&self) -> &Path {
        &self.record.target
    }

    /// Gives up before anything was swapped: removes the stage and the journal. The target
    /// was never touched.
    pub fn abort<F: FsOps>(self, fs: &F) -> Result<(), MoltError> {
        apply(fs, &self.record)?;
        journal::clear(fs, &self.journal)
    }

    /// Carries user files into `payload`, then swaps it in: park the old version, move the
    /// payload into the target's place. On failure the old version is put back whole and
    /// the error returned (`FilesInUse` when the old folder is locked).
    ///
    /// `payload` is the stage or a folder inside it (after flattening wrappers); `files`
    /// is everything in it, relative and `/`-separated (the new manifest).
    pub fn swap_in<F: FsOps>(
        self,
        fs: &F,
        payload: &Path,
        files: &[String],
        opts: &SwapOptions<'_>,
    ) -> Result<Swapped, MoltError> {
        if !payload.starts_with(&self.record.stage) {
            let detail = format!("payload {} is outside the stage", payload.display());
            let _ = self.abort(fs);
            return Err(MoltError::Internal { detail });
        }
        let target = self.record.target.clone();
        let parked = self.record.parked.clone();
        let had_old = fs.exists(&target);

        // Carry-over happens in the stage, before the swap, so a crash during it leaves
        // the old version untouched and the stage disposable.
        if had_old
            && opts.carry_over
            && !target_is_bundle(&target)
            && let Err(e) = carry_over(fs, &target, payload, files, opts.prev_manifest)
        {
            let _ = self.abort(fs);
            return Err(e);
        }

        let record = SwapRecord {
            phase: SwapPhase::Swap,
            payload: Some(payload.to_path_buf()),
            had_old,
            ..self.record.clone()
        };
        if let Err(e) = journal::write(fs, &self.journal, &record) {
            let _ = self.abort(fs);
            return Err(e);
        }
        let swapped = Swapped {
            record,
            journal: self.journal,
        };

        if had_old {
            // EBUSY/EPERM here if the app is running, on Windows. A POSIX rename of a
            // running app's folder succeeds; macOS and Linux rely on the running-app check.
            if let Err(e) = rename_with_retry(fs, &target, &parked, opts.retry) {
                let err = if is_locked(&e) {
                    MoltError::FilesInUse
                } else {
                    io_err("moving the old version aside", &target, &e)
                };
                let _ = swapped.rollback(fs);
                return Err(err);
            }
        }
        if let Err(e) = rename_with_retry(fs, payload, &target, opts.retry) {
            let _ = swapped.rollback(fs);
            return Err(io_err("moving the new version into place", &target, &e));
        }
        Ok(swapped)
    }
}

impl Swapped {
    pub fn target(&self) -> &Path {
        &self.record.target
    }

    /// Whether there was a previous version (false for a fresh install).
    pub fn had_old(&self) -> bool {
        self.record.had_old
    }

    /// Accepts the new version: journals [`SwapPhase::Commit`] (the commit point), then
    /// deletes the parked old version and the stage. If the commit point can't be written,
    /// the old version is restored and the error returned. Cleanup that fails after the
    /// commit point is left to [`recover`] (the journal stays).
    pub fn commit<F: FsOps>(self, fs: &F) -> Result<(), MoltError> {
        let record = SwapRecord {
            phase: SwapPhase::Commit,
            ..self.record.clone()
        };
        if let Err(e) = journal::write(fs, &self.journal, &record) {
            let _ = self.rollback(fs);
            return Err(e);
        }
        if apply(fs, &record).is_ok() {
            let _ = journal::clear(fs, &self.journal);
        }
        Ok(())
    }

    /// Puts the old version back whole (or, for a fresh install, removes the new one).
    pub fn rollback<F: FsOps>(self, fs: &F) -> Result<(), MoltError> {
        apply(fs, &self.record)?;
        journal::clear(fs, &self.journal)
    }
}

/// Finishes or undoes a swap of `target` that a crash interrupted, from its journal:
///
/// - [`SwapPhase::Prepare`]: the target was never touched; the stage is removed.
/// - [`SwapPhase::Swap`]: uncommitted, so the old version is put back (the new one, if it
///   is in place, is removed first).
/// - [`SwapPhase::Commit`]: the new version stays; the parked old one and the stage go.
///
/// Then, journal or not, git-updater's rule for a parked folder: `<target>.molt-old` with
/// no `<target>` is put back, beside a `<target>` it is removed. Idempotent: a crash during
/// recovery is recovered by the next call.
pub fn recover<F: FsOps>(fs: &F, journal_dir: &Path, target: &Path) -> Result<Recovery, MoltError> {
    let jp = swap_journal_path(journal_dir, target);
    let from_journal = match journal::read::<F, SwapRecord>(fs, &jp) {
        Read::Missing => {
            let _ = journal::clear(fs, &jp); // a stale .tmp from an interrupted first write
            Recovery::Clean
        }
        // A newer Molt's journal may name the only copy of the app (R2 F4). Not ours to
        // clear, and `begin` (which calls this) must not start a swap beside it.
        Read::Unsupported(version) => {
            return Err(journal::unsupported_err(
                "reading the swap journal",
                &jp,
                version,
            ));
        }
        Read::Corrupt(_) => {
            // Written atomically, so this is outside damage. Nothing in it can be trusted;
            // git-updater's rule below is the fallback.
            journal::clear(fs, &jp)?;
            Recovery::Clean
        }
        Read::Found(record) => {
            if record.target != target {
                return Err(MoltError::Internal {
                    detail: format!(
                        "journal {} belongs to {}, not {}",
                        jp.display(),
                        record.target.display(),
                        target.display()
                    ),
                });
            }
            let r = apply(fs, &record)?;
            journal::clear(fs, &jp)?;
            r
        }
    };
    let legacy = recover_parked(fs, target)?;
    Ok(match (from_journal, legacy) {
        (Recovery::Clean, r) => r,
        (r, _) => r,
    })
}

/// [`recover`] for every swap journal in `journal_dir`: run at startup. Returns each
/// journal's target (or the journal's own path if it can't be read) and the outcome.
pub fn recover_all<F: FsOps>(
    fs: &F,
    journal_dir: &Path,
) -> Vec<(PathBuf, Result<Recovery, MoltError>)> {
    let Ok(names) = fs.read_dir(journal_dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = names;
    names.sort();
    let mut out = Vec::new();
    for name in names {
        let path = journal_dir.join(&name);
        if name.starts_with(journal::SWAP_PREFIX) && name.ends_with(".json.tmp") {
            let _ = fs.remove_file(&path); // an interrupted write; the journal itself is whole
            continue;
        }
        if !(name.starts_with(journal::SWAP_PREFIX) && name.ends_with(".json")) {
            continue;
        }
        match journal::read::<F, SwapRecord>(fs, &path) {
            Read::Missing => {}
            Read::Found(record) => {
                let target = record.target.clone();
                out.push((target.clone(), recover(fs, journal_dir, &target)));
            }
            Read::Unsupported(version) => out.push((
                path.clone(),
                Err(journal::unsupported_err(
                    "reading the swap journal",
                    &path,
                    version,
                )),
            )),
            Read::Corrupt(why) => out.push((
                path.clone(),
                Err(MoltError::Io {
                    op: "reading the swap journal".to_owned(),
                    path: path.display().to_string(),
                    detail: why,
                }),
            )),
        }
    }
    out
}

/// Applies a journal's recovery rule (see [`recover`]). Does not remove the journal.
fn apply<F: FsOps>(fs: &F, r: &SwapRecord) -> Result<Recovery, MoltError> {
    let out = match r.phase {
        SwapPhase::Prepare => Recovery::RemovedLeftovers,
        SwapPhase::Swap => {
            restore_old(fs, r)?;
            Recovery::RestoredPrevious
        }
        SwapPhase::Commit => {
            drop_parked(fs, &r.parked)?;
            Recovery::RemovedLeftovers
        }
    };
    // The stage is in nobody's way (unique name); one that can't be removed now is an
    // orphan that the bounded cleanup collects.
    let _ = fs.remove_dir_all(&r.stage);
    Ok(out)
}

/// Uncommitted swap: make the target the old version again. The parked folder only ever
/// comes from renaming the old target, so while it exists it is the whole old version and
/// anything at the target is (part of) the new one.
fn restore_old<F: FsOps>(fs: &F, r: &SwapRecord) -> Result<(), MoltError> {
    let target_there = fs.exists(&r.target);
    if fs.exists(&r.parked) {
        if target_there {
            fs.remove_dir_all(&r.target)
                .map_err(|e| io_err("removing the unfinished new version", &r.target, &e))?;
        }
        rename_with_retry(fs, &r.parked, &r.target, &RetryPolicy::default())
            .map_err(|e| io_err("restoring the previous version", &r.target, &e))?;
    } else if !r.had_old {
        // A fresh install: the "old version" is no folder at all.
        if target_there {
            fs.remove_dir_all(&r.target)
                .map_err(|e| io_err("removing the unfinished install", &r.target, &e))?;
        }
    } else if !target_there {
        return Err(MoltError::Internal {
            detail: format!(
                "neither the old nor the new version of {} is there",
                r.target.display()
            ),
        });
    }
    // else: never parked, so the target is still the old version.
    Ok(())
}

/// Removes a parked old version; one that can't be removed (a locked file) is renamed to
/// `<target>.molt-old-<unique>` so it no longer blocks the next swap, and the bounded
/// cleanup retries it later.
fn drop_parked<F: FsOps>(fs: &F, parked: &Path) -> Result<(), MoltError> {
    if !fs.exists(parked) {
        return Ok(());
    }
    let Err(e) = fs.remove_dir_all(parked) else {
        return Ok(());
    };
    let mut orphan: OsString = parked.as_os_str().to_owned();
    orphan.push(format!("-{}", unique_suffix()));
    fs.rename(parked, Path::new(&orphan))
        .map_err(|_| io_err("removing the previous version", parked, &e))
}

/// git-updater's crash rule, for a parked folder with no journal (`installPortable`):
/// parked and no target, put it back; parked beside a target, it's disposable.
fn recover_parked<F: FsOps>(fs: &F, target: &Path) -> Result<Recovery, MoltError> {
    let parked = parked_path(target);
    if !fs.exists(&parked) {
        return Ok(Recovery::Clean);
    }
    if !fs.exists(target) {
        fs.rename(&parked, target)
            .map_err(|e| io_err("restoring the previous version", target, &e))?;
        return Ok(Recovery::RestoredPrevious);
    }
    drop_parked(fs, &parked)?;
    Ok(Recovery::RemovedLeftovers)
}

/// On macOS the app folder can itself be the `.app`; nothing may be written inside it.
fn target_is_bundle(target: &Path) -> bool {
    target
        .file_name()
        .is_some_and(|n| is_bundle_dir(&n.to_string_lossy()))
}

fn join_rel(base: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .filter(|s| !s.is_empty())
        .fold(base.to_path_buf(), |p, seg| p.join(seg))
}

/// Copies runtime-created user files from `old` into `new` (git-updater `swapDir`
/// carry-over): in the old folder, not shipped by the new version, and not shipped by the
/// previous version either (those are stale and stay dropped). Compared as strings only,
/// so a poisoned manifest can't reach outside. Never writes inside a bundle: one foreign
/// file breaks a macOS app's signature seal.
///
/// A file that fails to copy is an error naming it, and the caller aborts the update with
/// the old version still live (D8-F17; git-updater skipped it silently, and once the parked
/// old version is pruned that file would be gone).
pub fn carry_over<F: FsOps>(
    fs: &F,
    old: &Path,
    new: &Path,
    files: &[String],
    prev_manifest: &[String],
) -> Result<(), MoltError> {
    let norm = |f: &str| f.replace('\\', "/");
    let shipped: HashSet<String> = files.iter().map(|f| norm(f)).collect();
    let prev: HashSet<String> = prev_manifest.iter().map(|f| norm(f)).collect();
    let rels = fs
        .walk(old)
        .map_err(|e| io_err("listing the previous version", old, &e))?;
    for rel in rels {
        let n = norm(&rel);
        if shipped.contains(&n) || prev.contains(&n) {
            continue;
        }
        if n.split('/').any(is_bundle_dir) {
            continue;
        }
        let from = join_rel(old, &n);
        let to = join_rel(new, &n);
        let copied = match to.parent() {
            Some(parent) => fs.create_dir_all(parent),
            None => Ok(()),
        }
        .and_then(|()| copy_user_entry(fs, &from, &to))
        // D8-F17: on disk before the swap is journaled, so the old copy can be deleted at
        // commit without a power cut leaving the carried file empty.
        .and_then(|()| fs.sync_file(&to));
        if let Err(e) = copied {
            return Err(io_err("carrying over your file", &from, &e));
        }
    }
    Ok(())
}

/// One carried-over entry. `copy_tree` copies a regular file's bytes and mode, and a user
/// symlink as a link (D8-F17), so a dangling link or a link to a folder no longer aborts
/// the update the way following it did.
///
/// `copy_tree` refuses to overwrite. The only way something is already there is a name
/// that the case-insensitive file systems (Windows, macOS) fold onto a file the new
/// version ships (`config.ini` against `Config.ini`; the manifests are compared as exact
/// strings). For a plain file the user's copy still wins, as it did before, so their
/// settings are not lost; a link is never allowed to replace a shipped file.
fn copy_user_entry<F: FsOps>(fs: &F, from: &Path, to: &Path) -> std::io::Result<()> {
    match fs.copy_tree(from, to) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && !is_link(from, to) => {
            fs.copy_file(from, to)
        }
        r => r,
    }
}

/// Whether either side is a symlink (a link entry, or a link already in the stage).
fn is_link(from: &Path, to: &Path) -> bool {
    [from, to]
        .iter()
        .any(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()))
}
