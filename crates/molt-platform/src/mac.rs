//! The macOS [`Platform`] (WP-O4), a port of git-updater `src/platform/mac.js`.
//!
//! Every subprocess is one of Apple's tools, by absolute path, with an argv array: never a
//! shell and never a self-elevation. A `.pkg` that needs an administrator goes to
//! Installer.app, which asks for itself.
//!
//! | What | How |
//! |---|---|
//! | Inventory, fast | `Info.plist` of each bundle in the Applications folders ([`inventory`]) |
//! | Inventory, full (Scan this Mac) | `system_profiler SPApplicationsDataType`, else the fast scan |
//! | Processes | `ps`, plus `proc_pidinfo` for the start time |
//! | Archives and signatures | `ditto`, `hdiutil`, `codesign` ([`bundle`]) |
//!
//! Behaviour described as measured was measured on macOS 27.0.1, Apple silicon.

mod bundle;
mod ffi;
mod guard;
mod inventory;

use std::ffi::OsStr;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use molt_core::MoltError;
use molt_core::assets::InstallerCommand;
use molt_core::assets::appfilter::app_dirs;
use molt_core::host::{Arch, HostInfo, Os};
use molt_core::inventory::{InventoryRecord, LaunchTarget, ProcessRecord, name_matches};

use crate::parse::{macos_stderr_reason, macos_system_profiler, unix_ps};
use crate::unix_exec::{Finished, capture, run_quiet};
use crate::{BundleCheck, Extracted, InventoryScope, Platform, ProcessExit};

const OPEN: &str = "/usr/bin/open";
const PS: &str = "/bin/ps";
const INSTALLER: &str = "/usr/sbin/installer";
const SYSTEM_PROFILER: &str = "/usr/sbin/system_profiler";

/// Where the macOS platform looks, and how long it waits. [`MacConfig::system`] is the real
/// machine; tests build their own.
#[derive(Debug, Clone)]
pub struct MacConfig {
    /// `/Applications` and `~/Applications`.
    pub app_dirs: Vec<PathBuf>,
    /// `system_profiler` (git-updater: 120 s; measured 4 s).
    pub scan_timeout: Duration,
    /// `ps` and `open`.
    pub tool_timeout: Duration,
    /// Each `ditto`, `hdiutil attach` and `codesign` (git-updater: 10 min).
    pub copy_timeout: Duration,
}

impl MacConfig {
    pub fn system() -> Self {
        let home = std::env::var("HOME").unwrap_or_default();
        let mut dirs: Vec<PathBuf> = app_dirs(&home).into_iter().map(PathBuf::from).collect();
        if home.is_empty() {
            dirs.truncate(1);
        }
        MacConfig {
            app_dirs: dirs,
            scan_timeout: Duration::from_secs(120),
            tool_timeout: Duration::from_secs(60),
            copy_timeout: Duration::from_secs(10 * 60),
        }
    }
}

impl Default for MacConfig {
    fn default() -> Self {
        Self::system()
    }
}

/// The macOS [`Platform`]. Also exported as `Native` when built for macOS.
#[derive(Debug)]
pub struct MacPlatform {
    host: HostInfo,
    cfg: MacConfig,
}

impl MacPlatform {
    /// The real machine.
    pub fn new() -> Result<Self, MoltError> {
        Ok(Self::with_config(
            host_info(std::env::consts::ARCH)?,
            MacConfig::system(),
        ))
    }

    /// For tests: explicit host, folders and limits.
    pub fn with_config(host: HostInfo, cfg: MacConfig) -> Self {
        MacPlatform { host, cfg }
    }

    /// Read the bundles off the async threads.
    async fn scan(
        &self,
        wanted: impl Fn(&str) -> bool + Send + 'static,
    ) -> Result<Vec<InventoryRecord>, MoltError> {
        let dirs = self.cfg.app_dirs.clone();
        blocking("list apps", move || inventory::scan(&dirs, wanted)).await
    }

