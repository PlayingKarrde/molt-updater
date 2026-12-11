//! The cross-process update lock shared by the GUI and the CLI.
//!
//! An OS advisory lock (`flock` / `LockFileEx` via `fs4`) on `update.lock`. The OS drops it
//! when the holder exits, however it exits, so a lock left by a dead process is simply
//! free: there is no stale lock to steal (git-updater's pid file needed `pidAlive`).
//!
//! The holder's pid goes in a sidecar file, `update.lock.pid`, because on Windows a locked
//! file cannot be read by another process. The pid is only for the message
//! (`UpdateLocked { pid }`) and the banner (B6); the lock itself is the truth. The lock
//! file is never deleted: removing a file other processes may have open is how two of them
//! end up each holding "the" lock.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::Duration;

use fs4::{FileExt, TryLockError};
use molt_core::MoltError;

use crate::Store;
use crate::fsutil::{atomic_write, io_err};

/// Held while updating; released on drop.
#[derive(Debug)]
pub struct UpdateLock {
    path: PathBuf,
    pid_path: PathBuf,
    // Closing the file releases the OS lock.
    file: Option<File>,
}

impl UpdateLock {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        // Best effort, never panic. The pid file goes first, while the lock is still held,
        // so the next holder's pid file can't be the one removed.
        if read_pid(&self.pid_path) == Some(std::process::id()) {
            let _ = fs::remove_file(&self.pid_path);
        }
        if let Some(file) = self.file.take() {
            let _ = FileExt::unlock(&file);
        }
    }
}

fn pid_path(lock: &Path) -> PathBuf {
    let mut name = lock.file_name().unwrap_or_default().to_os_string();
    name.push(".pid");
    lock.with_file_name(name)
}

fn read_pid(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// A probe elsewhere may hold the lock for a moment; try a few times before calling the
/// lock taken.
const ATTEMPTS: u32 = 3;
const RETRY_AFTER: Duration = Duration::from_millis(25);

impl Store {
    /// Take the cross-process update lock (GUI and CLI never update at once). A live holder
    /// is `UpdateLocked { pid }`; a lock left by a process that died is free, because the OS
    /// releases it with the process. Checks don't need it; installs, relocations and state
    /// writes do.
    pub fn acquire_update_lock(&self) -> Result<UpdateLock, MoltError> {
        let path = self.paths.lock_file();
        let dir = self.paths.config_dir.as_path();
        fs::create_dir_all(dir).map_err(io_err("create folder", dir))?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(io_err("open the update lock", &path))?;
        let pid_path = pid_path(&path);
        for attempt in 1..=ATTEMPTS {
            match FileExt::try_lock(&file) {
                Ok(()) => {
                    atomic_write(&pid_path, std::process::id().to_string().as_bytes())?;
                    return Ok(UpdateLock {
                        path,
                        pid_path,
                        file: Some(file),
                    });
                }
                Err(TryLockError::WouldBlock) if attempt < ATTEMPTS => {
                    std::thread::sleep(RETRY_AFTER);
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(MoltError::UpdateLocked {
                        pid: read_pid(&pid_path),
                    });
                }
                Err(TryLockError::Error(e)) => {
                    return Err(io_err("take the update lock", &path)(e));
                }
            }
        }
        unreachable!("the last attempt returns")
    }

    /// Non-blocking probe for banner B6: the pid holding the lock, if it is a live process
    /// other than this one. `None` when nobody holds it, when this process does, or when
    /// the holder's pid isn't known yet.
    pub fn update_lock_holder(&self) -> Option<u32> {
        let path = self.paths.lock_file();
        let file = OpenOptions::new().read(true).write(true).open(&path).ok()?;
        match FileExt::try_lock(&file) {
            Ok(()) => {
                let _ = FileExt::unlock(&file);
                None
            }
            Err(_) => read_pid(&pid_path(&path)).filter(|pid| *pid != std::process::id()),
        }
    }
}
