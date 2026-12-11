//! `impl Platform` for Windows.

use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use molt_core::MoltError;
use molt_core::assets::InstallerCommand;
use molt_core::host::{HostInfo, Os};
use molt_core::inventory::{InventoryRecord, LaunchTarget, ProcessRecord};

use super::exec;
use super::{ffi, registry};
use crate::{BundleCheck, Extracted, InventoryScope, Platform, ProcessExit};

/// `CREATE_NO_WINDOW`: a silent installer gets no console window (`windowsHide: true`).
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// How often a running installer is checked for having exited.
const POLL: Duration = Duration::from_millis(50);

/// The Windows [`Platform`].
#[derive(Debug, Clone)]
pub struct WindowsPlatform {
    host: HostInfo,
}

impl WindowsPlatform {
    /// The host facts for this build (Windows has no `/etc/os-release`).
    pub fn new() -> Result<Self, MoltError> {
        Ok(Self::with_host(HostInfo {
            os: Os::Windows,
            arch: super::built_arch(),
            os_release: None,
        }))
    }

    /// With the host facts chosen by the caller (tests pin them).
    pub fn with_host(host: HostInfo) -> Self {
        Self { host }
    }

    /// Open an installer with the `runas` verb: Windows always shows its elevation prompt,
    /// whatever the installer's manifest says. [`Platform::open_installer`] (verb `open`)
    /// leaves that to the manifest, so a per-user installer stays per-user; this is for the
    /// installer that needs administrator rights and doesn't ask. Not part of the trait; the
    /// engine can reach for it as a second try.
    pub async fn open_installer_elevated(&self, file: &Path) -> Result<(), MoltError> {
        let file = file.to_path_buf();
        blocking(move || open_with(&file, "runas")).await?
    }
}

impl Platform for WindowsPlatform {
    fn host(&self) -> &HostInfo {
        &self.host
    }

    /// `Fast` and `Full` are the same here: the registry is the only source.
    async fn installed_apps(
        &self,
        _scope: InventoryScope,
    ) -> Result<Vec<InventoryRecord>, MoltError> {
        blocking(registry::read_inventory).await
    }

    async fn running_processes(&self) -> Result<Vec<ProcessRecord>, MoltError> {
        blocking(|| {
            ffi::snapshot()
                .map(|all| {
                    all.into_iter()
                        .map(|p| ProcessRecord {
                            // Toolhelp calls pid 0 "[System Process]"; every Windows tool
                            // (`tasklist` too) calls it this.
                            name: if p.pid == 0 {
                                "System Idle Process".to_owned()
                            } else {
                                p.name
                            },
                            pid: p.pid,
                            // D8-F22: compared again when the process is signalled.
                            started_at: if p.pid == 0 {
                                None
                            } else {
                                ffi::creation_time(p.pid)
                            },
                        })
                        .collect()
                })
                .map_err(|detail| MoltError::Io {
                    op: "list processes".to_owned(),
                    path: String::new(),
                    detail,
                })
        })
        .await?
    }

    async fn signal_process(&self, process: &ProcessRecord, force: bool) -> Result<(), MoltError> {
        let process = process.clone();
        blocking(move || signal(&process, force)).await?
    }

    /// Windows rows arrive launchable (`DisplayIcon`, `InstallLocation`), so there is
    /// nothing to look up: this only repeats what the record says.
    async fn launch_target_for(
        &self,
        record: &InventoryRecord,
    ) -> Result<Option<LaunchTarget>, MoltError> {
        let target = LaunchTarget {
            path: record.path.clone().filter(|p| !p.is_empty()),
            location: record.location.clone().filter(|l| !l.is_empty()),
        };
        Ok((target.path.is_some() || target.location.is_some()).then_some(target))
    }