    /// `open <target>`, reporting what it says when it refuses. It returns once the request
    /// is handed over, so one still running at the limit counts as started.
    async fn open_with_desktop(&self, op: &str, target: &OsStr) -> Result<(), MoltError> {
        let shown = target.to_string_lossy();
        match capture(OPEN, &[target], self.cfg.tool_timeout).await {
            Ok(done) if done.timed_out || done.code == Some(0) => Ok(()),
            Ok(done) => {
                let reason = macos_stderr_reason(&String::from_utf8_lossy(&done.stderr), "open")
                    .unwrap_or_else(|| "macOS couldn't open it".to_owned());
                Err(io_error(op, &shown, &reason))
            }
            Err(e) => Err(io_error(op, &shown, &format!("couldn't start open: {e}"))),
        }
    }
}

impl Platform for MacPlatform {
    fn host(&self) -> &HostInfo {
        &self.host
    }

    async fn installed_apps(
        &self,
        scope: InventoryScope,
    ) -> Result<Vec<InventoryRecord>, MoltError> {
        if scope == InventoryScope::Full {
            let args = ["SPApplicationsDataType", "-json"];
            if let Ok(done) = capture(SYSTEM_PROFILER, &args, self.cfg.scan_timeout).await {
                let dirs: Vec<String> = self
                    .cfg
                    .app_dirs
                    .iter()
                    .map(|d| d.to_string_lossy().into_owned())
                    .collect();
                let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
                let rows = macos_system_profiler(&done.stdout_if_ok(), &dirs);
                // Nothing at all means Spotlight is off, not that nothing is installed.
                if !rows.is_empty() {
                    return Ok(rows);
                }
            }
        }
        self.scan(|_| true).await
    }

    /// Opens only the bundles whose name matches.
    fn probe_installed(
        &self,
        needle: &str,
    ) -> impl Future<Output = Result<Vec<InventoryRecord>, MoltError>> + Send {
        let needle = needle.to_owned();
        self.scan(move |name| name_matches(name, &needle, Os::Macos))
    }

    async fn running_processes(&self) -> Result<Vec<ProcessRecord>, MoltError> {
        let failed = |detail: &str| io_error("list processes", PS, detail);
        let done = capture(PS, &["-Ao", "pid=,comm="], self.cfg.tool_timeout)
            .await
            .map_err(|e| failed(&e.to_string()))?;
        // An empty list would read as "the app isn't running", which is the only thing
        // that stops a swap under a running app here: a rename of its folder succeeds.
        if done.code != Some(0) {
            return Err(failed("ps didn't answer"));
        }
        let mut processes = unix_ps(&String::from_utf8_lossy(&done.stdout));
        for p in &mut processes {
            p.started_at = ffi::process_start_time(p.pid);
        }
        Ok(processes)
    }

    async fn signal_process(&self, process: &ProcessRecord, force: bool) -> Result<(), MoltError> {
        send_signal(process, force)
    }

    /// Every record is a bundle and carries its path.
    async fn launch_target_for(
        &self,
        record: &InventoryRecord,
    ) -> Result<Option<LaunchTarget>, MoltError> {
        Ok(record
            .path
            .clone()
            .filter(|p| !p.is_empty())
            .map(|path| LaunchTarget {
                path: Some(path),
                location: None,
            }))
    }

    async fn launch(&self, target: &Path) -> Result<(), MoltError> {
        let real = guard::startable(target, &guard::temp_dirs())
            .map_err(|why| io_error("launch", &target.to_string_lossy(), &why))?;
        self.open_with_desktop("launch", real.as_os_str()).await
    }

    /// D8-F22: an `http`/`https` address or a path that exists. That rule also refuses a
    /// leading `-`, so the target is never an option to `open`.
    async fn open(&self, target: &str) -> Result<(), MoltError> {
        if let Err(why) = crate::open_target::check_open_target(target) {
            return Err(io_error("open", target, why));
        }
        self.open_with_desktop("open", OsStr::new(target)).await
    }

    /// Installer.app for a `.pkg`; it asks for the administrator password itself.
    async fn open_installer(&self, file: &Path) -> Result<(), MoltError> {
        let failed = |why: &str| io_error("open installer", &file.to_string_lossy(), why);
        if !guard::is_installer_file(file) {
            return Err(failed("only installer packages and disk images are opened"));
        }
        let real = guard::startable(file, &guard::temp_dirs()).map_err(|why| failed(&why))?;
        self.open_with_desktop("open installer", real.as_os_str())
            .await
    }

