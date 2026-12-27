//! The Linux [`Platform`] (WP-S10), a port of git-updater `src/platform/linux.js` and the
//! Linux halves of `src/install.js`, `src/runner.js` and `electron/main.js`.
//!
//! Every parser is `crate::parse`'s; this module only produces their input and starts
//! processes. Every subprocess is a system tool started with an argv array: never a shell,
//! never a self-elevation (no `pkexec`, no `sudo`; git-updater has none either, a `.deb` or
//! `.rpm` that needs root goes to the desktop's own installer window).
//!
//! # Where the inventory comes from
//!
//! | Source  | How                                                        | Parser |
//! |---------|------------------------------------------------------------|--------|
//! | dpkg    | reads `/var/lib/dpkg/status` (no `dpkg-query` subprocess)  | `linux_dpkg_status` |
//! | rpm     | `rpm -qa --qf '%{NAME}\t%{VERSION}\n'`                     | `linux_rpm` |
//! | flatpak | `flatpak list --app --columns=name,version`                | `linux_flatpak` |
//! | snap    | `snap list`                                                | `linux_snap` |
//!
//! The four are queried at once and concatenated in that order. A tool that is not
//! installed, exits non-zero or hangs past its timeout contributes nothing, and is not an
//! error: an Ubuntu machine gives dpkg and snap, a Fedora one rpm and flatpak.
//!
//! One call is one scan. [`LinuxPlatform`] keeps no cache (the engine caches per batch), and
//! nothing here scans per app.
//!
//! # Processes
//!
//! Read from `/proc/<pid>/comm`, not from `ps`. It is the same data (`ps -eo pid=,comm=`
//! prints the kernel's `comm`, cut to 15 characters), without a subprocess, and without
//! depending on `ps`: the `fedora` container image CI runs in does not ship procps. The
//! rows are rendered as `ps` lines and handed to `parse::unix_ps`, so the name rules stay
//! the parser's.
//!
//! # Signals
//!
//! [`Platform::signal_process`] sends one signal: `SIGTERM`, or `SIGKILL` when `force`.
//! The wait between them is the engine's (see the trait's docs), on its clock.
//!
//! A listed process carries its start time, field 22 of `/proc/<pid>/stat` (D8-F22). Before
//! signalling, Molt opens a pidfd for the pid, reads the start time of the process that has
//! it, and signals through the pidfd only if it is the one that was listed. A pid reused by
//! a stranger since then is treated as already gone, and the pidfd keeps the check and the
//! signal on one process. Where `pidfd_open` isn't available (Linux before 5.3) the check is
//! made just before `kill(2)`, which leaves a window of microseconds.

use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use molt_core::MoltError;
use molt_core::assets::InstallerCommand;
use molt_core::host::{Arch, Flavor, HostInfo, Os};
use molt_core::inventory::{InventoryRecord, LaunchTarget, ProcessRecord};

use crate::parse::{
    js_trim, linux_dpkg_status, linux_flatpak, linux_launch_target, linux_rpm, linux_snap,
    os_release, unix_ps,
};
use crate::{BundleCheck, Extracted, InventoryScope, Platform, ProcessExit};

use crate::unix_exec::{Finished, capture, run_quiet, spawn_detached, start_and_check};

/// The names of the tools Molt starts, looked up on `PATH`. Tests point them at fakes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tools {
    pub dpkg: String,
    pub rpm: String,
    pub flatpak: String,
    pub snap: String,
    pub xdg_open: String,
    pub gio: String,
    pub gtk_launch: String,
}

impl Default for Tools {
    fn default() -> Self {
        let own = |s: &str| s.to_owned();
        Tools {
            dpkg: own("dpkg"),
            rpm: own("rpm"),
            flatpak: own("flatpak"),
            snap: own("snap"),
            xdg_open: own("xdg-open"),
            gio: own("gio"),
            gtk_launch: own("gtk-launch"),
        }
    }
}

