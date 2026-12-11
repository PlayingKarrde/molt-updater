//! Test support for the swap: temp dirs, exact tree snapshots and a fault-injecting
//! [`FsOps`] that fails or "crashes" (panics, and refuses every later call, so nothing
//! after the crash point runs: no cleanup, no rollback) at a chosen operation.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, Once};
use std::time::SystemTime;

use molt_install::fs::{FsOps, StdFs, unique_suffix};

// ---- temp dirs --------------------------------------------------------------------------

/// A fresh directory under the system temp dir, removed on drop.
#[derive(Debug)]
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("molt-o3-{tag}-{}", unique_suffix()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        // Canonical, so paths compare equal to what the code under test computes.
        TempDir(dir.canonicalize().expect("canonical temp dir"))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---- trees ------------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq)]
pub enum Node {
    Dir,
    /// Content, and whether the owner-execute bit is set (always false off Unix).
    File(Vec<u8>, bool),
    Link(PathBuf),
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Node::Dir => write!(f, "dir"),
            Node::File(b, x) => write!(
                f,
                "{:?}{}",
                String::from_utf8_lossy(b),
                if *x { " (exec)" } else { "" }
            ),
            Node::Link(t) => write!(f, "-> {}", t.display()),
        }
    }
}

/// Everything under `root`, by relative `/`-separated path. `None` if `root` is missing.
pub type Snapshot = BTreeMap<String, Node>;

pub fn snapshot(root: &Path) -> Option<Snapshot> {
    fn go(base: &Path, dir: &Path, out: &mut Snapshot) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("read_dir")
            .map(|e| e.expect("entry").path())
            .collect();
        entries.sort();
        for p in entries {
            let rel = p
                .strip_prefix(base)
                .expect("under base")
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let meta = std::fs::symlink_metadata(&p).expect("lstat");
            if meta.file_type().is_symlink() {
                out.insert(rel, Node::Link(std::fs::read_link(&p).expect("readlink")));
            } else if meta.is_dir() {
                out.insert(rel, Node::Dir);
                go(base, &p, out);
            } else {
                out.insert(
                    rel,
                    Node::File(std::fs::read(&p).expect("read"), is_exec(&meta)),
                );
            }
        }
    }
    if std::fs::symlink_metadata(root).is_err() {
        return None;
    }
    let mut out = Snapshot::new();
    go(root, root, &mut out);
    Some(out)
}

#[cfg(unix)]
fn is_exec(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o100 != 0
}

#[cfg(not(unix))]
fn is_exec(_: &std::fs::Metadata) -> bool {
    false
}

/// A tree to write: `(relative path, content)`; a path ending in `/` is an empty dir, a
/// content starting with `->` a symlink (Unix only), a path ending in `*` an executable.
pub fn write_tree(root: &Path, spec: &[(&str, &str)]) {
    std::fs::create_dir_all(root).expect("root");
    for (rel, content) in spec {
        if let Some(dir) = rel.strip_suffix('/') {
            std::fs::create_dir_all(root.join(dir)).expect("dir");
            continue;
        }
        let (rel, exec) = match rel.strip_suffix('*') {
            Some(r) => (r, true),
            None => (*rel, false),
        };
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("parent dir");
        if let Some(target) = content.strip_prefix("->") {
            #[cfg(unix)]
            std::os::unix::fs::symlink(target, &path).expect("symlink");
            #[cfg(not(unix))]
            let _ = target;
            continue;
        }
        std::fs::write(&path, content).expect("write");
        #[cfg(unix)]
        if exec {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        #[cfg(not(unix))]
        let _ = exec;
    }
}

/// Every file (not dir) in a tree, relative and `/`-separated: the manifest of a payload.
pub fn files_of(root: &Path) -> Vec<String> {
    let mut f: Vec<String> = snapshot(root)
        .expect("tree")
        .into_iter()
        .filter(|(_, n)| *n != Node::Dir)
        .map(|(p, _)| p)
        .collect();
    f.sort();
    f
}

/// Names directly in `dir`, sorted (empty if missing).
pub fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

// ---- fault injection --------------------------------------------------------------------

/// The panic payload of an injected crash.
#[derive(Debug)]
pub struct Crash;

/// Silences the default panic message for injected crashes only.
pub fn quiet_crashes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if info.payload().downcast_ref::<Crash>().is_none() {
                default(info);
            }
        }));
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    None,
    /// Operation `n` returns an error and does nothing; later ones run normally.
    ErrorAt(usize),
    /// The process "dies" at operation `n`, before it runs.
    CrashAt(usize),
    /// The process dies halfway through operation `n`: a recursive remove or copy leaves
    /// a partial tree, an atomic write leaves its temp file.
    TornAt(usize),
}