    async fn launch(&self, target: &Path) -> Result<(), MoltError> {
        let target = target.to_path_buf();
        blocking(move || {
            if !target.exists() {
                return Err(io_error("launch", &target, "no such file or folder"));
            }
            // Explorer starts a program in its own folder; a portable app looks for its
            // settings beside itself.
            let dir = target.parent().filter(|d| !d.as_os_str().is_empty());
            ffi::shell_execute("open", target.as_os_str(), dir)
                .map_err(|detail| io_error("launch", &target, &detail))
        })
        .await?
    }

    async fn open(&self, target: &str) -> Result<(), MoltError> {
        let target = target.to_owned();
        blocking(move || {
            // D8-F22: http(s) addresses and existing paths only, as on every OS.
            if let Err(why) = crate::open_target::check_open_target(&target) {
                return Err(io_error("open", Path::new(&target), why));
            }
            ffi::shell_execute("open", OsStr::new(&target), None)
                .map_err(|detail| io_error("open", Path::new(&target), &detail))
        })
        .await?
    }

    async fn open_installer(&self, file: &Path) -> Result<(), MoltError> {
        let file = file.to_path_buf();
        blocking(move || open_installer_window(&file)).await?
    }

    async fn run(
        &self,
        command: &InstallerCommand,
        timeout: Duration,
    ) -> Result<ProcessExit, MoltError> {
        let command = command.clone();
        blocking(move || run_command(&command, timeout)).await?
    }

    /// Windows has no archive the platform must unpack itself.
    async fn extract_bundle(&self, _archive: &Path, _dest: &Path) -> Result<Extracted, MoltError> {
        Ok(Extracted::NotHandled)
    }

    async fn verify_bundle(&self, _dir: &Path) -> Result<BundleCheck, MoltError> {
        Ok(BundleCheck::NoBundle)
    }
}

/// Run blocking OS work off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, MoltError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| MoltError::Internal {
            detail: format!("a platform task failed: {e}"),
        })
}

fn io_error(op: &str, path: &Path, detail: &str) -> MoltError {
    MoltError::Io {
        op: op.to_owned(),
        path: path.display().to_string(),
        detail: detail.to_owned(),
    }
}

fn system32() -> PathBuf {
    let root =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    root.join("System32")
}

/// Refuse what Molt never starts: a shell or script host, and anything under a temp
/// directory (PLAN §2: downloads are staged in Molt's own data folder).
fn check_startable(program: &Path) -> Result<(), MoltError> {
    let refuse = |why: &str| {
        Err(MoltError::Internal {
            detail: format!("refusing to start {}: {why}", program.display()),
        })
    };
    if exec::is_shell(program) {
        return refuse("it is a shell or script host");
    }
    let resolved =
        std::fs::canonicalize(program).map_err(|e| io_error("start", program, &e.to_string()))?;
    let system_temp = std::env::var_os("SystemRoot")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("Temp");
    for temp in [std::env::temp_dir(), system_temp] {
        let temp = std::fs::canonicalize(&temp).unwrap_or(temp);
        if exec::is_inside(&temp, &resolved) {
            return refuse("it is in a temporary folder");
        }
    }
    Ok(())
}

/// `Platform::run`: an argv, no shell, no window, killed when the time is up.
fn run_command(command: &InstallerCommand, timeout: Duration) -> Result<ProcessExit, MoltError> {
    let program = exec::resolve_program(&command.program, &system32())
        .map_err(|detail| MoltError::Internal { detail })?;
    check_startable(&program)?;

    let mut child = match Command::new(&program)
        .args(&command.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(child) => child,
        // A `requireAdministrator` installer can't be started from here. The caller opens
        // its own window instead (git-updater: `err.elevation`).
        Err(e) if exec::spawn_needs_elevation(e.raw_os_error()) => {
            return Ok(ProcessExit {
                code: None,
                timed_out: false,
                needs_elevation: true,
            });
        }
        Err(e) => return Err(io_error("start installer", &program, &e.to_string())),
    };

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Ok(ProcessExit {
                    code: status.code(),
                    timed_out: false,
                    needs_elevation: false,
                });
            }
            Ok(None) if Instant::now() >= deadline => {
                // Like Node's `spawnSync({ timeout })`: the installer process only.
                let _ = child.kill();
                let _ = child.wait();
                return Ok(ProcessExit {
                    code: None,
                    timed_out: true,
                    needs_elevation: false,
                });
            }
            Ok(None) => std::thread::sleep(POLL),
            Err(e) => return Err(io_error("wait for installer", &program, &e.to_string())),
        }
    }
}

