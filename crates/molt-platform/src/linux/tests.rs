//! Linux-only tests. Inventory and processes run against the machine for structure only; the
//! rest runs against fake tools (small scripts that record their argv) and temp trees.
//!
//! Nothing here installs a package, opens a window or signals a process it did not start.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use molt_core::assets::InstallerCommand;
use molt_core::host::{Arch, Flavor, HostInfo, Os, OsRelease};
use molt_core::inventory::InventoryRecord;

use super::*;

// ---- helpers ---------------------------------------------------------------------------

struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Tmp {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "molt-platform-linux-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        Tmp(dir)
    }
    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let p = self.path(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        p
    }
    /// An executable script. Its argv, one per line, lands in `<script>.argv`.
    fn tool(&self, name: &str, body: &str) -> String {
        let p = self.write(
            name,
            &format!(
                "#!/bin/sh\n[ -n \"$MOLT_TEST_WARMUP\" ] && exit 0\nprintf '%s\\n' \"$@\" > \"$0.argv\"\n{body}\n"
            ),
        );
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        // Another test thread may fork while the script's write handle is still open, and
        // until that child execs, running the script fails with ETXTBSY. Run it once, doing
        // nothing, until it starts: after that nothing holds it open for writing.
        for _ in 0..500 {
            match std::process::Command::new(&p)
                .env("MOLT_TEST_WARMUP", "1")
                .status()
            {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                other => {
                    assert!(other.unwrap().success());
                    break;
                }
            }
        }
        p.to_string_lossy().into_owned()
    }
    fn argv(&self, tool: &str) -> String {
        fs::read_to_string(format!("{tool}.argv")).unwrap_or_default()
    }
    fn missing(&self, name: &str) -> String {
        self.path(&format!("no-such-tool-{name}"))
            .to_string_lossy()
            .into_owned()
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn pinned_host() -> HostInfo {
    HostInfo {
        os: Os::Linux,
        arch: Arch::X64,
        os_release: Some(OsRelease {
            id: "ubuntu".to_owned(),
            version_id: "24.04".to_owned(),
        }),
    }
}

/// Every path inside `tmp`, every tool missing: tests switch on what they use.
fn config(tmp: &Tmp) -> LinuxConfig {
    LinuxConfig {
        dpkg_status: tmp.path("dpkg-status"),
        proc_dir: tmp.path("proc"),
        flatpak_desktop_dirs: vec![tmp.path("flatpak/share/applications")],
        snap_desktop_dirs: vec![tmp.path("snap/share/applications")],
        tools: Tools {
            dpkg: tmp.missing("dpkg"),
            rpm: tmp.missing("rpm"),
            flatpak: tmp.missing("flatpak"),
            snap: tmp.missing("snap"),
            xdg_open: tmp.missing("xdg-open"),
            gio: tmp.missing("gio"),
            gtk_launch: tmp.missing("gtk-launch"),
        },
        inventory_timeout: Duration::from_secs(20),
        launcher_timeout: Duration::from_secs(20),
        open_wait: Duration::from_secs(20),
    }
}

fn platform(cfg: LinuxConfig) -> LinuxPlatform {
    LinuxPlatform::with_config(pinned_host(), cfg)
}

fn rec(name: &str, version: &str, flavor: Flavor) -> InventoryRecord {
    InventoryRecord {
        name: name.to_owned(),
        version: version.to_owned(),
        flavor: Some(flavor),
        path: None,
        location: None,
    }
}

const DPKG_STATUS: &str = "\
Package: bash
Status: install ok installed
Version: 5.2.21-2ubuntu4
Description: GNU Bourne Again SHell
 Bash is an sh-compatible command language interpreter.

Package: oldtool
Status: deinstall ok config-files
Version: 1.0-1

Package: vim
Status: install ok installed
Version: 2:9.1.0016-1ubuntu7
";

fn sleeper() -> tokio::process::Child {
    tokio::process::Command::new("sleep")
        .arg("30")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("sleep starts")
}

/// Wait up to `secs` for `cond`.
async fn eventually(secs: u64, mut cond: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if cond() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    cond()
}

// ---- host -------------------------------------------------------------------------------

#[test]
fn host_is_built_from_pinned_inputs() {
    let text = "NAME=\"Fedora Linux\"\nID=fedora\nVERSION_ID=45\n";
    let h = host_info("aarch64", Some(text)).unwrap();
    assert_eq!(h.os, Os::Linux);
    assert_eq!(h.arch, Arch::Arm64);
    assert_eq!(
        h.os_release,
        Some(OsRelease {
            id: "fedora".to_owned(),
            version_id: "45".to_owned()
        })
    );
    assert_eq!(host_info("x86_64", None).unwrap().os_release, None);
    assert_eq!(host_info("x86", None).unwrap().arch, Arch::X86);
    assert!(matches!(
        host_info("riscv64", None),
        Err(MoltError::Internal { .. })
    ));
}

#[test]
fn native_reads_this_machine() {
    let native = crate::Native::new().expect("this CPU is one Molt supports");
    assert_eq!(native.host().os, Os::Linux);
    let expected = match std::env::consts::ARCH {
        "x86_64" => Arch::X64,
        "aarch64" => Arch::Arm64,
        _ => Arch::X86,
    };
    assert_eq!(native.host().arch, expected);
}

// ---- inventory --------------------------------------------------------------------------

#[tokio::test]
async fn inventory_of_this_machine_is_plausible() {
    let native = LinuxPlatform::new().unwrap();
    let apps = native.installed_apps(InventoryScope::Fast).await.unwrap();
    for r in &apps {
        assert!(!r.name.is_empty() && r.name == r.name.trim(), "{r:?}");
        assert!(
            !r.version.is_empty() && r.version == r.version.trim(),
            "{r:?}"
        );
        assert!(!r.name.contains(['\t', '\n']) && !r.version.contains(['\t', '\n']));
        assert!(
            r.flavor.is_some(),
            "every Linux row says how it is installed: {r:?}"
        );
        assert!(
            r.path.is_none() && r.location.is_none(),
            "packages have no path: {r:?}"
        );
    }
    // CI is Ubuntu and Fedora: the package manager that is the system's own must report
    // itself. Any other distro just has to return well-formed rows.
    let id = native.host().os_release.as_ref().map(|r| r.id.as_str());
    let (want, flavor) = match id {
        Some("ubuntu" | "debian") => ("dpkg", Flavor::Deb),
        Some("fedora") => ("rpm", Flavor::Rpm),
        _ => return,
    };
    assert!(
        apps.iter()
            .any(|r| r.name == want && r.flavor == Some(flavor)),
        "no {want} among {} records",
        apps.len()
    );
}

#[tokio::test]
async fn probe_of_this_machine_finds_the_system_package_manager() {
    let native = LinuxPlatform::new().unwrap();
    let (needle, flavor) = match native.host().os_release.as_ref().map(|r| r.id.as_str()) {
        Some("ubuntu" | "debian") => ("dpkg", Flavor::Deb),
        Some("fedora") => ("rpm", Flavor::Rpm),
        _ => return,
    };
    let found = native.probe_installed(needle).await.unwrap();
    assert!(
        found
            .iter()
            .any(|r| r.name == needle && r.flavor == Some(flavor)),
        "{found:?}"
    );
}

#[tokio::test]
async fn inventory_queries_the_four_sources_with_git_updaters_argv() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    tmp.write("dpkg-status", DPKG_STATUS);
    cfg.tools.rpm = tmp.tool("rpm", r"printf 'foo\t1.2.3\ngpg-pubkey\t(none)\n'");
    cfg.tools.flatpak = tmp.tool("flatpak", r"printf 'OBS Studio\t30.0\nNo Version\t\n'");
    cfg.tools.snap = tmp.tool(
        "snap",
        r"printf 'Name Version Rev Tracking Publisher Notes\nfirefox 130.0 1 latest/stable mozilla -\nNo snaps are installed yet.\n'",
    );
    let p = platform(cfg.clone());
    let apps = p.installed_apps(InventoryScope::Fast).await.unwrap();
    assert_eq!(
        apps,
        vec![
            rec("bash", "5.2.21", Flavor::Deb),
            rec("vim", "9.1.0016", Flavor::Deb),
            rec("foo", "1.2.3", Flavor::Rpm),
            rec("OBS Studio", "30.0", Flavor::Flatpak),
            rec("firefox", "130.0", Flavor::Snap),
        ]
    );
    assert_eq!(
        tmp.argv(&cfg.tools.rpm),
        "-qa\n--qf\n%{NAME}\\t%{VERSION}\\n\n"
    );
    assert_eq!(
        tmp.argv(&cfg.tools.flatpak),
        "list\n--app\n--columns=name,version\n"
    );
    assert_eq!(tmp.argv(&cfg.tools.snap), "list\n");
    // Full reads the same sources: Linux has no slow tier.
    assert_eq!(p.installed_apps(InventoryScope::Full).await.unwrap(), apps);
}