/// Where the Linux platform reads from, and how long it waits. [`LinuxConfig::system`] is
/// the real machine; tests build their own.
#[derive(Debug, Clone)]
pub struct LinuxConfig {
    /// dpkg's database of installed packages.
    pub dpkg_status: PathBuf,
    /// The procfs mount.
    pub proc_dir: PathBuf,
    /// Where Flatpak exports `.desktop` entries (system, then the user's).
    pub flatpak_desktop_dirs: Vec<PathBuf>,
    /// Where snapd exports `.desktop` entries.
    pub snap_desktop_dirs: Vec<PathBuf>,
    pub tools: Tools,
    /// Each inventory subprocess (git-updater: 60 s).
    pub inventory_timeout: Duration,
    /// `gio launch` and `gtk-launch` (git-updater: 10 s).
    pub launcher_timeout: Duration,
    /// How long `xdg-open` gets to fail before it counts as started.
    pub open_wait: Duration,
}

impl LinuxConfig {
    /// The real machine: system paths, tools from `PATH`.
    pub fn system() -> Self {
        let mut flatpak = vec![PathBuf::from("/var/lib/flatpak/exports/share/applications")];
        if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
            flatpak.push(Path::new(&home).join(".local/share/flatpak/exports/share/applications"));
        }
        LinuxConfig {
            dpkg_status: PathBuf::from("/var/lib/dpkg/status"),
            proc_dir: PathBuf::from("/proc"),
            flatpak_desktop_dirs: flatpak,
            snap_desktop_dirs: vec![PathBuf::from("/var/lib/snapd/desktop/applications")],
            tools: Tools::default(),
            inventory_timeout: Duration::from_secs(60),
            launcher_timeout: Duration::from_secs(10),
            open_wait: Duration::from_secs(10),
        }
    }
}

impl Default for LinuxConfig {
    fn default() -> Self {
        Self::system()
    }
}

/// The Linux [`Platform`]. Also exported as `Native` when built for Linux.
#[derive(Debug)]
pub struct LinuxPlatform {
    host: HostInfo,
    cfg: LinuxConfig,
}

impl LinuxPlatform {
    /// Reads the host facts (arch, `/etc/os-release`) once, and uses the system paths.
    pub fn new() -> Result<Self, MoltError> {
        let text = std::fs::read_to_string("/etc/os-release").ok();
        let host = host_info(std::env::consts::ARCH, text.as_deref())?;
        Ok(Self::with_config(host, LinuxConfig::system()))
    }

    /// For tests and the engine's fakes: explicit host, paths and tools.
    pub fn with_config(host: HostInfo, cfg: LinuxConfig) -> Self {
        LinuxPlatform { host, cfg }
    }

    /// Stdout of an inventory tool, or `""` for any failure.
    async fn tool_stdout(&self, program: &str, args: &[&str]) -> String {
        match capture(program, args, self.cfg.inventory_timeout).await {
            Ok(done) => done.stdout_if_ok(),
            Err(_) => String::new(),
        }
    }

    async fn dpkg_records(&self) -> Vec<InventoryRecord> {
        match tokio::fs::read(&self.cfg.dpkg_status).await {
            Ok(bytes) => linux_dpkg_status(&String::from_utf8_lossy(&bytes)),
            Err(_) => Vec::new(),
        }
    }

    async fn rpm_records(&self) -> Vec<InventoryRecord> {
        let out = self
            .tool_stdout(
                &self.cfg.tools.rpm,
                &["-qa", "--qf", "%{NAME}\\t%{VERSION}\\n"],
            )
            .await;
        linux_rpm(&out)
    }

    async fn flatpak_records(&self) -> Vec<InventoryRecord> {
        let args = ["list", "--app", "--columns=name,version"];
        linux_flatpak(&self.tool_stdout(&self.cfg.tools.flatpak, &args).await)
    }

    async fn snap_records(&self) -> Vec<InventoryRecord> {
        linux_snap(&self.tool_stdout(&self.cfg.tools.snap, &["list"]).await)
    }