/// One recorded call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Op {
    pub name: &'static str,
    pub path: PathBuf,
    /// The operation returns a bool and cannot fail (only crash).
    pub infallible: bool,
}

#[derive(Debug)]
pub struct FaultFs {
    inner: StdFs,
    fault: Fault,
    count: AtomicUsize,
    crashed: AtomicBool,
    pub log: Mutex<Vec<Op>>,
    /// Renames into this folder fail with `CrossesDevices` (a second volume).
    pub other_volume: Option<PathBuf>,
    /// Renames of this folder fail with `PermissionDenied` (a running app on Windows).
    pub locked: Option<PathBuf>,
    /// Every call of this operation on this path fails.
    pub fail_on: Option<(&'static str, PathBuf)>,
}

impl FaultFs {
    pub fn new(fault: Fault) -> FaultFs {
        FaultFs {
            inner: StdFs,
            fault,
            count: AtomicUsize::new(0),
            crashed: AtomicBool::new(false),
            log: Mutex::new(Vec::new()),
            other_volume: None,
            locked: None,
            fail_on: None,
        }
    }

    pub fn with_error_on(mut self, op: &'static str, path: &Path) -> FaultFs {
        self.fail_on = Some((op, path.to_path_buf()));
        self
    }

    pub fn with_locked(mut self, dir: &Path) -> FaultFs {
        self.locked = Some(dir.to_path_buf());
        self
    }

    pub fn with_other_volume(mut self, dir: &Path) -> FaultFs {
        self.other_volume = Some(dir.to_path_buf());
        self
    }

    pub fn ops(&self) -> Vec<Op> {
        self.log.lock().expect("log").clone()
    }

    pub fn crashed(&self) -> bool {
        self.crashed.load(Ordering::SeqCst)
    }

    fn die(&self) -> ! {
        self.crashed.store(true, Ordering::SeqCst);
        std::panic::panic_any(Crash)
    }

    /// Records the call and decides its fate. `Ok(Some(torn))` = crash after doing part.
    fn step(&self, name: &'static str, path: &Path, infallible: bool) -> io::Result<Option<()>> {
        if self.crashed() {
            self.die();
        }
        let i = self.count.fetch_add(1, Ordering::SeqCst);
        self.log.lock().expect("log").push(Op {
            name,
            path: path.to_path_buf(),
            infallible,
        });
        if let Some((op, p)) = &self.fail_on
            && *op == name
            && p == path
        {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        match self.fault {
            Fault::ErrorAt(n) if n == i && !infallible => {
                Err(io::Error::other(format!("injected failure at {name}")))
            }
            Fault::CrashAt(n) if n == i => self.die(),
            Fault::TornAt(n) if n == i => Ok(Some(())),
            _ => Ok(None),
        }
    }

    /// A non-fallible operation's step (crash only).
    fn check(&self, name: &'static str, path: &Path) {
        if let Ok(Some(())) = self.step(name, path, true) {
            self.die();
        }
    }
}

/// Removes about half of a tree (the first entries in sorted order), as an interrupted
/// recursive delete would.
fn remove_some(dir: &Path) {
    let mut files: Vec<PathBuf> = Vec::new();
    fn go(d: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(rd) = std::fs::read_dir(d) {
            let mut v: Vec<_> = rd.map(|e| e.expect("e").path()).collect();
            v.sort();
            for p in v {
                if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
                    go(&p, out);
                } else {
                    out.push(p);
                }
            }
        }
    }
    go(dir, &mut files);
    for f in files.iter().take(files.len().div_ceil(2)) {
        let _ = std::fs::remove_file(f);
    }
}

impl FsOps for FaultFs {
    fn exists(&self, path: &Path) -> bool {
        self.check("exists", path);
        self.inner.exists(path)
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.check("is_dir", path);
        self.inner.is_dir(path)
    }