#[tokio::test]
async fn missing_tools_and_files_are_not_errors() {
    let tmp = Tmp::new();
    // No dpkg status, no tool at all.
    let apps = platform(config(&tmp))
        .installed_apps(InventoryScope::Fast)
        .await
        .unwrap();
    assert_eq!(apps, Vec::<InventoryRecord>::new());
    // One source present, the others missing: only that one speaks.
    tmp.write("dpkg-status", DPKG_STATUS);
    let apps = platform(config(&tmp))
        .installed_apps(InventoryScope::Fast)
        .await
        .unwrap();
    assert_eq!(apps.len(), 2);
    assert!(apps.iter().all(|r| r.flavor == Some(Flavor::Deb)));
}

#[tokio::test]
async fn a_failing_tool_contributes_nothing() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    cfg.tools.rpm = tmp.tool("rpm", "printf 'foo\\t1.0\\n'; exit 3");
    cfg.tools.snap = tmp.tool("snap", "printf 'bar 2.0 1 - - -\\n'");
    let apps = platform(cfg)
        .installed_apps(InventoryScope::Fast)
        .await
        .unwrap();
    assert_eq!(apps, vec![rec("bar", "2.0", Flavor::Snap)]);
}

#[tokio::test]
async fn a_hung_tool_is_killed_at_its_timeout() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    cfg.inventory_timeout = Duration::from_millis(300);
    cfg.tools.flatpak = tmp.tool("flatpak", "sleep 30");
    cfg.tools.snap = tmp.tool("snap", "printf 'bar 2.0 1 - - -\\n'");
    let started = Instant::now();
    let apps = platform(cfg)
        .installed_apps(InventoryScope::Fast)
        .await
        .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "waited for the hung tool"
    );
    assert_eq!(apps, vec![rec("bar", "2.0", Flavor::Snap)]);
}