    /// The `.desktop` files a Flatpak or Snap exports into `dirs`, as `dir/file` paths.
    async fn exported_desktop_files(dirs: &[PathBuf]) -> Vec<String> {
        let mut files = Vec::new();
        for dir in dirs {
            let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
                continue;
            };
            while let Ok(Some(entry)) = entries.next_entry().await {
                files.push(format!(
                    "{}/{}",
                    dir.display(),
                    entry.file_name().to_string_lossy()
                ));
            }
        }
        files
    }

    /// Run `xdg-open target` and report a failure exit.
    async fn xdg_open(&self, op: &str, target: &OsStr) -> Result<(), MoltError> {
        let shown = target.to_string_lossy();
        if target.is_empty() || target.as_encoded_bytes().starts_with(b"-") {
            // `xdg-open -x` is an option, not a target.
            return Err(io_error(
                op,
                &shown,
                "refusing a target that looks like an option",
            ));
        }
        match start_and_check(&self.cfg.tools.xdg_open, &[target], self.cfg.open_wait).await {
            Ok(Some(status)) if !status.success() => Err(io_error(
                op,
                &shown,
                &format!("xdg-open failed ({})", describe_exit(status.code())),
            )),
            Ok(_) => Ok(()),
            Err(e) => Err(io_error(
                op,
                &shown,
                &spawn_failure(&self.cfg.tools.xdg_open, &e),
            )),
        }
    }

    /// `gio launch` / `gtk-launch`: did the launcher start the app?
    async fn launcher(&self, program: &str, args: &[&OsStr]) -> Launcher {
        match capture(program, args, self.cfg.launcher_timeout).await {
            Ok(done) if done.timed_out => Launcher::TimedOut,
            Ok(done) if done.code == Some(0) => Launcher::Started,
            // Not installed, or it ran and refused.
            _ => Launcher::Failed,
        }
    }

    /// The Flatpak application ID of the one app called `name`, as `flatpak list` names it.
    /// `None` when no app has exactly that name, or several different ones do.
    async fn flatpak_application_id(&self, name: &str) -> Option<String> {
        let args = ["list", "--app", "--columns=application,name"];
        let out = self.tool_stdout(&self.cfg.tools.flatpak, &args).await;
        let mut ids: Vec<&str> = out
            .split('\n')
            .filter_map(|line| line.split_once('\t'))
            .filter(|(id, app)| !id.is_empty() && js_trim(app) == name)
            .map(|(id, _)| js_trim(id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        match ids.as_slice() {
            [id] => Some((*id).to_owned()),
            _ => None,
        }
    }
}

/// How `gio launch` or `gtk-launch` went.
#[derive(Debug, PartialEq, Eq)]
enum Launcher {
    Started,
    /// Still running at the timeout. The app may well be up, so nothing else is tried.
    TimedOut,
    Failed,
}

impl Platform for LinuxPlatform {
    fn host(&self) -> &HostInfo {
        &self.host
    }

    /// Linux has one tier: [`InventoryScope::Full`] reads the same sources as `Fast`.
    async fn installed_apps(
        &self,
        _scope: InventoryScope,
    ) -> Result<Vec<InventoryRecord>, MoltError> {
        let (deb, rpm, flatpak, snap) = tokio::join!(
            self.dpkg_records(),
            self.rpm_records(),
            self.flatpak_records(),
            self.snap_records()
        );
        Ok([deb, rpm, flatpak, snap].concat())
    }

    /// Only the package databases an installer window writes to (dpkg and rpm), not
    /// Flatpak and Snap, which are never installed from a downloaded file.
    fn probe_installed(
        &self,
        needle: &str,
    ) -> impl Future<Output = Result<Vec<InventoryRecord>, MoltError>> + Send {
        let needle = needle.to_owned();
        async move {
            let (deb, rpm) = tokio::join!(self.dpkg_records(), self.rpm_records());
            let all = [deb, rpm].concat();
            Ok(molt_core::inventory::matching(&all, &needle, self.host.os)
                .into_iter()
                .cloned()
                .collect())
        }
    }

    async fn running_processes(&self) -> Result<Vec<ProcessRecord>, MoltError> {
        let proc_dir = self.cfg.proc_dir.clone();
        let text = tokio::task::spawn_blocking(move || ps_text(&proc_dir))
            .await
            .map_err(|e| {
                io_error(
                    "list processes",
                    &self.cfg.proc_dir.to_string_lossy(),
                    &e.to_string(),
                )
            })?;
        let mut processes = unix_ps(&text);
        for p in &mut processes {
            p.started_at = proc_start_time(&self.cfg.proc_dir, p.pid);
        }
        Ok(processes)
    }

    async fn signal_process(&self, process: &ProcessRecord, force: bool) -> Result<(), MoltError> {
        send_signal(&self.cfg.proc_dir, process, force)
    }

    async fn launch_target_for(
        &self,
        record: &InventoryRecord,
    ) -> Result<Option<LaunchTarget>, MoltError> {
        // dpkg, rpm, flatpak and snap list packages, not programs; what a package owns is
        // looked up for the one app being opened (`dpkg -L` is a subprocess per package).
        let name = record.name.as_str();
        let files = match record.flavor {
            Some(Flavor::Deb) => {
                lines(&self.tool_stdout(&self.cfg.tools.dpkg, &["-L", name]).await)
            }
            Some(Flavor::Rpm) => {
                lines(&self.tool_stdout(&self.cfg.tools.rpm, &["-ql", name]).await)
            }
            // Both keep their own `.desktop` where the desktop looks, and it handles the
            // sandbox setup that running the binary would skip.
            //
            // D8-F14: Flatpak rows carry the human name, which never matches a reverse-DNS
            // desktop file, so git-updater's name scoring picked the shortest `.desktop` of
            // ALL exported apps (a different app). Resolve the name to its application ID and
            // use exactly `<id>.desktop`; no exact name, no target.
            Some(Flavor::Flatpak) => {
                let Some(id) = self.flatpak_application_id(name).await else {
                    return Ok(None);
                };
                let mut found = Vec::new();
                for dir in &self.cfg.flatpak_desktop_dirs {
                    let file = dir.join(format!("{id}.desktop"));
                    if tokio::fs::try_exists(&file).await.unwrap_or(false) {
                        found.push(file.to_string_lossy().into_owned());
                        break;
                    }
                }
                found
            }
            Some(Flavor::Snap) => Self::exported_desktop_files(&self.cfg.snap_desktop_dirs).await,
            _ => return Ok(None),
        };
        let files: Vec<String> = files.iter().map(|f| js_trim(f).to_owned()).collect();
        Ok(linux_launch_target(&files, name))
    }

    /// A `.desktop` entry is started by a launcher that understands it, in git-updater's
    /// order: `gio launch`, `gtk-launch <id>`, then the entry's own `Exec=`. It is never
    /// handed to `xdg-open`, which on KDE opens a text editor. Anything else (an AppImage,
    /// a binary) is started directly, detached.
    async fn launch(&self, target: &Path) -> Result<(), MoltError> {
        let shown = target.to_string_lossy().into_owned();
        if !shown.to_ascii_lowercase().ends_with(".desktop") {
            let program = std::path::absolute(target)
                .map_err(|e| io_error("launch", &shown, &e.to_string()))?;
            let none: [&OsStr; 0] = [];
            return spawn_detached(program.as_os_str(), &none)
                .map_err(|e| io_error("launch", &shown, &spawn_failure(&shown, &e)));
        }
        let tools = &self.cfg.tools;
        // D8-F14: only a real failure falls through to the next option. git-updater also
        // fell through after a timeout, which could start the app a second time.
        let gio = [OsStr::new("launch"), target.as_os_str()];
        if self.launcher(&tools.gio, &gio).await != Launcher::Failed {
            return Ok(());
        }
        let id = desktop_id(&shown);
        if self.launcher(&tools.gtk_launch, &[OsStr::new(id)]).await != Launcher::Failed {
            return Ok(());
        }
        // Last resort: run what the entry says to run. It loses D-Bus activation and
        // `Terminal=`, so it is the fallback and not the plan.
        let text = tokio::fs::read(target)
            .await
            .map_err(|e| io_error("launch", &shown, &e.to_string()))?;
        let argv =
            crate::parse::linux_desktop_exec(&String::from_utf8_lossy(&text)).ok_or_else(|| {
                io_error(
                    "launch",
                    &shown,
                    "no launcher could start it and it has no Exec line",
                )
            })?;
        let (program, args) = argv.split_first().expect("a parsed Exec has a program");
        spawn_detached(OsStr::new(program), args)
            .map_err(|e| io_error("launch", &shown, &spawn_failure(program, &e)))
    }

    /// D8-F22: an `http`/`https` address or a path that exists, the same rule as on every
    /// OS. git-updater handed `xdg-open` any string, so `file:` and handler schemes ran.
    async fn open(&self, target: &str) -> Result<(), MoltError> {
        if let Err(why) = crate::open_target::check_open_target(target) {
            return Err(io_error("open", target, why));
        }
        self.xdg_open("open", OsStr::new(target)).await
    }

    /// `xdg-open <file>`: the desktop's package installer (GNOME Software, Discover, ...)
    /// asks for authorization itself. Returns once it is open, not when it finishes.
    async fn open_installer(&self, file: &Path) -> Result<(), MoltError> {
        if !file.exists() {
            return Err(io_error(
                "open installer",
                &file.to_string_lossy(),
                "no such file",
            ));
        }
        self.xdg_open("open installer", file.as_os_str()).await
    }

    /// Runs the command as the current user, directly (git-updater `installInstaller`).
    ///
    /// `dpkg -i` and `rpm -U` write to system locations, so unelevated they fail with a
    /// plain non-zero exit and no distinguishing code. That is the normal case, because
    /// Molt never elevates itself, so [`ProcessExit::needs_elevation`] is set for any
    /// failed `dpkg` or `rpm`, and the caller reopens the package in the desktop's
    /// installer.
    async fn run(
        &self,
        command: &InstallerCommand,
        timeout: Duration,
    ) -> Result<ProcessExit, MoltError> {
        let result = run_quiet(OsStr::new(&command.program), &command.args, timeout).await;
        match result {
            Ok(Finished::TimedOut) => Ok(ProcessExit {
                code: None,
                timed_out: true,
                needs_elevation: false,
            }),
            Ok(Finished::Exited(status)) => Ok(ProcessExit {
                code: status.code(),
                timed_out: false,
                needs_elevation: needs_elevation(&command.program, status.code()),
            }),
            // The spawn itself was refused (git-updater: EACCES/EPERM).
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Ok(ProcessExit {
                code: None,
                timed_out: false,
                needs_elevation: true,
            }),
            Err(e) => Err(io_error(
                "run",
                &command.program,
                &spawn_failure(&command.program, &e),
            )),
        }
    }

    /// Only macOS unpacks bundles itself.
    async fn extract_bundle(&self, _archive: &Path, _dest: &Path) -> Result<Extracted, MoltError> {
        Ok(Extracted::NotHandled)
    }

    async fn verify_bundle(&self, _dir: &Path) -> Result<BundleCheck, MoltError> {
        Ok(BundleCheck::NoBundle)
    }
}

/// The host from `ARCH` (Rust's spelling) and the text of `/etc/os-release` (`None` when
/// the file is missing, as in a container: asset scoring then skips the release term).
pub(crate) fn host_info(arch: &str, os_release_text: Option<&str>) -> Result<HostInfo, MoltError> {
    let arch = match arch {
        "x86_64" => Arch::X64,
        "aarch64" => Arch::Arm64,
        "x86" => Arch::X86,
        other => {
            return Err(MoltError::Internal {
                detail: format!("unsupported CPU architecture {other}"),
            });
        }
    };
    Ok(HostInfo {
        os: Os::Linux,
        arch,
        os_release: os_release_text.and_then(os_release),
    })
}

/// `Platform::signal_process`: one signal to the process that was listed, never to a
/// stranger that has been given its pid since (D8-F22).
fn send_signal(proc_dir: &Path, process: &ProcessRecord, force: bool) -> Result<(), MoltError> {
    use rustix::io::Errno;
    use rustix::process::{PidfdFlags, Signal, kill_process, pidfd_open, pidfd_send_signal};
    let pid = process.pid;
    let Some(target) = signal_target(pid) else {
        return Err(io_error(
            "signal",
            &pid.to_string(),
            "not a process id Molt will signal",
        ));
    };
    let signal = if force { Signal::KILL } else { Signal::TERM };
    let failed = |e: Errno| io_error("signal", &pid.to_string(), &e.to_string());
    let Some(listed) = process.started_at else {
        // No start time to compare (a hand-made record): by pid alone.
        return match kill_process(target, signal) {
            Ok(()) | Err(Errno::SRCH) => Ok(()), // gone is what was asked for
            Err(e) => Err(failed(e)),
        };
    };
    let same_process = || proc_start_time(proc_dir, pid) == Some(listed);
    match pidfd_open(target, PidfdFlags::empty()) {
        // The pidfd is bound to the process that has the pid right now. If that one started
        // when the listed one did, it is the listed one; otherwise the pid was reused.
        Ok(fd) if same_process() => match pidfd_send_signal(&fd, signal) {
            Ok(()) | Err(Errno::SRCH) => Ok(()),
            Err(e) => Err(failed(e)),
        },
        Ok(_) | Err(Errno::SRCH) => Ok(()),
        Err(_) if !same_process() => Ok(()),
        Err(_) => match kill_process(target, signal) {
            Ok(()) | Err(Errno::SRCH) => Ok(()),
            Err(e) => Err(failed(e)),
        },
    }
}

/// When a process started: field 22 of `/proc/<pid>/stat`, in clock ticks since boot.
/// `None` when the process is gone (or the file can't be read or parsed).
fn proc_start_time(proc_dir: &Path, pid: u32) -> Option<u64> {
    let stat = std::fs::read(proc_dir.join(pid.to_string()).join("stat")).ok()?;
    start_time_from_stat(&String::from_utf8_lossy(&stat))
}

/// `pid (comm) state ppid ...`: `comm` is the process's own choice of name and may hold
/// spaces and parentheses, so the numbered fields start after the LAST `)`. `state` is
/// field 3, so the start time (field 22) is the 20th word after it.
fn start_time_from_stat(stat: &str) -> Option<u64> {
    let after_comm = &stat[stat.rfind(')')? + 1..];
    after_comm.split_ascii_whitespace().nth(19)?.parse().ok()
}

/// The process a signal may be sent to (D8-F22). `kill(2)` gives 0 and negative ids a different
/// meaning (a whole group), and 1 is init; neither is ever an app Molt closes. Nor is Molt
/// itself (as on Windows): closing ourselves would end the run that asked.
fn signal_target(pid: u32) -> Option<rustix::process::Pid> {
    i32::try_from(pid)
        .ok()
        .filter(|p| *p > 1 && p.unsigned_abs() != std::process::id())
        .and_then(rustix::process::Pid::from_raw)
}

/// git-updater flags every failed system-package install as needing elevation, whatever the
/// exit code: only `dpkg` and `rpm` reach it on Linux.
fn needs_elevation(program: &str, code: Option<i32>) -> bool {
    let tool = crate::parse::posix_basename(program);
    matches!(tool, "dpkg" | "rpm") && code != Some(0)
}

/// `/proc` as `ps -eo pid=,comm=` would print it.
///
/// A `comm` can be set by the process itself, so line breaks in it are replaced (as `ps`
/// does for anything unprintable): otherwise a process could name itself `x\n99 init` and
/// appear as a second row with another pid.
fn ps_text(proc_dir: &Path) -> String {
    let mut text = String::new();
    let Ok(entries) = std::fs::read_dir(proc_dir) else {
        return text;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        // The process may exit between the listing and the read.
        let Ok(comm) = std::fs::read(entry.path().join("comm")) else {
            continue;
        };
        let comm = String::from_utf8_lossy(&comm);
        let comm = comm.strip_suffix('\n').unwrap_or(&comm);
        let comm: String = comm
            .chars()
            .map(|c| {
                if crate::parse::is_js_line_terminator(c) {
                    '?'
                } else {
                    c
                }
            })
            .collect();
        text.push_str(pid);
        text.push(' ');
        text.push_str(&comm);
        text.push('\n');
    }
    text
}

/// JS `stdout.split('\n')`.
fn lines(text: &str) -> Vec<String> {
    text.split('\n').map(str::to_owned).collect()
}

/// The desktop ID `gtk-launch` wants: the file name without its `.desktop`.
fn desktop_id(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    let cut = file.len().saturating_sub(".desktop".len());
    if file.len() >= ".desktop".len() && file[cut..].eq_ignore_ascii_case(".desktop") {
        &file[..cut]
    } else {
        file
    }
}

fn describe_exit(code: Option<i32>) -> String {
    match code {
        Some(c) => format!("exit {c}"),
        None => "killed by a signal".to_owned(),
    }
}

fn spawn_failure(program: impl AsRef<OsStr>, e: &std::io::Error) -> String {
    let program: OsString = program.as_ref().to_owned();
    if e.kind() == std::io::ErrorKind::NotFound {
        format!("{} is not installed", program.to_string_lossy())
    } else {
        format!("couldn't start {}: {e}", program.to_string_lossy())
    }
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
