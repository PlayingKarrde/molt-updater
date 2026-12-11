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

/// Programs that `run` and the installer openers refuse: PLAN §2 says no shell, and an
/// installer is a program, not a script.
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

/// Is this program a shell or script host? Matched on the file stem, ASCII case-insensitive.
pub(crate) fn is_shell(program: &Path) -> bool {
    let Some(stem) = program.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    REFUSED_PROGRAMS
        .iter()
        .any(|shell| stem.eq_ignore_ascii_case(shell))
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
/// `(pid, parent pid)` list (`taskkill /T`).
///
/// A parent pid can outlive its parent and be reused, so a child counts only when it
/// started after the process it hangs from, which `created` (a start time, `None` when
/// unreadable) must show; a process whose age can't be read is left alone. `protect` is
/// never included, nor anything below it: the caller's own process.
pub(crate) fn descendants(
    processes: &[(u32, u32)],
    root: u32,
    protect: u32,
    created: impl Fn(u32) -> Option<u64>,
) -> Vec<u32> {
    let mut found = vec![root];
    let mut next = 0;
    while next < found.len() {
        let parent = found[next];
        next += 1;
        let Some(parent_started) = created(parent) else {
            continue;
        };
        for &(pid, ppid) in processes {
            if ppid == parent
                && pid != 0
                && pid != protect
                && !found.contains(&pid)
                && created(pid).is_some_and(|started| started >= parent_started)
            {
                found.push(pid);
            }
        }
    }
    found.remove(0);
    found.reverse();
    found
}

/// What `Platform::open` will hand to the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    /// An `http` or `https` address.
    Url,
    /// A folder or file on disk (the caller checks it exists).
    Path,
    /// Anything else: another URL scheme, or nothing.
    Refused,
}

/// Sort an `open` target. `open` is for release pages, folders and log files, never for
/// `file:`, `ms-settings:`, `javascript:` or whatever else a string could name.
pub fn classify_open_target(target: &str) -> OpenKind {
    if target.trim().is_empty() || target.chars().any(char::is_control) {
        return OpenKind::Refused;
    }
    // A scheme is two or more letters/digits/`+.-` then `:`; one letter is a drive.
    if let Some((scheme, _)) = target.split_once(':')
        && scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    {
        return if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
            OpenKind::Url
        } else {
            OpenKind::Refused
        };
    }
    OpenKind::Path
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
        ] {
            assert!(!is_shell(Path::new(ok)), "{ok}");
        }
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
        assert_eq!(descendants(&procs, 10, 999, started), vec![12, 13, 11]);
        // Nothing hangs from a process we can't date, or from a pid that isn't there.
        assert_eq!(descendants(&procs, 14, 999, started), Vec::<u32>::new());
        assert_eq!(descendants(&procs, 77, 999, started), Vec::<u32>::new());
    }

    #[test]
    fn a_tree_kill_never_includes_the_protected_pid_or_what_hangs_below_it() {
        let procs = [(11, 10), (12, 11), (13, 10)];
        let started = |pid: u32| Some(u64::from(pid));
        assert_eq!(descendants(&procs, 10, 11, started), vec![13]);
    }

    #[test]
    fn a_tree_kill_survives_a_cycle_and_pid_zero() {
        let procs = [(0, 0), (10, 11), (11, 10)];
        let started = |pid: u32| Some(u64::from(pid));
        // 10 is the root; 11 hangs from it; 10 hangs from 11 but is already in the tree.
        assert_eq!(descendants(&procs, 10, 999, started), vec![11]);
        assert_eq!(descendants(&procs, 0, 999, started), Vec::<u32>::new());
    }

    #[test]
    fn open_takes_http_urls_and_paths_only() {
        use OpenKind::*;
        for (target, want) in [
            ("https://github.com/o/r/releases/tag/v1", Url),
            ("HTTP://example.invalid/x", Url),
            ("C:\\Users\\Someone\\AppData\\Roaming\\Molt", Path),
            ("c:/apps/Foo", Path),
            ("\\\\server\\share\\logs", Path),
            ("relative\\dir", Path),
            ("file:///C:/Windows/System32/calc.exe", Refused),
            ("ms-settings:privacy", Refused),
            ("javascript:alert(1)", Refused),
            ("ftp://example.invalid/x", Refused),
            ("", Refused),
            ("   ", Refused),
            ("https://example.invalid/\nx", Refused),
        ] {
            assert_eq!(classify_open_target(target), want, "{target:?}");
        }
    }
}