#[tokio::test]
async fn probe_reads_only_the_package_databases_and_filters_by_needle() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    tmp.write("dpkg-status", DPKG_STATUS);
    cfg.tools.rpm = tmp.tool("rpm", r"printf 'obs-studio\t30.0\n'");
    // A flatpak that would match, and must not even be asked.
    cfg.tools.flatpak = tmp.tool("flatpak", r"printf 'obs-studio\t29.0\n'");
    let p = platform(cfg.clone());
    let found = p.probe_installed("obs-studio").await.unwrap();
    assert_eq!(found, vec![rec("obs-studio", "30.0", Flavor::Rpm)]);
    assert_eq!(tmp.argv(&cfg.tools.flatpak), "", "flatpak was queried");
    assert_eq!(
        p.probe_installed("vim").await.unwrap(),
        vec![rec("vim", "9.1.0016", Flavor::Deb)]
    );
    assert_eq!(
        p.probe_installed("nothing-like-this").await.unwrap(),
        vec![]
    );
}

// ---- processes --------------------------------------------------------------------------

#[tokio::test]
async fn a_spawned_child_shows_up_and_dies_of_sigterm() {
    let mut child = sleeper();
    let pid = child.id().expect("running");
    let p = LinuxPlatform::new().unwrap();
    let procs = p.running_processes().await.unwrap();
    assert!(
        procs.iter().any(|r| r.pid == pid && r.name == "sleep"),
        "pid {pid} not among {} processes",
        procs.len()
    );
    let record = procs.iter().find(|r| r.pid == pid).unwrap();
    assert!(
        record.started_at.is_some_and(|t| t > 0),
        "the listing reads the start time: {record:?}"
    );
    p.signal_process(record, false).await.unwrap();
    let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
        .await
        .expect("SIGTERM ended it")
        .unwrap();
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(status.signal(), Some(15));
    // Gone now, and signalling a gone process is not an error.
    p.signal_process(record, true).await.unwrap();
}

/// What `running_processes` lists for `pid`.
async fn listed(p: &LinuxPlatform, pid: u32) -> ProcessRecord {
    p.running_processes()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.pid == pid)
        .unwrap_or_else(|| panic!("pid {pid} is not listed"))
}

/// R2 F5 (D8-F22): a pid that has been reused is a stranger. A record whose start time
/// doesn't match the live process is "already gone": nothing is sent, and it is `Ok`.
#[tokio::test]
async fn a_record_with_the_wrong_start_time_is_not_signalled() {
    let mut child = sleeper();
    let pid = child.id().expect("running");
    let p = LinuxPlatform::new().unwrap();
    let real = listed(&p, pid).await;
    let started = real.started_at.expect("the listing reads the start time");

    for wrong in [started + 1, started - 1, 0] {
        let stale = ProcessRecord {
            started_at: Some(wrong),
            ..real.clone()
        };
        p.signal_process(&stale, true).await.unwrap();
        p.signal_process(&stale, false).await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        child.try_wait().unwrap().is_none(),
        "a process that started at another time was left alone"
    );

    // The record that matches is signalled.
    p.signal_process(&real, true).await.unwrap();
    use std::os::unix::process::ExitStatusExt;
    let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
        .await
        .expect("the matching record ended it")
        .unwrap();
    assert_eq!(status.signal(), Some(9));
}

#[test]
fn the_start_time_is_field_22_after_a_comm_that_may_hold_parentheses() {
    let line = |comm: &str, start: u64| {
        format!(
            "4242 ({comm}) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 {start} 1000 100 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 3 0 0 0 0 0\n"
        )
    };
    assert_eq!(start_time_from_stat(&line("sleep", 987_654)), Some(987_654));
    // The process picks its own comm: spaces, `)` and what looks like more fields.
    assert_eq!(start_time_from_stat(&line("a b) S 9 (c", 555)), Some(555));
    assert_eq!(start_time_from_stat("4242 (x) S 1 2 3"), None, "too short");
    assert_eq!(start_time_from_stat("no parentheses"), None);
    assert_eq!(
        start_time_from_stat(&line("x", 1).replace(" 1 1000 ", " nope 1000 ")),
        None,
        "not a number"
    );
}

