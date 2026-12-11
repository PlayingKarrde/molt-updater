//! Everything OS-specific, behind one trait.
//!
//! Installed-app inventory, running-process checks, closing and launching apps,
//! opening installers with the platform's own authorization prompt, and macOS bundle
//! extraction and verification. Each parser is a pure `&str -> records` function, so
//! the whole platform matrix is testable from any host; only the call that produces
//! the input needs the real OS.
//!
//! Reference: git-updater `src/detect.js` and `src/platform/*` at `e91c02d`.
//! See `docs/PLAN.md` WP-S4, S9, S10 and O4, and `docs/ARCHITECTURE.md` § Traits.
//!
//! Rules every implementation keeps (PLAN §2): no shell and no self-elevation; every
//! subprocess is a signed system tool started with an argv array; nothing is executed from
//! the system temp dir.

use std::future::Future;
use std::path::Path;
use std::time::Duration;

use molt_core::MoltError;
use molt_core::assets::InstallerCommand;
use molt_core::host::HostInfo;
use molt_core::inventory::{InventoryRecord, LaunchTarget, ProcessRecord};

pub mod detect;
#[cfg(target_os = "linux")]
mod linux;
pub mod open_target;
pub mod parse;
pub mod win;

#[cfg(target_os = "linux")]
pub use linux::{LinuxConfig, LinuxPlatform, LinuxPlatform as Native, Tools};

/// The platform this binary was built for: S9's `WindowsPlatform` on Windows, S10's
/// `LinuxPlatform` on Linux (re-exported above), and a stub until O4 on macOS.
#[cfg(windows)]
pub type Native = win::WindowsPlatform;

/// How thorough an inventory scan is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryScope {
    /// What the check/update path needs: registry hives, Info.plist reads, dpkg status +
    /// rpm/flatpak/snap. Seconds at most, once per batch (PLAN §5.3, P1).
    Fast,
    /// Scan this PC: may also use slow sources (macOS `system_profiler`).
    Full,
}

/// Result of [`Platform::extract_bundle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extracted {
    /// The platform unpacked it (macOS `.dmg`/`.zip` via `hdiutil`/`ditto`).
    Handled,
    /// Not this platform's business; `molt-install`'s generic extractors take it.
    NotHandled,
}

/// Result of [`Platform::verify_bundle`]: the differential signature check (macOS).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleCheck {
    /// No bundle in the directory: nothing to check.
    NoBundle,
    Valid,
    Invalid {
        app: String,
        reason: String,
    },
}

/// The exit of a subprocess started by [`Platform::run`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessExit {
    /// `None` if killed by a signal or timed out.
    pub code: Option<i32>,
    pub timed_out: bool,
    /// The spawn itself was refused for lack of elevation (Windows `requireAdministrator`).
    pub needs_elevation: bool,
}

