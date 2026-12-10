//! The filesystem seam for the swap and relocations.
//!
//! Every step of the transactional swap is one call here, so a test implementation can
//! fail or "crash" (stop executing) after any step and then run [`crate::recover`] on what
//! is left. Errors stay `std::io::Error` so callers can read the kind (`CrossesDevices`
//! for a cross-volume move, `PermissionDenied`/`ResourceBusy` for a running app).

use std::io;
use std::path::{Path, PathBuf};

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
        let _ = (from, to);
        todo!("WP-O3: symlink-preserving copy (cp -R --no-dereference semantics)")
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
        let _ = (parent, prefix);
        todo!("WP-O3: unique name (pid + counter + time), created with create_dir (not _all)")
    }
}