#[tokio::test]
async fn sigterm_then_wait_then_sigkill_ends_a_process_that_ignores_term() {
    use std::os::unix::process::ExitStatusExt;
    // A loop of short sleeps, so the shell itself is the process that ignores TERM.
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", "trap '' TERM; while :; do sleep 0.1; done"])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap();
    let p = LinuxPlatform::new().unwrap();
    // Let the shell install its trap before the first signal.
    tokio::time::sleep(Duration::from_millis(300)).await;

    let record = listed(&p, pid).await;
    p.signal_process(&record, false).await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(child.try_wait().unwrap().is_none(), "it ignored SIGTERM");

    p.signal_process(&record, true).await.unwrap();
    let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
        .await
        .expect("SIGKILL ended it")
        .unwrap();
    assert_eq!(status.signal(), Some(9));
}

#[test]
fn only_ordinary_pids_may_be_signalled() {
    for bad in [0, 1, u32::MAX, i32::MAX as u32 + 1] {
        assert!(signal_target(bad).is_none(), "pid {bad}");
    }
    assert!(
        signal_target(std::process::id()).is_none(),
        "Molt never signals itself"
    );
    assert_eq!(signal_target(2).map(|p| p.as_raw_nonzero().get()), Some(2));
    assert!(signal_target(i32::MAX as u32).is_some());
}

