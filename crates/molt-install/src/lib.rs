//! Installing what was downloaded.
//!
//! Archive extraction that preserves Unix modes and symlinks, installer-kind detection
//! from file bytes, silent-install arguments, and the transactional portable swap:
//! stage, park, swap, restore on any failure including a crash.
//!
//! Reference: git-updater `src/install.js` and `src/tar.js` at `e91c02d`.
//! See `docs/PLAN.md` WP-S8 and O3, and `docs/ARCHITECTURE.md` § Traits.
//!
//! The swap and relocations go through [`fs::FsOps`] so O3 can inject a failure (or a
//! "crash") at every step and prove the folder ends as the old version or the new one,
//! never neither. The filesystem work is synchronous (no other work may interleave between
//! parking the old version and moving the new one in); the engine runs it on a blocking
//! thread. Only the platform hooks (macOS extraction and signature check) are async.

// Signatures are the O1 contract; bodies are `todo!()` until WP-S8 and O3.
// Remove this allow with the last `todo!()` in this crate.
#![allow(unused_variables)]

pub mod archive;
pub mod fs;
pub mod installer;

use std::path::{Path, PathBuf};
use std::time::Duration;

use molt_core::config::{InstallerKind, Relocation};
use molt_core::{AppKey, MoltError};
use molt_platform::Platform;

use crate::fs::FsOps;

/// Suffix of the previous version's folder while a swap is in flight.
pub const OLD_SUFFIX: &str = ".molt-old";
/// Prefix of the staging folder created beside the app folder (same volume).
pub const STAGE_PREFIX: &str = ".molt-stage-";

/// Directory names that are a unit of software, never a wrapper: flattening stops at them
/// and carry-over never writes inside them (git-updater `BUNDLE_DIR`).
pub fn is_bundle_dir(name: &str) -> bool {
    const BUNDLE_EXT: [&str; 9] = [
        ".app",
        ".framework",
        ".bundle",
        ".plugin",
        ".appex",
        ".kext",
        ".xpc",
        ".prefpane",
        ".qlgenerator",
    ];
    let lower = name.to_ascii_lowercase();
    BUNDLE_EXT.iter().any(|ext| lower.ends_with(ext))
}

/// Rename retry policy for transient Windows locks (antivirus scanning fresh files):
/// EPERM/EACCES/EBUSY/ENOTEMPTY are retried after each wait (git-updater
/// `renameWithRetry`: 100, 200, 400, 800 ms). Self-update uses a longer one (~19 s)
/// before falling back to a copy.
#[derive(Debug, Clone)]
pub struct RetryPolicy {
    pub waits: Vec<Duration>,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        RetryPolicy {
            waits: [100, 200, 400, 800]
                .into_iter()
                .map(Duration::from_millis)
                .collect(),
        }
    }
}

/// Where and how a portable app is installed.
#[derive(Debug, Clone)]
pub struct PortableTarget {
    /// The app's folder (resolved, absolute).
    pub dir: PathBuf,
    /// Exact number of wrapper folders to strip; `None` auto-flattens (stopping at bundles).
    pub strip: Option<u32>,
}

/// What an extraction produced.
#[derive(Debug, Clone)]
pub struct Unpacked {
    /// Relative, `/`-separated paths of every file (the new install manifest).
    pub files: Vec<String>,
    /// The folder the payload actually lives in after flattening.
    pub root: PathBuf,
}

/// Extract an archive (zip with modes re-applied, tar.{gz,xz,bz2} with modes and
/// symlinks, 7z) or place a bare file (`.exe`, `.AppImage` made 755) into `stage`, after
/// giving the platform first refusal (macOS `.dmg`/`.zip`). Empty output is an error.
pub async fn unpack<P: Platform>(
    platform: &P,
    archive: &Path,
    stage: &Path,
    strip: Option<u32>,
) -> Result<Unpacked, MoltError> {
    archive::unpack(platform, archive, stage, strip).await
}