    fn read_dir(&self, dir: &Path) -> io::Result<Vec<String>> {
        if self.step("read_dir", dir, false)?.is_some() {
            self.die();
        }
        self.inner.read_dir(dir)
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        if self.step("create_dir_all", dir, false)?.is_some() {
            self.die();
        }
        self.inner.create_dir_all(dir)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.step("rename", to, false)?.is_some() {
            self.die(); // a rename is atomic: torn = not done
        }
        if self.locked.as_deref() == Some(from) {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        if let Some(vol) = &self.other_volume
            && to.starts_with(vol) != from.starts_with(vol)
        {
            return Err(io::Error::new(
                io::ErrorKind::CrossesDevices,
                "cross-device link",
            ));
        }
        self.inner.rename(from, to)
    }

    fn remove_dir_all(&self, dir: &Path) -> io::Result<()> {
        if self.step("remove_dir_all", dir, false)?.is_some() {
            remove_some(dir);
            self.die();
        }
        self.inner.remove_dir_all(dir)
    }

    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        if self.step("remove_dir", dir, false)?.is_some() {
            self.die();
        }
        self.inner.remove_dir(dir)
    }

    fn copy_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.step("copy_file", to, false)?.is_some() {
            // A partial copy: an empty destination.
            let _ = std::fs::write(to, b"");
            self.die();
        }
        self.inner.copy_file(from, to)
    }

    fn copy_tree(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.step("copy_tree", to, false)?.is_some() {
            let _ = self.inner.copy_tree(from, to);
            remove_some(to);
            self.die();
        }
        self.inner.copy_tree(from, to)
    }

    fn walk(&self, root: &Path) -> io::Result<Vec<String>> {
        if self.step("walk", root, false)?.is_some() {
            self.die();
        }
        self.inner.walk(root)
    }

    fn make_temp_dir(&self, parent: &Path, prefix: &str) -> io::Result<PathBuf> {
        if self.step("make_temp_dir", parent, false)?.is_some() {
            self.die();
        }
        self.inner.make_temp_dir(parent, prefix)
    }

    fn create_dir(&self, dir: &Path) -> io::Result<()> {
        if self.step("create_dir", dir, false)?.is_some() {
            self.die();
        }
        self.inner.create_dir(dir)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        if self.step("remove_file", path, false)?.is_some() {
            self.die();
        }
        self.inner.remove_file(path)
    }

    fn read_file(&self, path: &Path) -> io::Result<Vec<u8>> {
        if self.step("read_file", path, false)?.is_some() {
            self.die();
        }
        self.inner.read_file(path)
    }

    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        if self.step("write_atomic", path, false)?.is_some() {
            // Died after writing the temp file, before the rename.
            let _ = std::fs::write(
                molt_install::fs::atomic_tmp_path(path),
                &bytes[..bytes.len() / 2],
            );
            self.die();
        }
        self.inner.write_atomic(path, bytes)
    }

    fn modified(&self, path: &Path) -> io::Result<SystemTime> {
        if self.step("modified", path, false)?.is_some() {
            self.die();
        }
        self.inner.modified(path)
    }

    fn sync_file(&self, path: &Path) -> io::Result<()> {
        if self.step("sync_file", path, false)?.is_some() {
            self.die();
        }
        self.inner.sync_file(path)
    }
}

/// Runs `f` against `fs`, turning an injected crash into `None`.
pub fn run_until_crash<T>(f: impl FnOnce() -> T) -> Option<T> {
    quiet_crashes();
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => Some(v),
        Err(payload) => {
            if payload.downcast_ref::<Crash>().is_some() {
                None
            } else {
                std::panic::resume_unwind(payload)
            }
        }
    }
}
pub mod scenario;