#[tokio::test]
async fn signals_refuse_ids_that_would_hit_a_group_or_init() {
    let p = platform(config(&Tmp::new()));
    let by_pid = |pid, started_at| ProcessRecord {
        name: "x".to_owned(),
        pid,
        started_at,
    };
    for bad in [0, 1, u32::MAX, i32::MAX as u32 + 1, std::process::id()] {
        for started_at in [None, Some(1)] {
            assert!(
                matches!(
                    p.signal_process(&by_pid(bad, started_at), false).await,
                    Err(MoltError::Io { .. })
                ),
                "pid {bad}"
            );
        }
    }
    // Larger than any pid_max, so nothing can have it: already gone.
    for started_at in [None, Some(1)] {
        p.signal_process(&by_pid(i32::MAX as u32, started_at), true)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn processes_are_read_from_proc_comm_like_ps() {
    let tmp = Tmp::new();
    tmp.write("proc/101/comm", "sleep\n");
    tmp.write("proc/202/comm", "Web Content\n");
    tmp.write("proc/303/comm", "obs\n");
    // Only 101 has a stat file here: its start time (field 22) is read, the rest's is not.
    tmp.write(
        "proc/101/stat",
        "101 (sleep) S 1 101 101 0 -1 4194560 1 0 0 0 1 2 0 0 20 0 1 0 31337 1000 100 0\n",
    );
    // A process naming itself with a line break must not become a second row.
    tmp.write("proc/404/comm", "x\n999 init\n");
    tmp.write("proc/self/comm", "not-a-pid\n");
    tmp.write("proc/meminfo", "MemTotal: 1 kB\n");
    // A process that vanished between the listing and the read.
    fs::create_dir_all(tmp.path("proc/505")).unwrap();
    let mut procs = platform(config(&tmp)).running_processes().await.unwrap();
    procs.sort_by_key(|r| r.pid);
    let started: Vec<(u32, Option<u64>)> = procs.iter().map(|r| (r.pid, r.started_at)).collect();
    assert_eq!(
        started,
        vec![(101, Some(31337)), (202, None), (303, None), (404, None)]
    );
    let got: Vec<(u32, &str)> = procs.iter().map(|r| (r.pid, r.name.as_str())).collect();
    assert_eq!(
        got,
        vec![
            (101, "sleep"),
            (202, "Web Content"),
            (303, "obs"),
            (404, "x?999 init")
        ]
    );
    // No procfs at all: nothing running, not an error.
    let mut cfg = config(&tmp);
    cfg.proc_dir = tmp.path("nowhere");
    assert_eq!(platform(cfg).running_processes().await.unwrap(), vec![]);
}

// ---- launch targets ---------------------------------------------------------------------

#[tokio::test]
async fn launch_target_asks_the_package_manager_what_the_package_owns() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    let files = "/.\n/usr/bin/obs\n/usr/bin/obs-ffmpeg-mux\n/usr/share/applications/com.obsproject.Studio.desktop\n/usr/lib/libobs.so\n";
    cfg.tools.dpkg = tmp.tool("dpkg", &format!("printf '{}'", files.replace('\n', "\\n")));
    cfg.tools.rpm = tmp.tool("rpm", &format!("printf '{}'", files.replace('\n', "\\n")));
    let p = platform(cfg.clone());

    let want = LaunchTarget {
        path: Some("/usr/share/applications/com.obsproject.Studio.desktop".to_owned()),
        location: Some("/usr/share/applications".to_owned()),
    };
    let deb = p
        .launch_target_for(&rec("obs", "30", Flavor::Deb))
        .await
        .unwrap();
    assert_eq!(deb, Some(want.clone()));
    assert_eq!(tmp.argv(&cfg.tools.dpkg), "-L\nobs\n");
    let rpm = p
        .launch_target_for(&rec("obs", "30", Flavor::Rpm))
        .await
        .unwrap();
    assert_eq!(rpm, Some(want));
    assert_eq!(tmp.argv(&cfg.tools.rpm), "-ql\nobs\n");

    // A library owns nothing launchable, and a tool that fails owns nothing at all.
    cfg.tools.dpkg = tmp.tool("dpkg2", "printf '/usr/lib/libz.so\\n'");
    let lib = platform(cfg.clone())
        .launch_target_for(&rec("zlib", "1", Flavor::Deb))
        .await
        .unwrap();
    assert_eq!(lib, None);
    cfg.tools.dpkg = tmp.missing("dpkg");
    let none = platform(cfg)
        .launch_target_for(&rec("obs", "30", Flavor::Deb))
        .await
        .unwrap();
    assert_eq!(none, None);
}

#[tokio::test]
async fn a_flatpak_launches_its_own_exported_entry_by_application_id() {
    // D8-F14. A name with a space never matches a reverse-DNS file name, so git-updater's
    // scoring gave every export the same score and took the SHORTEST one: `a.b.desktop`.
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    for f in [
        "org.gnome.Calculator.desktop",
        "a.b.desktop",
        "com.example.Zed.desktop",
        "org.dup.A.desktop",
        "org.dup.B.desktop",
    ] {
        tmp.write(&format!("flatpak/share/applications/{f}"), "");
    }
    cfg.tools.flatpak = tmp.tool(
        "bin/flatpak",
        r"printf 'org.gnome.Calculator\tGnome Calc\na.b\tTiny\ncom.example.Zed\tZed\norg.dup.A\tTwin\norg.dup.B\tTwin\norg.gone.App\tGone\n'",
    );
    let p = platform(cfg.clone());
    let dir = tmp.path("flatpak/share/applications");
    let calc = p
        .launch_target_for(&rec("Gnome Calc", "1", Flavor::Flatpak))
        .await
        .unwrap();
    assert_eq!(
        calc,
        Some(LaunchTarget {
            path: Some(format!("{}/org.gnome.Calculator.desktop", dir.display())),
            location: Some(dir.display().to_string()),
        })
    );
    assert_eq!(
        tmp.argv(&cfg.tools.flatpak),
        "list\n--app\n--columns=application,name\n"
    );
    let zed = p
        .launch_target_for(&rec("Zed", "1", Flavor::Flatpak))
        .await
        .unwrap();
    assert!(
        zed.unwrap()
            .path
            .unwrap()
            .ends_with("/com.example.Zed.desktop")
    );

    // No exact name (a prefix is not enough), two apps with the name, an app whose entry
    // is not exported, and no flatpak tool: no target, never a guess.
    for (name, why) in [
        ("Gnome", "prefix"),
        ("gnome calc", "case"),
        ("Twin", "ambiguous"),
        ("Gone", "entry not exported"),
        ("Nobody", "unknown"),
    ] {
        let t = p
            .launch_target_for(&rec(name, "1", Flavor::Flatpak))
            .await
            .unwrap();
        assert_eq!(t, None, "{why}");
    }
    let t = platform(config(&tmp))
        .launch_target_for(&rec("Gnome Calc", "1", Flavor::Flatpak))
        .await
        .unwrap();
    assert_eq!(t, None, "flatpak missing");
}

#[tokio::test]
async fn snap_and_other_flavours_launch_targets() {
    let tmp = Tmp::new();
    tmp.write("snap/share/applications/firefox_firefox.desktop", "");
    tmp.write("snap/share/applications/firefox_helper-tool.desktop", "");
    tmp.write("flatpak/share/applications/firefox.desktop", "");
    let p = platform(config(&tmp));
    let snap = p
        .launch_target_for(&rec("firefox", "130", Flavor::Snap))
        .await
        .unwrap()
        .unwrap();
    assert!(
        snap.path
            .unwrap()
            .ends_with("/snap/share/applications/firefox_firefox.desktop")
    );
    // Only deb, rpm, flatpak and snap rows have a package to ask.
    assert_eq!(
        p.launch_target_for(&rec("x", "1", Flavor::Msi))
            .await
            .unwrap(),
        None
    );
}

// ---- launching --------------------------------------------------------------------------

fn desktop_entry(exec: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Test\nExec={exec}\n[Desktop Action new]\nExec=false\n"
    )
}

