//! The decisions behind starting things, as pure functions: which program may be started,
//! what counts as "needs elevation", and what `open` is willing to hand to the shell.

use std::path::{Component, Path, PathBuf};

/// `ERROR_ACCESS_DENIED`.
const ERROR_ACCESS_DENIED: i32 = 5;
/// `ERROR_ELEVATION_REQUIRED`: the program's manifest says `requireAdministrator` and the
/// caller isn't elevated.
const ERROR_ELEVATION_REQUIRED: i32 = 740;

/// Did starting the program fail for lack of elevation?
///
/// git-updater read `EACCES`, `EPERM` and libuv's -4092 on the spawn error as "needs
/// administrator rights" and fell back to the installer's own window. libuv reports both
/// `ERROR_ACCESS_DENIED` and `ERROR_ELEVATION_REQUIRED` as `EACCES`, so both count here. An
/// EDR that blocks the file looks the same as a missing manifest elevation from this side,
/// and ends up in the same place: the installer's own window, where the user decides.
pub(crate) fn spawn_needs_elevation(os_error: Option<i32>) -> bool {
    matches!(
        os_error,
        Some(ERROR_ACCESS_DENIED | ERROR_ELEVATION_REQUIRED)
    )
}

/// Programs that `run` and the installer openers refuse (D8-F22): PLAN §2 says no shell, and
/// an installer is a program, not a script.
const REFUSED_PROGRAMS: [&str; 9] = [
    "cmd",
    "powershell",
    "pwsh",
    "wscript",
    "cscript",
    "mshta",
    "bash",
    "sh",
    "wsl",
];

/// Script and shortcut files that a program start or `ShellExecute("open")` would run
/// through a script host (D8-F22, R2 F6). Rust's `Command` starts a `.bat` or `.cmd` through
/// `cmd.exe`, and the shell's "open" runs the rest. An installer is a program, never one of
/// these, so none is ever started, whatever it is called.
const REFUSED_EXTENSIONS: [&str; 14] = [
    "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "lnk", "scr",
    "msc",
];

/// Is this program a shell or script host, or a script file? The file stem is matched
/// against [`REFUSED_PROGRAMS`] and the extension against [`REFUSED_EXTENSIONS`], both ASCII
/// case-insensitively. Windows ignores trailing dots and spaces in a file name
/// (`setup.bat.` is `setup.bat`), so they are ignored here too.
pub(crate) fn is_shell(program: &Path) -> bool {
    let Some(name) = program.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let file = Path::new(name.trim_end_matches(['.', ' ']));
    let stem = file.file_stem().and_then(|s| s.to_str());
    let extension = file.extension().and_then(|e| e.to_str());
    stem.is_some_and(|stem| {
        REFUSED_PROGRAMS
            .iter()
            .any(|shell| stem.eq_ignore_ascii_case(shell))
    }) || extension.is_some_and(|ext| {
        REFUSED_EXTENSIONS
            .iter()
            .any(|refused| ext.eq_ignore_ascii_case(refused))
    })
}

/// Is `path` inside `dir`? Compared component by component, ASCII case-insensitively (a
/// Windows path is), after the caller has resolved both so `..` and 8.3 short names are gone.
pub(crate) fn is_inside(dir: &Path, path: &Path) -> bool {
    let norm = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| match c {
                Component::Normal(s) => s.to_string_lossy().to_ascii_lowercase(),
                other => other.as_os_str().to_string_lossy().to_ascii_lowercase(),
            })
            .collect()
    };
    let (dir, path) = (norm(dir), norm(path));
    !dir.is_empty() && path.len() > dir.len() && path[..dir.len()] == dir[..]
}

