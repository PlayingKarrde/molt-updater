//! Renames that wait out transient locks (git-updater `renameWithRetry`).
//!
//! Windows keeps transient handles on files that were just written (real-time antivirus
//! scanning a freshly extracted build is the usual cause), and a directory rename then
//! fails even though nothing is legitimately using it. A rename blocked because the app is
//! genuinely running still fails after the last attempt, so "close it and Retry" is
//! delayed, not lost.

use std::io;
use std::path::Path;
use std::time::Duration;

use crate::RetryPolicy;
use crate::fs::FsOps;

/// Windows error codes (checked on Windows only) for a lock: ACCESS_DENIED, SHARING_VIOLATION, LOCK_VIOLATION
/// (Node: EPERM, EBUSY, EBUSY).
const WIN_LOCKED: [i32; 3] = [5, 32, 33];
/// Windows DIR_NOT_EMPTY and BUSY (Node: ENOTEMPTY, EBUSY).
const WIN_TRANSIENT_EXTRA: [i32; 2] = [145, 170];

/// EBUSY, EPERM or EACCES: the files are in use (git-updater maps these to `err.locked`).
pub fn is_locked(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ResourceBusy
    ) || win_code_in(e, &WIN_LOCKED)
}

/// EPERM, EACCES, EBUSY or ENOTEMPTY: worth waiting for (git-updater `TRANSIENT_RENAME`).
/// Everything else (a missing source, a cross-volume move, an error with no code) is
/// raised at once: waiting would turn a clear failure into a slow one.
pub fn is_transient(e: &io::Error) -> bool {
    is_locked(e)
        || e.kind() == io::ErrorKind::DirectoryNotEmpty
        || win_code_in(e, &WIN_TRANSIENT_EXTRA)
}

#[cfg(windows)]
fn win_code_in(e: &io::Error, codes: &[i32]) -> bool {
    e.raw_os_error().is_some_and(|c| codes.contains(&c))
}

#[cfg(not(windows))]
fn win_code_in(_: &io::Error, _: &[i32]) -> bool {
    false
}

/// Runs `attempt` until it succeeds, sleeping `waits[i]` after the i-th transient failure.
/// With n waits there are at most n + 1 attempts; the last error is returned unchanged.
pub fn retry_rename(
    mut attempt: impl FnMut() -> io::Result<()>,
    waits: &[Duration],
    mut sleep: impl FnMut(Duration),
) -> io::Result<()> {
    let mut i = 0;
    loop {
        match attempt() {
            Ok(()) => return Ok(()),
            Err(e) => {
                if i >= waits.len() || !is_transient(&e) {
                    return Err(e);
                }
                sleep(waits[i]);
                i += 1;
            }
        }
    }
}

/// [`FsOps::rename`] with [`retry_rename`], sleeping the calling thread between attempts.
pub fn rename_with_retry<F: FsOps>(
    fs: &F,
    from: &Path,
    to: &Path,
    policy: &RetryPolicy,
) -> io::Result<()> {
    retry_rename(|| fs.rename(from, to), &policy.waits, std::thread::sleep)
}