#[tokio::test]
async fn desktop_entries_go_to_gio_launch_first() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    let entry = tmp.write("apps/test-app.desktop", &desktop_entry("true"));
    cfg.tools.gio = tmp.tool("gio", "exit 0");
    cfg.tools.gtk_launch = tmp.tool("gtk-launch", "exit 0");
    platform(cfg.clone()).launch(&entry).await.unwrap();
    assert_eq!(
        tmp.argv(&cfg.tools.gio),
        format!("launch\n{}\n", entry.display())
    );
    assert_eq!(
        tmp.argv(&cfg.tools.gtk_launch),
        "",
        "gio had already started it"
    );
}

#[tokio::test]
async fn desktop_entries_fall_back_to_gtk_launch_by_id() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    let entry = tmp.write("apps/Test.App.desktop", &desktop_entry("true"));
    cfg.tools.gio = tmp.tool("gio", "exit 1");
    cfg.tools.gtk_launch = tmp.tool("gtk-launch", "exit 0");
    platform(cfg.clone()).launch(&entry).await.unwrap();
    assert_eq!(tmp.argv(&cfg.tools.gtk_launch), "Test.App\n");
}

#[tokio::test]
async fn a_launcher_that_times_out_counts_as_started_and_nothing_else_is_tried() {
    // D8-F14: git-updater fell through to the next option after a timeout, which could
    // start the app twice.
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    cfg.launcher_timeout = Duration::from_millis(300);
    let marker = tmp.path("exec-ran");
    let app = tmp.tool("exec-app", &format!("touch '{}'", marker.display()));
    let entry = tmp.write("apps/slow.desktop", &desktop_entry(&app));
    cfg.tools.gio = tmp.tool("gio", "sleep 30");
    cfg.tools.gtk_launch = tmp.tool("gtk-launch", "exit 0");
    let started = Instant::now();
    platform(cfg.clone()).launch(&entry).await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(
        tmp.argv(&cfg.tools.gtk_launch),
        "",
        "gtk-launch ran after the timeout"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!marker.exists(), "Exec= ran after the timeout");

    // gtk-launch timing out stops the chain the same way.
    cfg.tools.gio = tmp.tool("gio2", "exit 1");
    cfg.tools.gtk_launch = tmp.tool("gtk-launch2", "sleep 30");
    platform(cfg).launch(&entry).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!marker.exists(), "Exec= ran after gtk-launch timed out");
}

#[tokio::test]
async fn desktop_entries_fall_back_to_their_exec_line() {
    let tmp = Tmp::new();
    let cfg = config(&tmp); // no launcher exists
    let marker = tmp.path("started-by-exec");
    let app = tmp.tool("exec-app", &format!("touch '{}'", marker.display()));
    // `%U` is a field code and must not reach the program; the other argument must.
    let entry = tmp.write(
        "apps/exec.desktop",
        &desktop_entry(&format!("{app} %U --flag")),
    );
    platform(cfg).launch(&entry).await.unwrap();
    assert!(
        eventually(10, || marker.exists()).await,
        "Exec= was not run"
    );
    assert_eq!(tmp.argv(&app), "--flag\n");
}

#[tokio::test]
async fn a_desktop_entry_nothing_can_start_is_an_error_not_an_xdg_open() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    cfg.tools.xdg_open = tmp.tool("xdg-open", "exit 0");
    // No launcher, and no Exec= to fall back to.
    let entry = tmp.write("apps/none.desktop", "[Desktop Entry]\nName=x\n");
    let err = platform(cfg.clone()).launch(&entry).await.unwrap_err();
    assert!(matches!(err, MoltError::Io { .. }), "{err:?}");
    // An Exec that cannot start is an error too.
    let entry = tmp.write("apps/bad.desktop", &desktop_entry("/no/such/program"));
    assert!(platform(cfg.clone()).launch(&entry).await.is_err());
    assert_eq!(
        tmp.argv(&cfg.tools.xdg_open),
        "",
        "a .desktop file was handed to xdg-open"
    );
}

#[tokio::test]
async fn an_appimage_is_started_directly() {
    let tmp = Tmp::new();
    let marker = tmp.path("appimage-ran");
    let image = tmp.tool("App-1.2.AppImage", &format!("touch '{}'", marker.display()));
    platform(config(&tmp))
        .launch(Path::new(&image))
        .await
        .unwrap();
    assert!(
        eventually(10, || marker.exists()).await,
        "the AppImage did not run"
    );

    // Not executable: refused, with an error that names the file.
    let plain = tmp.write("Plain.AppImage", "not a program");
    let err = platform(config(&tmp)).launch(&plain).await.unwrap_err();
    assert!(
        matches!(&err, MoltError::Io { path, .. } if path.ends_with("Plain.AppImage")),
        "{err:?}"
    );
    // A path that is not there.
    assert!(
        platform(config(&tmp))
            .launch(&tmp.path("gone"))
            .await
            .is_err()
    );
}

// ---- open -------------------------------------------------------------------------------

