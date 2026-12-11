//! Shared helpers for the `molt-install` tests: fixtures, a tar writer, a fake `Platform`,
//! and a tiny `block_on`. Nothing here reads the host's platform, arch or release.
#![allow(dead_code)]

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use molt_core::MoltError;
use molt_core::assets::InstallerCommand;
use molt_core::host::{Arch, HostInfo, Os};
use molt_core::inventory::{InventoryRecord, LaunchTarget, ProcessRecord};
use molt_platform::{BundleCheck, Extracted, InventoryScope, Platform, ProcessExit};
use serde_json::Value;

// ---- fixtures ---------------------------------------------------------------------------

pub fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

pub fn load(rel: &str) -> Value {
    let path = fixtures_dir().join(rel);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

pub fn cases(fixture: &Value) -> &Vec<Value> {
    fixture["cases"].as_array().expect("cases")
}

/// The number of cases `fixtures/index.json` lists for a fixture file.
pub fn index_cases(rel: &str) -> usize {
    let index = load("index.json");
    let entry = index["fixtures"]
        .as_array()
        .expect("index.fixtures")
        .iter()
        .find(|f| f["path"] == rel)
        .unwrap_or_else(|| panic!("{rel} is not in fixtures/index.json"));
    entry["cases"].as_u64().expect("cases") as usize
}

/// A run must have executed exactly the cases the index lists; a loop over an empty or
/// truncated fixture would otherwise pass.
pub fn assert_count(rel: &str, fixture: &Value, executed: usize) {
    let listed = index_cases(rel);
    assert_eq!(cases(fixture).len(), listed, "{rel}: file vs index.json");
    assert_eq!(executed, listed, "{rel}: cases executed vs index.json");
    assert!(executed > 0, "{rel}: nothing was executed");
}

// ---- async ------------------------------------------------------------------------------

/// Run a future that never really waits (the fake platform answers immediately).
pub fn block_on<F: Future>(fut: F) -> F::Output {
    let mut fut = std::pin::pin!(fut);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

// ---- a minimal tar writer, so the fixtures are real archives -----------------------------

const BLOCK: usize = 512;

#[derive(Clone, Debug)]
pub struct TarEntry {
    pub name: String,
    pub body: Option<Vec<u8>>,
    pub mode: u32,
    pub kind: u8,
    pub linkname: String,
}

impl TarEntry {
    fn new(name: &str, kind: u8, mode: u32) -> Self {
        TarEntry {
            name: name.to_owned(),
            body: None,
            mode,
            kind,
            linkname: String::new(),
        }
    }
    pub fn file(name: &str, body: &str, mode: u32) -> Self {
        TarEntry {
            body: Some(body.as_bytes().to_vec()),
            ..Self::new(name, b'0', mode)
        }
    }
    pub fn dir(name: &str, mode: u32) -> Self {
        Self::new(name, b'5', mode)
    }
    pub fn symlink(name: &str, linkname: &str) -> Self {
        TarEntry {
            linkname: linkname.to_owned(),
            ..Self::new(name, b'2', 0o777)
        }
    }
    pub fn hardlink(name: &str, linkname: &str) -> Self {
        TarEntry {
            linkname: linkname.to_owned(),
            ..Self::new(name, b'1', 0o644)
        }
    }
    /// Any entry type with a body, e.g. `L` (GNU long name) or `x` (pax).
    pub fn special(name: &str, kind: u8, body: &[u8]) -> Self {
        TarEntry {
            body: Some(body.to_vec()),
            ..Self::new(name, kind, 0o644)
        }
    }
}

fn put(h: &mut [u8; BLOCK], off: usize, len: usize, bytes: &[u8]) {
    let n = bytes.len().min(len);
    h[off..off + n].copy_from_slice(&bytes[..n]);
}

fn header(e: &TarEntry, size: usize) -> [u8; BLOCK] {
    let mut h = [0u8; BLOCK];
    put(&mut h, 0, 100, e.name.as_bytes());
    put(&mut h, 100, 8, format!("{:07o}\0", e.mode).as_bytes());
    put(&mut h, 108, 8, b"0000000\0");
    put(&mut h, 116, 8, b"0000000\0");
    put(&mut h, 124, 12, format!("{size:011o}\0").as_bytes());
    put(&mut h, 136, 12, b"00000000000\0");
    put(&mut h, 148, 8, b"        ");
    h[156] = e.kind;
    put(&mut h, 157, 100, e.linkname.as_bytes());
    put(&mut h, 257, 6, b"ustar\0");
    put(&mut h, 263, 2, b"00");
    let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
    put(&mut h, 148, 8, format!("{sum:06o}\0 ").as_bytes());
    h
}

pub fn make_tar(entries: &[TarEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    for e in entries {
        let body = e.body.clone().unwrap_or_default();
        out.extend_from_slice(&header(e, body.len()));
        if !body.is_empty() {
            out.extend_from_slice(&body);
            out.resize(out.len() + (BLOCK - body.len() % BLOCK) % BLOCK, 0);
        }
    }
    out.resize(out.len() + BLOCK * 2, 0); // end-of-archive
    out
}

pub fn gzip(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

pub fn bzip(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut enc = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

pub fn xz(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut enc =
        lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

// ---- symlink support --------------------------------------------------------------------

/// Windows only allows symlink creation with Developer Mode or elevation, so the symlink
/// tests probe for it rather than assuming either way.
pub fn can_symlink() -> bool {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("t");
    std::fs::write(&target, "x").unwrap();
    let link = dir.path().join("probe");
    #[cfg(unix)]
    let ok = std::os::unix::fs::symlink(&target, &link).is_ok();
    #[cfg(windows)]
    let ok = std::os::windows::fs::symlink_file(&target, &link).is_ok();
    #[cfg(not(any(unix, windows)))]
    let ok = false;
    symlink_probe_verdict(ok, std::env::var_os("CI").is_some())
}

/// R2 F9: where symlinks can't be made, the symlink tests skip. On CI that would make them
/// pass without testing anything, so there it is a failure instead.
pub fn symlink_probe_verdict(can: bool, on_ci: bool) -> bool {
    assert!(
        can || !on_ci,
        "this CI runner can't create symlinks, so the symlink tests would pass without \
         running; enable symlink creation on the runner"
    );
    can
}

#[cfg(unix)]
pub fn make_dir_symlink(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
pub fn make_dir_symlink(target: &Path, link: &Path) {
    std::os::windows::fs::symlink_dir(target, link).unwrap();
}

#[cfg(not(any(unix, windows)))]
pub fn make_dir_symlink(_target: &Path, _link: &Path) {
    unreachable!("guarded by can_symlink")
}

/// The Unix permission bits of a file, where the OS has them.
#[cfg(unix)]
pub fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

pub fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

// ---- a fake Platform --------------------------------------------------------------------

type BundleHook = Box<dyn Fn(&Path, &Path) -> Result<Extracted, MoltError> + Send + Sync>;
type VerifyHook = Box<dyn Fn(&Path) -> Result<BundleCheck, MoltError> + Send + Sync>;

/// Everything pinned: the host is whatever the test says, `run` answers with the configured
/// exit and records what it was asked, `extract_bundle` is a hook.
pub struct FakePlatform {
    host: HostInfo,
    pub exit: Mutex<ProcessExit>,
    pub ran: Mutex<Vec<(InstallerCommand, Duration)>>,
    pub bundle: BundleHook,
    /// `verify_bundle`; `NoBundle` unless a test sets it.
    pub verify: VerifyHook,
}

impl std::fmt::Debug for FakePlatform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakePlatform").finish_non_exhaustive()
    }
}

pub fn exit_code(code: i32) -> ProcessExit {
    ProcessExit {
        code: Some(code),
        timed_out: false,
        needs_elevation: false,
    }
}

impl FakePlatform {
    pub fn new(os: Os) -> Self {
        FakePlatform {
            host: HostInfo {
                os,
                arch: Arch::X64,
                os_release: None,
            },
            exit: Mutex::new(exit_code(0)),
            ran: Mutex::new(Vec::new()),
            bundle: Box::new(|_, _| Ok(Extracted::NotHandled)),
            verify: Box::new(|_| Ok(BundleCheck::NoBundle)),
        }
    }
}

impl Platform for FakePlatform {
    fn host(&self) -> &HostInfo {
        &self.host
    }
    async fn installed_apps(&self, _: InventoryScope) -> Result<Vec<InventoryRecord>, MoltError> {
        unreachable!()
    }
    async fn running_processes(&self) -> Result<Vec<ProcessRecord>, MoltError> {
        unreachable!()
    }
    async fn signal_process(&self, _: &ProcessRecord, _: bool) -> Result<(), MoltError> {
        unreachable!()
    }
    async fn launch_target_for(
        &self,
        _: &InventoryRecord,
    ) -> Result<Option<LaunchTarget>, MoltError> {
        unreachable!()
    }
    async fn launch(&self, _: &Path) -> Result<(), MoltError> {
        unreachable!()
    }
    async fn open(&self, _: &str) -> Result<(), MoltError> {
        unreachable!()
    }
    async fn open_installer(&self, _: &Path) -> Result<(), MoltError> {
        unreachable!()
    }
    async fn run(
        &self,
        command: &InstallerCommand,
        timeout: Duration,
    ) -> Result<ProcessExit, MoltError> {
        self.ran.lock().unwrap().push((command.clone(), timeout));
        Ok(self.exit.lock().unwrap().clone())
    }
    async fn extract_bundle(&self, archive: &Path, dest: &Path) -> Result<Extracted, MoltError> {
        (self.bundle)(archive, dest)
    }
    async fn verify_bundle(&self, dir: &Path) -> Result<BundleCheck, MoltError> {
        (self.verify)(dir)
    }
}
