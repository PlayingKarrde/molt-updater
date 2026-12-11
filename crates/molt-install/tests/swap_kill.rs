//! A real process killed mid-swap. The child runs the swap through a gate that announces
//! every filesystem operation and waits for the parent's go-ahead; the parent kills it
//! (SIGKILL / TerminateProcess: no unwinding, no destructors) at operation k, for every k.
//! Then recovery runs in the parent and the app folder must be the old or the new version.

mod common;

use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use common::scenario::{Ending, run_swap, setup_swap};
use common::{TempDir, names, snapshot};
use molt_install::fs::{FsOps, StdFs};
use molt_install::swap;

const CHILD_ENV: &str = "MOLT_O3_KILL_CHILD";
const OP: &str = "MOLT-OP ";

/// Announces each operation on stdout and waits for a line on stdin before running it.
struct GateFs {
    n: AtomicUsize,
    stdin: Mutex<()>,
}

impl GateFs {
    fn gate(&self, name: &str) {
        let i = self.n.fetch_add(1, Ordering::SeqCst);
        let mut out = io::stdout().lock();
        writeln!(out, "{OP}{i} {name}").expect("stdout");
        out.flush().expect("flush");
        let mut line = String::new();
        let _one_at_a_time = self.stdin.lock().expect("stdin");
        io::stdin().lock().read_line(&mut line).expect("read");
    }
}

macro_rules! gated {
    ($( fn $name:ident(&self $(, $arg:ident : $ty:ty)*) -> $ret:ty; )*) => {
        impl FsOps for GateFs {
            $( fn $name(&self $(, $arg: $ty)*) -> $ret {
                self.gate(stringify!($name));
                StdFs.$name($($arg),*)
            } )*
        }
    };
}

gated! {
    fn exists(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<String>>;
    fn create_dir_all(&self, dir: &Path) -> io::Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove_dir_all(&self, dir: &Path) -> io::Result<()>;
    fn remove_dir(&self, dir: &Path) -> io::Result<()>;
    fn copy_file(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn copy_tree(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn walk(&self, root: &Path) -> io::Result<Vec<String>>;
    fn make_temp_dir(&self, parent: &Path, prefix: &str) -> io::Result<PathBuf>;
    fn create_dir(&self, dir: &Path) -> io::Result<()>;
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    fn read_file(&self, path: &Path) -> io::Result<Vec<u8>>;
    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    fn modified(&self, path: &Path) -> io::Result<SystemTime>;
    fn sync_file(&self, path: &Path) -> io::Result<()>;
}

/// The child's side. A no-op in a normal test run (the variable is unset); the parent runs
/// this binary with `--exact kill_child` and the variable set to the scenario's base dir.
#[test]
fn kill_child() {
    let Some(base) = std::env::var_os(CHILD_ENV) else {
        return;
    };
    let base = PathBuf::from(base);
    let c = setup_swap_existing(&base);
    let fs = GateFs {
        n: AtomicUsize::new(0),
        stdin: Mutex::new(()),
    };
    run_swap(&fs, &c, Ending::Commit).expect("swap");
    println!("{OP}done");
}

/// The scenario's paths and expectations, for a base the parent already laid out.
fn setup_swap_existing(base: &Path) -> common::scenario::SwapCase {
    // setup_swap is deterministic; re-running it on a fresh sibling gives the expected
    // trees without touching the real target.
    let shadow = TempDir::new("kill-shadow");
    let mut c = setup_swap(shadow.path(), false);
    c.base = base.to_path_buf();
    c.target = base.join("apps").join("App");
    c.journal = base.join("journal");
    c
}

/// Runs the child and kills it when it announces operation `k`. Returns how many
/// operations were announced (all of them, if it finished first).
fn run_child_killed_at(base: &Path, k: usize) -> (usize, bool) {
    let exe = std::env::current_exe().expect("test binary");
    let mut child = Command::new(exe)
        .args(["kill_child", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD_ENV, base)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn");
    let mut stdin = child.stdin.take().expect("stdin");
    let stdout = BufReader::new(child.stdout.take().expect("stdout"));
    let mut seen = 0;
    let mut finished = false;
    let mut lines = stdout.lines();
    for line in lines.by_ref() {
        let line = line.expect("line");
        // libtest prints "test kill_child ... " without a newline, so the first
        // announcement shares its line.
        let Some(at) = line.find(OP) else {
            continue;
        };
        let rest = &line[at + OP.len()..];
        if rest == "done" {
            finished = true;
            break;
        }
        if seen == k {
            child.kill().expect("kill");
            break;
        }
        seen += 1;
        writeln!(stdin, "go").expect("go");
        stdin.flush().expect("flush");
    }
    drop(stdin);
    if finished {
        lines.for_each(drop); // libtest's summary: read it, or the child dies on EPIPE
    }
    let status = child.wait().expect("wait");
    if finished {
        assert!(status.success(), "child failed: {status:?}");
    } else {
        assert!(!status.success(), "child was killed");
    }
    (seen, finished)
}

#[test]
fn a_process_killed_at_every_operation_recovers_to_old_or_new() {
    if std::env::var_os(CHILD_ENV).is_some() {
        return; // never recurse from the child
    }
    let (mut old, mut new) = (0, 0);
    let mut k = 0;
    loop {
        let tmp = TempDir::new("kill");
        let c = setup_swap(tmp.path(), false);
        let (_, finished) = run_child_killed_at(tmp.path(), k);
        for (target, r) in swap::recover_all(&StdFs, &c.journal) {
            r.unwrap_or_else(|e| panic!("kill at {k}: recovering {}: {e}", target.display()));
        }
        swap::recover(&StdFs, &c.journal, &c.target).expect("recover");
        let got = snapshot(&c.target);
        if got == c.old {
            old += 1;
        } else if got.as_ref() == Some(&c.new) {
            new += 1;
        } else {
            panic!("kill at {k}: neither old nor new: {got:#?}");
        }
        assert_eq!(
            names(c.target.parent().expect("apps")),
            ["App"],
            "kill at {k}"
        );
        assert_eq!(names(&c.journal), Vec::<String>::new(), "kill at {k}");
        if finished {
            break;
        }
        k += 1;
    }
    eprintln!("killed at {k} points: old {old}, new {new}");
    assert!(k >= 15, "only {k} operations");
    assert!(old > 0 && new > 0);
}