#[tokio::test]
async fn open_hands_the_target_to_xdg_open_as_one_argument() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    cfg.tools.xdg_open = tmp.tool("xdg-open", "exit 0");
    let p = platform(cfg.clone());
    p.open("https://github.com/o/r/releases").await.unwrap();
    assert_eq!(
        tmp.argv(&cfg.tools.xdg_open),
        "https://github.com/o/r/releases\n"
    );
    // Spaces and shell syntax are one argv entry, never parsed.
    let odd = tmp.path("My Apps; rm -rf x");
    fs::create_dir_all(&odd).unwrap();
    p.open(odd.to_str().unwrap()).await.unwrap();
    assert_eq!(
        tmp.argv(&cfg.tools.xdg_open),
        format!("{}\n", odd.display())
    );
}

/// R2 F7 (D8-F22): only `http(s)` addresses and paths that exist reach `xdg-open`. Any other
/// scheme (`file:`, `ms-settings:`, a handler someone registered) and a path that isn't
/// there are refused without starting anything.
#[tokio::test]
async fn open_takes_only_http_urls_and_existing_paths() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    cfg.tools.xdg_open = tmp.tool("xdg-open", "exit 0");
    let p = platform(cfg.clone());
    for refused in [
        "file:///usr/bin/xterm",
        "javascript:alert(1)",
        "ms-settings:privacy",
        "ftp://example.invalid/x",
        "tel:+15551234",
        "/no/such/folder",
        "relative/not/there",
    ] {
        let err = p.open(refused).await.unwrap_err();
        assert!(matches!(err, MoltError::Io { .. }), "{refused}: {err:?}");
        assert_eq!(
            tmp.argv(&cfg.tools.xdg_open),
            "",
            "xdg-open ran for {refused}"
        );
    }
    // Both kinds that are allowed get through, with any case in the scheme.
    p.open("HTTPS://example.invalid/releases").await.unwrap();
    assert_eq!(
        tmp.argv(&cfg.tools.xdg_open),
        "HTTPS://example.invalid/releases\n"
    );
    let file = tmp.write("notes/log.txt", "x");
    p.open(file.to_str().unwrap()).await.unwrap();
    assert_eq!(
        tmp.argv(&cfg.tools.xdg_open),
        format!("{}\n", file.display())
    );
}

#[tokio::test]
async fn open_reports_failure_and_refuses_option_lookalikes() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    cfg.tools.xdg_open = tmp.tool("xdg-open", "exit 4");
    let dir = tmp.path("some-dir");
    fs::create_dir_all(&dir).unwrap();
    let dir = dir.to_str().unwrap();
    let err = platform(cfg.clone()).open(dir).await.unwrap_err();
    assert!(
        matches!(&err, MoltError::Io { detail, .. } if detail.contains("exit 4")),
        "{err:?}"
    );

    cfg.tools.xdg_open = tmp.tool("xdg-open-ok", "exit 0");
    let p = platform(cfg.clone());
    for bad in ["", "--help", "-x"] {
        assert!(p.open(bad).await.is_err(), "{bad:?}");
    }
    assert_eq!(
        tmp.argv(&cfg.tools.xdg_open),
        "",
        "xdg-open ran for an option"
    );

    // Missing xdg-open is an error that says so.
    let err = platform(config(&tmp)).open(dir).await.unwrap_err();
    assert!(
        matches!(&err, MoltError::Io { detail, .. } if detail.contains("not installed")),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_slow_xdg_open_counts_as_started() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    cfg.tools.xdg_open = tmp.tool("xdg-open", "sleep 2");
    cfg.open_wait = Duration::from_millis(200);
    let started = Instant::now();
    platform(cfg)
        .open("https://example.invalid/")
        .await
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn open_installer_opens_an_existing_file_only() {
    let tmp = Tmp::new();
    let mut cfg = config(&tmp);
    cfg.tools.xdg_open = tmp.tool("xdg-open", "exit 0");
    let p = platform(cfg.clone());
    let pkg = tmp.write("stage/app_1.2.3_amd64.deb", "not a package");
    p.open_installer(&pkg).await.unwrap();
    assert_eq!(
        tmp.argv(&cfg.tools.xdg_open),
        format!("{}\n", pkg.display())
    );

    let err = p
        .open_installer(&tmp.path("stage/gone.deb"))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, MoltError::Io { detail, .. } if detail == "no such file"),
        "{err:?}"
    );
}

// ---- run (installers) -------------------------------------------------------------------

fn command(program: &str, args: &[&str]) -> InstallerCommand {
    InstallerCommand {
        program: program.to_owned(),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
    }
}

#[tokio::test]
async fn run_reports_the_exit_code() {
    let p = platform(config(&Tmp::new()));
    let long = Duration::from_secs(20);
    let ok = p.run(&command("true", &[]), long).await.unwrap();
    assert_eq!(
        ok,
        ProcessExit {
            code: Some(0),
            timed_out: false,
            needs_elevation: false
        }
    );
    let failed = p.run(&command("false", &[]), long).await.unwrap();
    assert_eq!(
        failed,
        ProcessExit {
            code: Some(1),
            timed_out: false,
            needs_elevation: false
        }
    );
}