/// The OS seam. One implementation per OS ([`Native`]), plus fakes in tests.
///
/// Every IO method is async and returns a `Send` future so the engine can run it on the
/// multi-thread runtime. The trait is not object-safe by design; the engine is generic over
/// it, so there is no boxing on the hot path.
///
/// Name matching is NOT here: implementations return raw records and callers match with
/// `molt_core::inventory`, so the matching rules are host-independent. Waiting loops (close
/// the app, then poll until it exits) are the engine's, on its clock.
pub trait Platform: Send + Sync + 'static {
    /// OS, arch and (Linux) `/etc/os-release`, read once at construction.
    fn host(&self) -> &HostInfo;

    /// Every installed app. The engine caches the result per batch (single-flight).
    fn installed_apps(
        &self,
        scope: InventoryScope,
    ) -> impl Future<Output = Result<Vec<InventoryRecord>, MoltError>> + Send;

    /// Inventory entries that may match one app, cheaply: one registry subtree, one package
    /// query. Used to poll while an installer window is open (P6). The default does a full
    /// fast scan, which is correct but slow; implementations should override it.
    fn probe_installed(
        &self,
        needle: &str,
    ) -> impl Future<Output = Result<Vec<InventoryRecord>, MoltError>> + Send {
        let os = self.host().os;
        let needle = needle.to_owned();
        async move {
            let all = self.installed_apps(InventoryScope::Fast).await?;
            Ok(molt_core::inventory::matching(&all, &needle, os)
                .into_iter()
                .cloned()
                .collect())
        }
    }

    fn running_processes(
        &self,
    ) -> impl Future<Output = Result<Vec<ProcessRecord>, MoltError>> + Send;

    /// Ask a process to exit (WM_CLOSE / SIGTERM), or kill it when `force`. Best effort.
    ///
    /// `process` is a record from [`Platform::running_processes`]. A pid is only a name for
    /// a process while it lives: once it exits the number can go to a stranger, and a force
    /// kill must never reach that one (D8-F22). So when the record carries a start time
    /// ([`ProcessRecord::started_at`]) it is compared with the live process under that pid,
    /// and a process that started at another time counts as already gone: nothing is sent
    /// and the result is `Ok`. Windows checks and terminates through one handle, and Linux
    /// through one pidfd, so no reuse can slip in between. A record with no start time is
    /// signalled by pid alone. Pids that are never signalled (0, 1, 4, Molt itself) are an
    /// `Err`.
    fn signal_process(
        &self,
        process: &ProcessRecord,
        force: bool,
    ) -> impl Future<Output = Result<(), MoltError>> + Send;

    /// Where to launch an installed app from when its inventory row has no path (Linux
    /// packages list packages, not programs). `None` when nothing is found.
    fn launch_target_for(
        &self,
        record: &InventoryRecord,
    ) -> impl Future<Output = Result<Option<LaunchTarget>, MoltError>> + Send;

    /// Launch a program or bundle the way the desktop would (ShellExecute, `open`, a Linux
    /// `.desktop` launcher, never `xdg-open` on a `.desktop` file).
    fn launch(&self, target: &Path) -> impl Future<Output = Result<(), MoltError>> + Send;

    /// Open a folder or a URL with the desktop's default handler.
    fn open(&self, target: &str) -> impl Future<Output = Result<(), MoltError>> + Send;

    /// Open an installer in its own window with the platform's normal authorization prompt
    /// (ShellExecute for UAC, `msiexec /i` with UI, Installer.app, the desktop's package
    /// installer). Returns once the window is open, not when it finishes.
    fn open_installer(&self, file: &Path) -> impl Future<Output = Result<(), MoltError>> + Send;

    /// Run a signed system tool or a downloaded installer silently, argv only, no shell.
    fn run(
        &self,
        command: &InstallerCommand,
        timeout: Duration,
    ) -> impl Future<Output = Result<ProcessExit, MoltError>> + Send;

    /// Unpack an archive the platform must handle itself (macOS `.dmg`/`.zip`, so bundles
    /// keep symlinks, modes and signatures). Errors include `DmgContainsPkg` and
    /// `InstallerNeedsWindow { LicenceAgreement }`.
    fn extract_bundle(
        &self,
        archive: &Path,
        dest: &Path,
    ) -> impl Future<Output = Result<Extracted, MoltError>> + Send;

    /// `codesign --verify --strict` on every `.app` directly in `dir` (macOS); `NoBundle`
    /// elsewhere. Used differentially: only valid-before, invalid-after is damage.
    fn verify_bundle(
        &self,
        dir: &Path,
    ) -> impl Future<Output = Result<BundleCheck, MoltError>> + Send;
}

/// The macOS platform: a placeholder until O4. Windows (S9) and Linux (S10) have real
/// implementations, wired to [`Native`] above.
#[cfg(target_os = "macos")]
#[derive(Debug)]
pub struct Native {
    host: HostInfo,
}

#[cfg(target_os = "macos")]
impl Native {
    /// Reads the host facts (arch, `/etc/os-release`) once.
    pub fn new() -> Result<Self, MoltError> {
        todo!("O4")
    }
}

// Signatures are the O1 contract; bodies are `todo!()` until O4.
#[cfg(target_os = "macos")]
#[allow(unused_variables)]
impl Platform for Native {
    fn host(&self) -> &HostInfo {
        &self.host
    }

    async fn installed_apps(
        &self,
        scope: InventoryScope,
    ) -> Result<Vec<InventoryRecord>, MoltError> {
        todo!()
    }

    async fn running_processes(&self) -> Result<Vec<ProcessRecord>, MoltError> {
        todo!()
    }

    async fn signal_process(&self, process: &ProcessRecord, force: bool) -> Result<(), MoltError> {
        todo!()
    }

    async fn launch_target_for(
        &self,
        record: &InventoryRecord,
    ) -> Result<Option<LaunchTarget>, MoltError> {
        todo!()
    }

    async fn launch(&self, target: &Path) -> Result<(), MoltError> {
        todo!()
    }

    async fn open(&self, target: &str) -> Result<(), MoltError> {
        todo!()
    }

    async fn open_installer(&self, file: &Path) -> Result<(), MoltError> {
        todo!()
    }

    async fn run(
        &self,
        command: &InstallerCommand,
        timeout: Duration,
    ) -> Result<ProcessExit, MoltError> {
        todo!()
    }

    async fn extract_bundle(&self, archive: &Path, dest: &Path) -> Result<Extracted, MoltError> {
        todo!()
    }

    async fn verify_bundle(&self, dir: &Path) -> Result<BundleCheck, MoltError> {
        todo!()
    }
}