/// Transactional portable install (git-updater `installPortable`): recover a crashed swap,
/// stage beside the target, unpack, verify bundles differentially, swap by rename, carry
/// user files over (never into a bundle), restore the old version whole on any failure.
/// `prev_manifest` is what Molt shipped last time. Returns the new manifest.
pub async fn install_portable<P: Platform, F: FsOps>(
    platform: &P,
    fs: &F,
    archive: &Path,
    target: &PortableTarget,
    prev_manifest: &[String],
    retry: &RetryPolicy,
) -> Result<Vec<String>, MoltError> {
    todo!("WP-O3")
}

/// Finish or undo a swap a crash interrupted: if `<dir>.molt-old` exists and `<dir>` does
/// not, put the old version back; remove other leftovers (stage folders, a parked copy
/// beside a complete new one). Run at startup for every portable app, and before a swap.
pub fn recover<F: FsOps>(fs: &F, dir: &Path) -> Result<Recovery, MoltError> {
    todo!("WP-O3")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
    Clean,
    RestoredPrevious,
    RemovedLeftovers,
}

/// An installer's technology from its name and bytes (MSI/OLE, xar → pkg, ar → deb, rpm
/// lead, "Inno Setup", "Nullsoft"). `None` means unidentifiable: open its own window,
/// never guess silent switches (git-updater `detectInstallerKind`).
pub fn sniff_installer_kind(file_name: &str, bytes: &[u8]) -> Option<InstallerKind> {
    installer::sniff(file_name, bytes)
}

/// Run a silent install and map the result: Windows exit 3010 is success, 1602/1603/1618/
/// 1619/1620 have their own messages, a refused spawn or (mac/linux) any non-zero exit is
/// `InstallerNeedsWindow { NeedsElevation }` so the engine opens the installer's window.
pub async fn install_silent<P: Platform>(
    platform: &P,
    file: &Path,
    kind: InstallerKind,
    override_args: &[String],
    timeout: Duration,
) -> Result<(), MoltError> {
    installer::install_silent(platform, file, kind, override_args, timeout).await
}

/// Moves app folders all or nothing (git-updater `relocate()` in `electron/main.js`):
/// same volume by rename, across volumes by copy (originals deleted only on
/// [`RelocationTxn::commit`]). A folder that can't move puts back every one already moved.
pub fn relocate<F: FsOps>(fs: &F, moves: &[Relocation]) -> Result<RelocationTxn, MoltError> {
    todo!("WP-O3")
}

/// An applied set of moves, not yet final. The engine saves the config, then commits; if
/// the save fails it undoes.
#[derive(Debug)]
pub struct RelocationTxn {
    pub moved: Vec<Relocation>,
    /// Non-fatal notes for Activity.
    pub notes: Vec<RelocationNote>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelocationNote {
    /// The target already had files, so those are used; the old copy stays where it was.
    TargetHadFiles { app: AppKey, old_copy: String },
    /// Copied across volumes, but the original couldn't be deleted.
    OldCopyNotDeleted {
        app: AppKey,
        path: String,
        detail: String,
    },
}

impl RelocationTxn {
    /// Make the moves final (delete cross-volume originals). Returns any new notes.
    pub fn commit<F: FsOps>(self, fs: &F) -> Vec<RelocationNote> {
        todo!("WP-O3")
    }

    /// Put every moved folder back.
    pub fn undo<F: FsOps>(self, fs: &F) {
        todo!("WP-O3")
    }
}

#[cfg(test)]
mod tests {
    use super::is_bundle_dir;

    #[test]
    fn bundles_are_recognised_case_insensitively() {
        assert!(is_bundle_dir("Foo.app"));
        assert!(is_bundle_dir("Bar.prefPane"));
        assert!(!is_bundle_dir("deskflow-1.26.0"));
        assert!(!is_bundle_dir("application"));
    }
}