/// `Platform::open_installer`: `.msi` goes to `msiexec /i` with its own window (as
/// git-updater did; Windows Installer asks for elevation itself), everything else to the
/// shell, whose "open" honours the setup program's own UAC manifest.
fn open_installer_window(file: &Path) -> Result<(), MoltError> {
    let is_msi = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("msi"));
    if is_msi {
        check_startable(file)?;
        let msiexec = system32().join("msiexec.exe");
        // Dropping the `Child` leaves it running; nothing waits for the installer window.
        return Command::new(&msiexec)
            .arg("/i")
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(drop)
            .map_err(|e| io_error("open installer", file, &e.to_string()));
    }
    open_with(file, "open")
}

fn open_with(file: &Path, verb: &str) -> Result<(), MoltError> {
    check_startable(file)?;
    let dir = file.parent().filter(|d| !d.as_os_str().is_empty());
    ffi::shell_execute(verb, file.as_os_str(), dir)
        .map_err(|detail| io_error("open installer", file, &detail))
}

/// `Platform::signal_process` (D8-F22: never pid 0 or 4 or ourselves, and never a reused pid).
fn signal(process: &ProcessRecord, force: bool) -> Result<(), MoltError> {
    let pid = process.pid;
    // 0 and 4 are the idle and system processes; our own pid is a bug in the caller, and
    // closing ourselves would end the run that asked.
    if pid == 0 || pid == 4 || pid == std::process::id() {
        return Err(MoltError::Internal {
            detail: format!("refusing to signal process {pid}"),
        });
    }
    if !force {
        // D8-F22: a window of a stranger that was given this pid is not asked to close. The
        // request is polite and harmless, so the check and the post are not one step.
        if is_another_process(process) {
            return Ok(());
        }
        // A request, not an order: how many windows took it is the app's business, and a
        // console program has none (the caller waits, then forces).
        ffi::post_close(pid);
        return Ok(());
    }
    // The process first, to learn that it is the one that was listed. A pid that now belongs
    // to someone else is a process that is already gone, and its children are not ours.
    // `taskkill /F /T` ends the descendants first, so they are found before the kill, but
    // only ended once the root is known to be the listed one.
    if is_another_process(process) {
        return Ok(());
    }
    let children = match ffi::snapshot() {
        Ok(all) => {
            let pairs: Vec<(u32, u32)> = all.iter().map(|p| (p.pid, p.parent)).collect();
            exec::descendants(&pairs, pid, std::process::id(), ffi::creation_time)
        }
        Err(_) => Vec::new(),
    };
    for (child, started) in children {
        // Best effort. Each is ended through the handle its start time was read from.
        let _ = ffi::terminate(child, Some(started));
    }
    match ffi::terminate(pid, process.started_at) {
        Ok(_) => Ok(()),
        Err(ffi::TerminateError::Denied) => Err(MoltError::Io {
            op: "end process".to_owned(),
            path: pid.to_string(),
            detail: "access denied (the process may be running as administrator)".to_owned(),
        }),
        Err(ffi::TerminateError::Other(detail)) => Err(MoltError::Io {
            op: "end process".to_owned(),
            path: pid.to_string(),
            detail,
        }),
    }
}

/// Does the live process under this pid start at a different time than the listed one? A
/// process that can't be read (gone, or not ours to open) is not "another": the caller goes
/// on, and the terminate call reports what it finds. The terminate itself checks again
/// through its own handle (D8-F22).
fn is_another_process(process: &ProcessRecord) -> bool {
    process
        .started_at
        .is_some_and(|listed| ffi::creation_time(process.pid).is_some_and(|now| now != listed))
}