/// The program `run` starts for an [`InstallerCommand`](molt_core::assets::InstallerCommand).
///
/// `msiexec` is a system tool and is always the one in `System32`, never found through
/// `PATH`. Anything else is a downloaded installer's own path, which must be absolute so no
/// search order is involved.
pub(crate) fn resolve_program(program: &str, system32: &Path) -> Result<PathBuf, String> {
    if program.eq_ignore_ascii_case("msiexec") || program.eq_ignore_ascii_case("msiexec.exe") {
        return Ok(system32.join("msiexec.exe"));
    }
    let path = Path::new(program);
    if program.is_empty() || !path.is_absolute() {
        return Err(format!("{program:?} is not an absolute path"));
    }
    Ok(path.to_path_buf())
}

/// The processes that descend from `root` and should die with it, deepest first, from a
/// `(pid, parent pid)` list (`taskkill /T`), each with the start time it was judged by.
///
/// A parent pid can outlive its parent and be reused, so a child counts only when it
/// started after the process it hangs from, which `created` (a start time, `None` when
/// unreadable) must show; a process whose age can't be read is left alone. `protect` is
/// never included, nor anything below it: the caller's own process.
///
/// The start time comes back with each pid so that the kill can check it again on the
/// handle it terminates through (D8-F22): a child that exits and whose pid is reused between
/// this list and the kill is then not touched.
pub(crate) fn descendants(
    processes: &[(u32, u32)],
    root: u32,
    protect: u32,
    created: impl Fn(u32) -> Option<u64>,
) -> Vec<(u32, u64)> {
    let mut found = vec![(root, created(root))];
    let mut next = 0;
    while next < found.len() {
        let (parent, parent_started) = found[next];
        next += 1;
        let Some(parent_started) = parent_started else {
            continue;
        };
        for &(pid, ppid) in processes {
            if ppid == parent
                && pid != 0
                && pid != protect
                && !found.iter().any(|f| f.0 == pid)
                && let Some(started) = created(pid).filter(|s| *s >= parent_started)
            {
                found.push((pid, Some(started)));
            }
        }
    }
    found.remove(0);
    found.reverse();
    found
        .into_iter()
        .filter_map(|(pid, started)| Some((pid, started?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevation_errors_are_the_two_codes_node_called_eacces() {
        assert!(spawn_needs_elevation(Some(740)));
        assert!(spawn_needs_elevation(Some(5)));
        assert!(!spawn_needs_elevation(Some(2))); // file not found
        assert!(!spawn_needs_elevation(Some(193))); // not a valid Win32 application
        assert!(!spawn_needs_elevation(None));
    }

    #[test]
    fn shells_and_script_hosts_are_refused() {
        for shell in [
            "C:/Windows/System32/cmd.exe",
            "C:/Windows/System32/CMD.EXE",
            "C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe",
            "C:/Program Files/PowerShell/7/pwsh.exe",
            "C:/Windows/System32/wscript.exe",
            "/usr/bin/sh",
        ] {
            assert!(is_shell(Path::new(shell)), "{shell}");
        }
        for ok in [
            "C:/Downloads/setup.exe",
            "C:/Downloads/cmdline-tools-setup.exe",
            "C:/Downloads/shell.exe",
            "C:/Windows/System32/msiexec.exe",
            "C:/Downloads/Setup.MSI",
            // The extension is what is read, not a name that merely contains it.
            "C:/Downloads/jsonview.exe",
            "C:/Downloads/bat.exe",
            "C:/Downloads/setup.bat.exe",
            "C:/Downloads/setup",
        ] {
            assert!(!is_shell(Path::new(ok)), "{ok}");
        }
    }

    /// R2 F6 (D8-F22): script files are refused by extension, in any case, however the
    /// name is padded (Windows drops trailing dots and spaces).
    #[test]
    fn script_files_are_refused_by_extension_in_any_case() {
        assert!(is_shell(Path::new("C:/Downloads/setup.BAT")));
        for ext in REFUSED_EXTENSIONS {
            for name in [
                format!("C:/Downloads/setup.{ext}"),
                format!("C:/Downloads/setup.{}", ext.to_ascii_uppercase()),
                format!(
                    "C:\\Downloads\\Mixed.{}{}",
                    ext[..1].to_ascii_uppercase(),
                    &ext[1..]
                ),
                format!("C:/Downloads/setup.{ext}."),
                format!("C:/Downloads/setup.{ext} "),
            ] {
                assert!(is_shell(Path::new(&name)), "{name}");
            }
        }
        assert_eq!(REFUSED_EXTENSIONS.len(), 14);
    }

    #[test]
    fn inside_is_by_whole_components_and_ignores_case() {
        let temp = Path::new("/users/me/appdata/local/temp");
        assert!(is_inside(
            temp,
            Path::new("/users/me/appdata/local/temp/a.exe")
        ));
        assert!(is_inside(
            temp,
            Path::new("/Users/Me/AppData/Local/TEMP/x/y.exe")
        ));
        // A sibling that shares a prefix is not inside.
        assert!(!is_inside(
            temp,
            Path::new("/users/me/appdata/local/temporary/a.exe")
        ));
        // The directory itself is not "inside" itself.
        assert!(!is_inside(temp, temp));
        assert!(!is_inside(temp, Path::new("/users/me/downloads/a.exe")));
        assert!(!is_inside(Path::new(""), Path::new("/a")));
    }

    #[test]
    fn msiexec_is_the_system_one_and_everything_else_must_be_absolute() {
        let sys = Path::new("/win/system32");
        for name in ["msiexec", "MsiExec.exe", "MSIEXEC"] {
            assert_eq!(
                resolve_program(name, sys),
                Ok(PathBuf::from("/win/system32/msiexec.exe")),
                "{name}"
            );
        }
        let abs = if cfg!(windows) {
            "C:\\data\\setup.exe"
        } else {
            "/data/setup.exe"
        };
        assert_eq!(resolve_program(abs, sys), Ok(PathBuf::from(abs)));
        for bad in ["setup.exe", "", ".\\setup.exe", "msiexec2"] {
            assert!(resolve_program(bad, sys).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_tree_kill_takes_children_before_parents_and_only_real_children() {
        // 10 -> 11 -> 12, 10 -> 13; 20 claims parent 10 but started before it (a reused pid);
        // 30 is unrelated; 14's age is unreadable.
        let procs = [
            (10, 1),
            (11, 10),
            (12, 11),
            (13, 10),
            (20, 10),
            (30, 1),
            (14, 10),
        ];
        let started = |pid: u32| match pid {
            10 => Some(100),
            11 => Some(110),
            12 => Some(120),
            13 => Some(130),
            20 => Some(50),
            30 => Some(10),
            _ => None,
        };
        assert_eq!(
            descendants(&procs, 10, 999, started),
            vec![(12, 120), (13, 130), (11, 110)]
        );
        // Nothing hangs from a process we can't date, or from a pid that isn't there.
        assert_eq!(
            descendants(&procs, 14, 999, started),
            Vec::<(u32, u64)>::new()
        );
        assert_eq!(
            descendants(&procs, 77, 999, started),
            Vec::<(u32, u64)>::new()
        );
    }

    #[test]
    fn a_tree_kill_never_includes_the_protected_pid_or_what_hangs_below_it() {
        let procs = [(11, 10), (12, 11), (13, 10)];
        let started = |pid: u32| Some(u64::from(pid));
        assert_eq!(descendants(&procs, 10, 11, started), vec![(13, 13)]);
    }

    #[test]
    fn a_tree_kill_survives_a_cycle_and_pid_zero() {
        let procs = [(0, 0), (10, 11), (11, 10)];
        let started = |pid: u32| Some(u64::from(pid));
        // 10 is the root; 11 hangs from it; 10 hangs from 11 but is already in the tree.
        assert_eq!(descendants(&procs, 10, 999, started), vec![(11, 11)]);
        assert_eq!(
            descendants(&procs, 0, 999, started),
            Vec::<(u32, u64)>::new()
        );
    }
}
