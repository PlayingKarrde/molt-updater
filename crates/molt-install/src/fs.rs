//! The filesystem seam for the swap and relocations.
//!
//! Every step of the transactional swap is one call here, so a test implementation can
//! fail or "crash" (stop executing) after any step and then run [`crate::recover`] on what
//! is left. Errors stay `std::io::Error` so callers can read the kind (`CrossesDevices`
//! for a cross-volume move, `PermissionDenied`/`ResourceBusy` for a running app).
//!
//! O3 extended the trait (inside this crate) with what the journal and the bounded cleanup
//! need: [`FsOps::create_dir`], [`FsOps::remove_file`], [`FsOps::read_file`],
//! [`FsOps::write_atomic`], [`FsOps::modified`] and (R2, D8-F17) [`FsOps::sync_file`]. Journal writes go through the seam too,
//! so a crash can be injected before and after each one.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

pub trait FsOps: Send + Sync {
    fn exists(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    /// Entry names directly in `dir`.
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<String>>;
    fn create_dir_all(&self, dir: &Path) -> io::Result<()>;
    /// One rename; retries are the caller's ([`crate::RetryPolicy`]).
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove_dir_all(&self, dir: &Path) -> io::Result<()>;
    /// Removes an empty directory only.
    fn remove_dir(&self, dir: &Path) -> io::Result<()>;
    fn copy_file(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Recursive copy for cross-volume moves, symlinks copied as links, refusing to
    /// overwrite.
    fn copy_tree(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Every non-directory entry under `root`, relative, `/`-separated. Symlinks are leaves
    /// (never followed: bundles contain links that point back up the tree).
    fn walk(&self, root: &Path) -> io::Result<Vec<String>>;
    /// A fresh, uniquely named directory inside `parent` starting with `prefix`.
    fn make_temp_dir(&self, parent: &Path, prefix: &str) -> io::Result<PathBuf>;
    /// Creates one directory; `AlreadyExists` if anything is already at `dir`.
    fn create_dir(&self, dir: &Path) -> io::Result<()>;
    /// Removes a file or symlink. A missing file is not an error.
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    fn read_file(&self, path: &Path) -> io::Result<Vec<u8>>;
    /// Replaces `path` with `bytes` atomically and durably: write `<path>.tmp`, flush it to
    /// disk, rename it over `path`, sync the directory. A crash leaves the old content or the
    /// new one (and possibly a stale `.tmp`), never a torn file.
    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// Last modification time of the entry itself (symlinks not followed).
    fn modified(&self, path: &Path) -> io::Result<SystemTime>;
    /// Flushes a file's contents to disk. A symlink has no contents of its own and is left
    /// alone (never followed). Called on each carried-over user file before the swap is
    /// journaled, so a power cut after the old version is deleted can't leave an empty file.
    fn sync_file(&self, path: &Path) -> io::Result<()>;
}

/// A name fragment no other live process or call in this one will produce: pid, a
/// process-wide counter and the clock.
pub fn unique_suffix() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{:x}-{n:x}-{nanos:x}", std::process::id())
}

/// The temporary file [`FsOps::write_atomic`] writes before renaming it over `path`.
pub fn atomic_tmp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

/// The real filesystem.
#[derive(Debug, Clone, Copy, Default)]
pub struct StdFs;

impl FsOps for StdFs {
    fn exists(&self, path: &Path) -> bool {
        path.symlink_metadata().is_ok()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn read_dir(&self, dir: &Path) -> io::Result<Vec<String>> {
        std::fs::read_dir(dir)?
            .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect()
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    fn remove_dir_all(&self, dir: &Path) -> io::Result<()> {
        match std::fs::remove_dir_all(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    }

    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        std::fs::remove_dir(dir)
    }

    fn copy_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::copy(from, to).map(|_| ())
    }

    fn copy_tree(&self, from: &Path, to: &Path) -> io::Result<()> {
        let meta = std::fs::symlink_metadata(from)?;
        if meta.file_type().is_symlink() {
            copy_link(from, to)
        } else if meta.is_dir() {
            std::fs::create_dir(to)?;
            for entry in std::fs::read_dir(from)? {
                let entry = entry?;
                self.copy_tree(&entry.path(), &to.join(entry.file_name()))?;
            }
            std::fs::set_permissions(to, meta.permissions())
        } else {
            if to.symlink_metadata().is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} already exists", to.display()),
                ));
            }
            // std::fs::copy carries the permission bits (the executable bit included).
            std::fs::copy(from, to).map(|_| ())
        }
    }

    fn walk(&self, root: &Path) -> io::Result<Vec<String>> {
        fn go(base: &Path, dir: &Path, out: &mut Vec<String>) -> io::Result<()> {
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let path = entry.path();
                // lstat semantics: a symlink to a directory is a leaf.
                if entry.file_type()?.is_dir() {
                    go(base, &path, out)?;
                } else if let Ok(rel) = path.strip_prefix(base) {
                    let parts: Vec<_> = rel
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy())
                        .collect();
                    out.push(parts.join("/"));
                }
            }
            Ok(())
        }
        let mut out = Vec::new();
        go(root, root, &mut out)?;
        Ok(out)
    }

    fn make_temp_dir(&self, parent: &Path, prefix: &str) -> io::Result<PathBuf> {
        loop {
            let dir = parent.join(format!("{prefix}{}", unique_suffix()));
            match std::fs::create_dir(&dir) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                r => return r.map(|()| dir),
            }
        }
    }

    fn create_dir(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir(dir)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    }

    fn read_file(&self, path: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        let tmp = atomic_tmp_path(path);
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        sync_parent(path);
        Ok(())
    }

    fn modified(&self, path: &Path) -> io::Result<SystemTime> {
        std::fs::symlink_metadata(path)?.modified()
    }

    fn sync_file(&self, path: &Path) -> io::Result<()> {
        if std::fs::symlink_metadata(path)?.file_type().is_symlink() {
            return Ok(());
        }
        #[cfg(windows)]
        {
            // FlushFileBuffers needs write access. A read-only file can't be opened that
            // way; it is skipped rather than failing the update over it.
            match std::fs::OpenOptions::new().write(true).open(path) {
                Ok(f) => f.sync_all(),
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
                Err(e) => Err(e),
            }
        }
        #[cfg(not(windows))]
        {
            std::fs::File::open(path)?.sync_all()
        }
    }
}

/// Makes a rename in `path`'s directory durable. Best effort: not every platform can open
/// a directory for syncing (Windows can't, and doesn't need to).
fn sync_parent(path: &Path) {
    #[cfg(unix)]
    if let Some(parent) = path.parent()
        && let Ok(dir) = std::fs::File::open(parent)
    {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Recreates the symlink at `from` as `to`, pointing where it points (never followed).
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    let target = std::fs::read_link(from)?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&target, to)
    }
    #[cfg(windows)]
    {
        // Windows links are typed; a link whose target is a directory needs symlink_dir.
        if std::fs::metadata(from).is_ok_and(|m| m.is_dir()) {
            std::os::windows::fs::symlink_dir(&target, to)
        } else {
            std::os::windows::fs::symlink_file(&target, to)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, to);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "symlinks are not supported on this platform",
        ))
    }
}