#[cfg(test)]
mod tests {
    use std::process::Child;

    use molt_core::host::Arch;

    use super::*;
    use crate::parse::{windows_reg_query, windows_tasklist};

    fn platform() -> WindowsPlatform {
        WindowsPlatform::with_host(HostInfo {
            os: Os::Windows,
            arch: Arch::X64,
            os_release: None,
        })
    }

    fn sys(tool: &str) -> PathBuf {
        system32().join(tool)
    }

    /// A process this test owns and may kill: `ping` against localhost for a minute.
    fn spawn_sleeper() -> Child {
        Command::new(sys("ping.exe"))
            .args(["-n", "60", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("start ping")
    }

    fn wait_for_exit(child: &mut Child) -> std::process::ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "process did not exit");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Kills the test's own process on drop so a failed assertion leaves nothing behind.
    struct Reaper(Child);
    impl Drop for Reaper {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn tool_output(tool: &str, args: &[&str]) -> String {
        let out = Command::new(sys(tool))
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn exe_command(tool: &str, args: &[&str]) -> InstallerCommand {
        InstallerCommand {
            program: sys(tool).display().to_string(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
        }
    }

    // ---- inventory ------------------------------------------------------------------

    fn is_ascii(r: &InventoryRecord) -> bool {
        [
            Some(&r.name),
            Some(&r.version),
            r.path.as_ref(),
            r.location.as_ref(),
        ]
        .into_iter()
        .flatten()
        .all(|s| s.is_ascii())
    }

    /// The done criterion: what `winreg` finds equals what git-updater's `reg query` text
    /// parser makes of the same three hives on the same machine.
    ///
    /// `reg.exe` writes text in the console's OEM code page, so a name with a character
    /// outside it (`®`, `™`) comes back mangled. Records whose text is all ASCII must match
    /// exactly; the rest are checked only by count and flavour.
    #[tokio::test]
    async fn winreg_inventory_matches_reg_query_on_this_machine() {
        let from_registry = platform()
            .installed_apps(InventoryScope::Fast)
            .await
            .unwrap();

        let mut from_reg_query = Vec::new();
        for hive in [
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ] {
            from_reg_query.extend(windows_reg_query(&tool_output(
                "reg.exe",
                &["query", hive, "/s"],
            )));
        }

        // An empty answer on both sides would "match".
        assert!(
            from_registry.len() > 5,
            "winreg found {} apps",
            from_registry.len()
        );
        assert!(
            from_reg_query.len() > 5,
            "reg query found {} apps",
            from_reg_query.len()
        );
        eprintln!(
            "inventory: winreg {} records, reg query {} records",
            from_registry.len(),
            from_reg_query.len()
        );

        let mut unmatched_reg = from_reg_query.clone();
        let mut non_ascii = Vec::new();
        let mut missing = Vec::new();
        for record in &from_registry {
            if !is_ascii(record) {
                non_ascii.push(record);
            } else if let Some(i) = unmatched_reg.iter().position(|r| r == record) {
                unmatched_reg.remove(i);
            } else {
                missing.push(record);
            }
        }
        assert!(
            missing.is_empty(),
            "winreg has records reg query lacks: {missing:#?}"
        );
        assert!(
            unmatched_reg.len() <= non_ascii.len(),
            "reg query has records winreg lacks: {unmatched_reg:#?}"
        );
        for leftover in &unmatched_reg {
            assert!(
                non_ascii.iter().any(|r| r.flavor == leftover.flavor),
                "no non-ASCII winreg record could be {leftover:?}"
            );
        }
    }

    #[tokio::test]
    async fn probe_finds_what_the_inventory_has() {
        let all = platform()
            .installed_apps(InventoryScope::Fast)
            .await
            .unwrap();
        // Any ASCII-named app will do; the first one that has a long enough name.
        let app = all
            .iter()
            .find(|r| {
                r.name.is_ascii() && r.name.chars().filter(char::is_ascii_alphanumeric).count() > 6
            })
            .expect("an app with a plain name");
        let found = platform().probe_installed(&app.name).await.unwrap();
        assert!(found.contains(app), "{app:?} not in {found:?}");
    }

    #[tokio::test]
    async fn launch_target_for_repeats_the_row() {
        let p = platform();
        let record = |path: Option<&str>, location: Option<&str>| InventoryRecord {
            name: "Example".into(),
            version: "1".into(),
            flavor: None,
            path: path.map(Into::into),
            location: location.map(Into::into),
        };
        assert_eq!(
            p.launch_target_for(&record(Some(r"C:\a\x.exe"), Some(r"C:\a")))
                .await
                .unwrap(),
            Some(LaunchTarget {
                path: Some(r"C:\a\x.exe".into()),
                location: Some(r"C:\a".into())
            })
        );
        assert_eq!(
            p.launch_target_for(&record(None, Some(""))).await.unwrap(),
            None
        );
    }

    // ---- processes ------------------------------------------------------------------

    #[tokio::test]
    async fn running_processes_agree_with_tasklist() {
        let sleeper = Reaper(spawn_sleeper());
        let pid = sleeper.0.id();

        let ours = platform().running_processes().await.unwrap();
        let tasklist = windows_tasklist(&tool_output("tasklist.exe", &["/fo", "csv", "/nh"]));

        assert!(
            ours.len() > 10 && tasklist.len() > 10,
            "{} / {}",
            ours.len(),
            tasklist.len()
        );
        for list in [&ours, &tasklist] {
            let mine = list
                .iter()
                .find(|p| p.pid == pid)
                .expect("the spawned ping");
            assert!(mine.name.eq_ignore_ascii_case("ping.exe"), "{}", mine.name);
        }
        // Every process both lists saw has the same name in each.
        let mut common = 0;
        for t in &tasklist {
            if let Some(o) = ours.iter().find(|o| o.pid == t.pid) {
                common += 1;
                assert!(
                    o.name.eq_ignore_ascii_case(&t.name),
                    "pid {}: Toolhelp says {:?}, tasklist says {:?}",
                    t.pid,
                    o.name,
                    t.name
                );
            }
        }
        assert!(common > 10, "only {common} processes in common");
    }

    #[tokio::test]
    async fn force_signal_ends_a_process() {
        let mut sleeper = Reaper(spawn_sleeper());
        let record = record_of(sleeper.0.id());
        platform().signal_process(&record, true).await.unwrap();
        let status = wait_for_exit(&mut sleeper.0);
        assert_eq!(status.code(), Some(1), "TerminateProcess exit code");
    }

    /// What `running_processes` would list for `pid`: its start time is read now.
    fn record_of(pid: u32) -> ProcessRecord {
        ProcessRecord {
            name: "test".to_owned(),
            pid,
            started_at: Some(ffi::creation_time(pid).expect("start time of our own child")),
        }
    }

    /// R2 F5 (D8-F22): a record whose start time is not the live process's is a process
    /// that is already gone (its pid was reused): nothing is sent, and the result is Ok.
    #[tokio::test]
    async fn a_record_with_the_wrong_start_time_is_not_signalled() {
        let mut sleeper = Reaper(spawn_sleeper());
        let real = record_of(sleeper.0.id());
        for wrong in [real.started_at.unwrap() + 1, 1] {
            let stale = ProcessRecord {
                started_at: Some(wrong),
                ..real.clone()
            };
            platform().signal_process(&stale, true).await.unwrap();
            platform().signal_process(&stale, false).await.unwrap();
        }
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            sleeper.0.try_wait().unwrap().is_none(),
            "a process that started at another time was left alone"
        );
        // The record that matches is ended.
        platform().signal_process(&real, true).await.unwrap();
        wait_for_exit(&mut sleeper.0);
    }

    #[tokio::test]
    async fn the_process_list_carries_start_times_that_match_the_live_process() {
        let sleeper = Reaper(spawn_sleeper());
        let pid = sleeper.0.id();
        let listed = platform()
            .running_processes()
            .await
            .unwrap()
            .into_iter()
            .find(|p| p.pid == pid)
            .expect("the child is listed");
        assert_eq!(listed.started_at, ffi::creation_time(pid));
        assert!(listed.started_at.is_some_and(|t| t > 0));
    }

    #[tokio::test]
    async fn force_signal_ends_the_children_too() {
        // cmd runs ping as a child and waits for it.
        let mut parent = Reaper(
            Command::new(sys("cmd.exe"))
                .args(["/C", "ping", "-n", "60", "127.0.0.1"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .unwrap(),
        );
        let parent_pid = parent.0.id();
        let deadline = Instant::now() + Duration::from_secs(10);
        let ping_pid = loop {
            let found = ffi::snapshot()
                .unwrap()
                .into_iter()
                .find(|p| p.parent == parent_pid && p.name.eq_ignore_ascii_case("ping.exe"));
            if let Some(p) = found {
                break p.pid;
            }
            assert!(Instant::now() < deadline, "cmd never started ping");
            std::thread::sleep(Duration::from_millis(50));
        };

        platform()
            .signal_process(&record_of(parent_pid), true)
            .await
            .unwrap();
        wait_for_exit(&mut parent.0);
        let deadline = Instant::now() + Duration::from_secs(10);
        while ffi::snapshot().unwrap().iter().any(|p| p.pid == ping_pid) {
            assert!(Instant::now() < deadline, "the child ping is still running");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[tokio::test]
    async fn signalling_a_process_that_is_gone_is_fine() {
        let mut sleeper = spawn_sleeper();
        let pid = sleeper.id();
        sleeper.kill().unwrap();
        sleeper.wait().unwrap();
        // The pid is free (or soon reused by something we have no right to touch; either way
        // there is nothing of ours to end).
        let gone = ProcessRecord {
            name: "test".to_owned(),
            pid,
            started_at: Some(1),
        };
        platform().signal_process(&gone, false).await.unwrap();
        platform().signal_process(&gone, true).await.unwrap();
    }

    #[tokio::test]
    async fn a_polite_signal_leaves_a_windowless_process_alone() {
        let mut sleeper = Reaper(spawn_sleeper());
        platform()
            .signal_process(&record_of(sleeper.0.id()), false)
            .await
            .unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            sleeper.0.try_wait().unwrap().is_none(),
            "ping has no window to close"
        );
    }

    #[tokio::test]
    async fn molt_never_signals_itself_or_the_system() {
        let p = platform();
        for pid in [0, 4, std::process::id()] {
            for force in [false, true] {
                let record = ProcessRecord {
                    name: "test".to_owned(),
                    pid,
                    started_at: None,
                };
                assert!(
                    matches!(
                        p.signal_process(&record, force).await,
                        Err(MoltError::Internal { .. })
                    ),
                    "pid {pid} force {force}"
                );
            }
        }
    }

    // ---- run ------------------------------------------------------------------------

    #[tokio::test]
    async fn run_reports_the_exit_code() {
        let p = platform();
        // `where` with a name it can't find exits 1; with `/?` it exits 0.
        let missing = exe_command("where.exe", &["no-such-tool-molt-test"]);
        let exit = p.run(&missing, Duration::from_secs(30)).await.unwrap();
        assert_eq!(
            exit,
            ProcessExit {
                code: Some(1),
                timed_out: false,
                needs_elevation: false
            }
        );
        let help = exe_command("where.exe", &["/?"]);
        let exit = p.run(&help, Duration::from_secs(30)).await.unwrap();
        assert_eq!(exit.code, Some(0));
    }

    #[tokio::test]
    async fn run_kills_what_outlasts_its_timeout() {
        let started = Instant::now();
        let exit = platform()
            .run(
                &exe_command("ping.exe", &["-n", "60", "127.0.0.1"]),
                Duration::from_millis(400),
            )
            .await
            .unwrap();
        assert_eq!(
            exit,
            ProcessExit {
                code: None,
                timed_out: true,
                needs_elevation: false
            }
        );
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[tokio::test]
    async fn run_will_not_start_a_shell_a_relative_program_or_a_temp_file() {
        let p = platform();
        let t = Duration::from_secs(5);
        let refused =
            |r: &Result<ProcessExit, MoltError>| matches!(r, Err(MoltError::Internal { .. }));

        assert!(refused(
            &p.run(&exe_command("cmd.exe", &["/C", "exit", "0"]), t)
                .await
        ));
        assert!(refused(
            &p.run(
                &InstallerCommand {
                    program: "setup.exe".into(),
                    args: vec![]
                },
                t
            )
            .await
        ));

        // A real executable copied into the temp folder is refused without being started.
        let dir = std::env::temp_dir().join(format!("molt-platform-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("setup.exe");
        std::fs::copy(sys("where.exe"), &copy).unwrap();
        let result = p
            .run(
                &InstallerCommand {
                    program: copy.display().to_string(),
                    args: vec!["/?".into()],
                },
                t,
            )
            .await;
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(refused(&result), "{result:?}");
    }

    #[tokio::test]
    async fn run_of_a_missing_installer_is_an_io_error() {
        let missing = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())
            + r"\molt-no-such-dir\setup.exe";
        let result = platform()
            .run(
                &InstallerCommand {
                    program: missing,
                    args: vec![],
                },
                Duration::from_secs(5),
            )
            .await;
        assert!(matches!(result, Err(MoltError::Io { .. })), "{result:?}");
    }

    // ---- launch, open, installers --------------------------------------------------

    #[tokio::test]
    async fn launch_starts_a_program_and_reports_a_missing_one() {
        let p = platform();
        p.launch(&sys("hostname.exe")).await.unwrap();
        let missing = sys("molt-no-such-program.exe");
        assert!(matches!(
            p.launch(&missing).await,
            Err(MoltError::Io { .. })
        ));
    }

    #[tokio::test]
    async fn open_refuses_other_schemes_and_missing_paths() {
        let p = platform();
        for bad in [
            "file:///C:/Windows/System32/calc.exe",
            "ms-settings:privacy",
            "",
            r"C:\molt-no-such-dir",
        ] {
            assert!(
                matches!(p.open(bad).await, Err(MoltError::Io { .. })),
                "{bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn open_installer_refuses_temp_and_missing_files() {
        let p = platform();
        let dir = std::env::temp_dir().join(format!("molt-platform-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("setup.exe");
        std::fs::write(&file, b"MZ not a program").unwrap();
        let in_temp = p.open_installer(&file).await;
        let elevated_in_temp = p.open_installer_elevated(&file).await;
        let msi = dir.join("app.msi");
        std::fs::write(&msi, b"not an msi").unwrap();
        let msi_in_temp = p.open_installer(&msi).await;
        std::fs::remove_dir_all(&dir).unwrap();
        for result in [in_temp, elevated_in_temp, msi_in_temp] {
            assert!(
                matches!(result, Err(MoltError::Internal { .. })),
                "{result:?}"
            );
        }
        let missing = sys("molt-no-such-setup.exe");
        assert!(matches!(
            p.open_installer(&missing).await,
            Err(MoltError::Io { .. })
        ));
    }

    // ---- the small ones ----------------------------------------------------------------

    #[tokio::test]
    async fn host_and_the_macos_only_parts() {
        let p = WindowsPlatform::new().unwrap();
        assert_eq!(p.host().os, Os::Windows);
        assert_eq!(p.host().arch, super::super::built_arch());
        assert_eq!(p.host().os_release, None);
        let here = Path::new(".");
        assert_eq!(
            p.extract_bundle(here, here).await.unwrap(),
            Extracted::NotHandled
        );
        assert_eq!(p.verify_bundle(here).await.unwrap(), BundleCheck::NoBundle);
    }
}