    /// `/usr/sbin/installer`, as the current user.
    ///
    /// It writes to system locations, so unelevated it normally fails: measured, exit 1 and
    /// "Must be run as root to install this package". The same exit 1 means a bad package,
    /// so [`ProcessExit::needs_elevation`] is set for any failure and the caller reopens the
    /// package in Installer.app, which says what is wrong if it isn't the password.
    async fn run(
        &self,
        command: &InstallerCommand,
        timeout: Duration,
    ) -> Result<ProcessExit, MoltError> {
        let failed = |why: &str| io_error("run", &command.program, why);
        if !guard::is_apple_installer(&command.program) {
            return Err(failed("only .pkg installers can run on macOS"));
        }
        let package = guard::package_of(command).ok_or_else(|| failed("no package to install"))?;
        guard::startable(package, &guard::temp_dirs()).map_err(|why| failed(&why))?;
        match run_quiet(OsStr::new(INSTALLER), &command.args, timeout).await {
            Ok(Finished::TimedOut) => Ok(ProcessExit {
                code: None,
                timed_out: true,
                needs_elevation: false,
            }),
            Ok(Finished::Exited(status)) => Ok(ProcessExit {
                code: status.code(),
                timed_out: false,
                needs_elevation: !status.success(),
            }),
            Err(e) => Err(failed(&format!("couldn't start it: {e}"))),
        }
    }

    async fn extract_bundle(&self, archive: &Path, dest: &Path) -> Result<Extracted, MoltError> {
        bundle::extract(archive, dest, self.cfg.copy_timeout).await
    }

    async fn verify_bundle(&self, dir: &Path) -> Result<BundleCheck, MoltError> {
        Ok(bundle::verify(dir, self.cfg.copy_timeout).await)
    }
}

/// The host, from the architecture Molt was **built** for: an x64 build under Rosetta keeps
/// asking for x64 downloads.
fn host_info(arch: &str) -> Result<HostInfo, MoltError> {
    let arch = match arch {
        "x86_64" => Arch::X64,
        "aarch64" => Arch::Arm64,
        other => {
            return Err(MoltError::Internal {
                detail: format!("unsupported CPU architecture {other}"),
            });
        }
    };
    Ok(HostInfo {
        os: Os::Macos,
        arch,
        os_release: None,
    })
}

/// One signal to the process that was listed, not to a stranger that has its pid now
/// (D8-F22). macOS has no pidfd, so the start time is compared immediately before the
/// signal: a pid would have to be freed and handed out again between two system calls.
fn send_signal(process: &ProcessRecord, force: bool) -> Result<(), MoltError> {
    use rustix::io::Errno;
    use rustix::process::{Pid, Signal, kill_process};
    let failed = |why: &str| io_error("signal", &process.pid.to_string(), why);
    // 0 and negative ids mean a whole group, 1 is launchd, and Molt never closes itself.
    let target = i32::try_from(process.pid)
        .ok()
        .filter(|p| *p > 1 && p.unsigned_abs() != std::process::id())
        .and_then(Pid::from_raw)
        .ok_or_else(|| failed("not a process id Molt will signal"))?;
    if process
        .started_at
        .is_some_and(|listed| ffi::process_start_time(process.pid) != Some(listed))
    {
        return Ok(()); // already gone
    }
    let signal = if force { Signal::KILL } else { Signal::TERM };
    match kill_process(target, signal) {
        Ok(()) | Err(Errno::SRCH) => Ok(()),
        Err(e) => Err(failed(&e.to_string())),
    }
}

async fn blocking<T: Send + 'static>(
    op: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, MoltError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| io_error(op, "", &e.to_string()))
}

fn io_error(op: &str, path: &str, detail: &str) -> MoltError {
    MoltError::Io {
        op: op.to_owned(),
        path: path.to_owned(),
        detail: detail.to_owned(),
    }
}

#[cfg(test)]
mod tests;