#[tokio::test]
async fn run_kills_a_command_at_its_timeout() {
    let p = platform(config(&Tmp::new()));
    let started = Instant::now();
    let r = p
        .run(&command("sleep", &["30"]), Duration::from_millis(300))
        .await
        .unwrap();
    assert_eq!(
        r,
        ProcessExit {
            code: None,
            timed_out: true,
            needs_elevation: false
        }
    );
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn a_failed_system_package_install_asks_for_the_installer_window() {
    // Fake `dpkg` and `rpm` (git-updater flags any non-zero exit of these two).
    let tmp = Tmp::new();
    let p = platform(config(&tmp));
    let long = Duration::from_secs(20);
    for name in ["dpkg", "rpm"] {
        let tool = tmp.tool(&format!("bin-{name}/{name}"), "exit 2");
        let r = p
            .run(&command(&tool, &["-i", "/x.pkg"]), long)
            .await
            .unwrap();
        assert_eq!(
            r,
            ProcessExit {
                code: Some(2),
                timed_out: false,
                needs_elevation: true
            },
            "{name}"
        );
        assert_eq!(tmp.argv(&tool), "-i\n/x.pkg\n");
        let ok = tmp.tool(&format!("bin-ok-{name}/{name}"), "exit 0");
        let r = p.run(&command(&ok, &[]), long).await.unwrap();
        assert!(!r.needs_elevation && r.code == Some(0), "{name} succeeded");
    }
    // Another program's failure is just a failure.
    let other = tmp.tool("bin-other/installer", "exit 2");
    assert!(
        !p.run(&command(&other, &[]), long)
            .await
            .unwrap()
            .needs_elevation
    );
}

#[tokio::test]
async fn run_treats_a_refused_spawn_as_needing_elevation_and_a_missing_program_as_an_error() {
    let tmp = Tmp::new();
    let p = platform(config(&tmp));
    let long = Duration::from_secs(20);
    let not_executable = tmp.write("setup.run", "#!/bin/sh\n");
    let r = p
        .run(&command(&not_executable.to_string_lossy(), &[]), long)
        .await
        .unwrap();
    assert_eq!(
        r,
        ProcessExit {
            code: None,
            timed_out: false,
            needs_elevation: true
        }
    );
    let err = p
        .run(&command(&tmp.missing("dpkg"), &[]), long)
        .await
        .unwrap_err();
    assert!(matches!(err, MoltError::Io { .. }), "{err:?}");
}

#[test]
fn elevation_is_flagged_for_dpkg_and_rpm_failures_only() {
    assert!(needs_elevation("dpkg", Some(1)));
    assert!(needs_elevation("dpkg", None));
    assert!(needs_elevation("/usr/bin/rpm", Some(2)));
    assert!(!needs_elevation("dpkg", Some(0)));
    assert!(!needs_elevation("rpm-ostree", Some(1)));
    assert!(!needs_elevation("true", Some(1)));
}

/// The argv the engine passes to `run` for a `.deb`/`.rpm` comes from S8's
/// `installer_command`. Nothing is executed: only the command it builds is checked.
#[test]
fn installer_commands_for_deb_and_rpm_are_plain_dpkg_and_rpm_argv() {
    use molt_core::assets::installer_command;
    use molt_core::config::InstallerKind;
    let deb = installer_command(InstallerKind::Deb, "/stage/app.deb", &[]);
    assert_eq!(deb, command("dpkg", &["-i", "/stage/app.deb"]));
    let rpm = installer_command(InstallerKind::Rpm, "/stage/app.rpm", &[]);
    assert_eq!(rpm, command("rpm", &["-U", "--quiet", "/stage/app.rpm"]));
    let pinned = installer_command(
        InstallerKind::Deb,
        "/stage/app.deb",
        &["--force-confold".to_owned()],
    );
    assert_eq!(
        pinned,
        command("dpkg", &["--force-confold", "/stage/app.deb"])
    );
}

// ---- bundles ----------------------------------------------------------------------------

#[tokio::test]
async fn nothing_is_unpacked_or_verified_by_the_platform() {
    let tmp = Tmp::new();
    let p = platform(config(&tmp));
    assert_eq!(
        p.extract_bundle(&tmp.path("a.zip"), &tmp.path("out"))
            .await
            .unwrap(),
        Extracted::NotHandled
    );
    assert_eq!(
        p.verify_bundle(&tmp.path("out")).await.unwrap(),
        BundleCheck::NoBundle
    );
}

// ---- small pure helpers -----------------------------------------------------------------

#[test]
fn desktop_ids_drop_the_extension_case_insensitively() {
    assert_eq!(desktop_id("/a/b/org.x.App.desktop"), "org.x.App");
    assert_eq!(desktop_id("/a/b/Shout.DESKTOP"), "Shout");
    assert_eq!(desktop_id("plain.desktop"), "plain");
    assert_eq!(desktop_id(".desktop"), "");
}
