//! Subprocess helpers for the Linux and macOS implementations: argv only, never a shell,
//! every wait bounded by a timeout (git-updater `src/platform/exec.js`).

use std::ffi::OsStr;
use std::io;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::time::timeout;

/// A finished (or timed-out) subprocess whose output was captured.
#[derive(Debug)]
pub(crate) struct Captured {
    /// The exit status; `None` when killed by a signal, which includes the watchdog.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    /// Apple's tools put the reason for a failure here. Linux has no use for it.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub stderr: Vec<u8>,
    /// The watchdog killed it: it was still running at the limit.
    pub timed_out: bool,
}

impl Captured {
    /// stdout when the tool exited 0, `""` otherwise: git-updater's `run()`. A tool that is
    /// missing, fails or hangs has nothing to contribute, which is not an error.
    pub fn stdout_if_ok(&self) -> String {
        if self.code == Some(0) {
            String::from_utf8_lossy(&self.stdout).into_owned()
        } else {
            String::new()
        }
    }
}

/// Run `program args...` with stdin closed, capture stdout and stderr (a full pipe would
/// block the child), and kill it when `limit` passes.
///
/// `Err` only when the program could not be started (not on PATH, not executable).
pub(crate) async fn capture<S: AsRef<OsStr>>(
    program: &str,
    args: &[S],
    limit: Duration,
) -> io::Result<Captured> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let (mut out, mut err) = (child.stdout.take(), child.stderr.take());
    let work = async {
        let (mut o, mut e) = (Vec::new(), Vec::new());
        let read_out = async {
            if let Some(out) = out.as_mut() {
                let _ = out.read_to_end(&mut o).await;
            }
        };
        let read_err = async {
            if let Some(err) = err.as_mut() {
                let _ = err.read_to_end(&mut e).await;
            }
        };
        let (status, (), ()) = tokio::join!(child.wait(), read_out, read_err);
        (status, o, e)
    };
    let finished = timeout(limit, work).await;
    match finished {
        Ok((status, stdout, stderr)) => Ok(Captured {
            code: status?.code(),
            stdout,
            stderr,
            timed_out: false,
        }),
        Err(_) => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            Ok(Captured {
                code: None,
                stdout: Vec::new(),
                stderr: Vec::new(),
                timed_out: true,
            })
        }
    }
}

/// How [`run_quiet`] ended.
#[derive(Debug)]
pub(crate) enum Finished {
    Exited(ExitStatus),
    TimedOut,
}

/// Run a program to completion with no stdin and its output discarded (git-updater
/// `spawnSync(..., { stdio: 'ignore', timeout })`), killing it when `limit` passes.
pub(crate) async fn run_quiet<S: AsRef<OsStr>>(
    program: &OsStr,
    args: &[S],
    limit: Duration,
) -> io::Result<Finished> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let finished = timeout(limit, child.wait()).await;
    match finished {
        Ok(status) => Ok(Finished::Exited(status?)),
        Err(_) => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            Ok(Finished::TimedOut)
        }
    }
}

/// Start a program and let go of it (git-updater `spawnDetached`): the app must outlive
/// the click that started it. It gets its own process group so a signal sent to Molt's
/// group does not reach it, and no stdio, so it holds none of Molt's pipes.
///
/// Returns once the OS has started it. An app that starts and then exits on its own is
/// indistinguishable from a successful launch, and belongs to the app.
#[cfg(target_os = "linux")]
pub(crate) fn spawn_detached<S: AsRef<OsStr>>(program: &OsStr, args: &[S]) -> io::Result<()> {
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(false)
        .spawn()?;
    // Dropping the handle does not kill it; tokio reaps it in the background.
    drop(child);
    Ok(())
}

/// Start a program, give it `wait` to finish, and report a failure exit. A program still
/// running after `wait` is treated as started and left alone: `xdg-open` stays attached to
/// the browser it launched on some desktops, and that is success, not a hang.
#[cfg(target_os = "linux")]
pub(crate) async fn start_and_check<S: AsRef<OsStr>>(
    program: &str,
    args: &[S],
    wait: Duration,
) -> io::Result<Option<ExitStatus>> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(false)
        .spawn()?;
    match timeout(wait, child.wait()).await {
        Ok(status) => Ok(Some(status?)),
        Err(_) => Ok(None),
    }
}
