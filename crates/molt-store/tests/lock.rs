//! The update lock between two real processes.
//!
//! The helper process is this same test binary, re-executed with `MOLT_STORE_TEST_ROLE`
//! set: `child_process` below does nothing in a normal run and plays one role when
//! spawned by the tests. Roles: `hold` takes the lock, says so, and keeps it until its
//! stdin closes; `try` takes it if it can and reports what it saw.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use molt_core::MoltError;
use molt_store::{MoltPaths, Store};

const ROLE: &str = "MOLT_STORE_TEST_ROLE";
const DIR: &str = "MOLT_STORE_TEST_DIR";
const MARK: &str = "MOLT-LOCK:";

fn store_in(dir: &Path) -> Store {
    Store::new(MoltPaths::at(dir.join("config"), dir.join("data")))
}

/// Plays a helper role when spawned by one of the tests; otherwise passes at once.
#[test]
fn child_process() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    let dir = std::env::var(DIR).expect("MOLT_STORE_TEST_DIR");
    let store = store_in(Path::new(&dir));
    let say = |msg: String| {
        // The harness has printed "test child_process ... " without a newline.
        println!("\n{MARK}{msg}");
        std::io::stdout().flush().unwrap();
    };
    match role.as_str() {
        "hold" => {
            let lock = store.acquire_update_lock().expect("child takes the lock");
            say(format!("HELD {}", std::process::id()));
            // Hold until the parent closes our stdin (or kills us).
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
            drop(lock);
            say("RELEASED".into());
        }
        "try" => {
            let holder = store.update_lock_holder();
            match store.acquire_update_lock() {
                Ok(_lock) => say("ACQUIRED".into()),
                Err(MoltError::UpdateLocked { pid }) => say(format!(
                    "LOCKED pid={} holder={}",
                    pid.map_or("none".to_string(), |p| p.to_string()),
                    holder.map_or("none".to_string(), |p| p.to_string()),
                )),
                Err(e) => say(format!("ERROR {e}")),
            }
        }
        other => panic!("unknown role {other}"),
    }
}

struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        // A failed assertion must not leave a helper holding the lock.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Helper {
    fn spawn(role: &str, dir: &Path) -> Helper {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "child_process",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(ROLE, role)
            .env(DIR, dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(msg) = line.strip_prefix(MARK) {
                    if tx.send(msg.to_string()).is_err() {
                        break;
                    }
                }
            }
        });
        let stdin = child.stdin.take();
        Helper {
            child,
            stdin,
            lines,
        }
    }

    /// The helper's next report. A hang is a failure, not a hung test run.
    fn next(&self) -> String {
        self.lines
            .recv_timeout(Duration::from_secs(60))
            .expect("the helper process said nothing")
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Lets a `hold` helper release the lock and exit, and waits for it.
    fn release(mut self) {
        drop(self.stdin.take());
        assert_eq!(self.next(), "RELEASED");
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn a_second_process_cannot_take_a_lock_this_process_holds() {
    let root = tempfile::tempdir().unwrap();
    let store = store_in(root.path());
    let lock = store.acquire_update_lock().unwrap();

    let mut helper = Helper::spawn("try", root.path());
    let me = std::process::id();
    assert_eq!(helper.next(), format!("LOCKED pid={me} holder={me}"));
    assert!(helper.child.wait().unwrap().success());

    // Once released, the other process gets it.
    drop(lock);
    let mut helper = Helper::spawn("try", root.path());
    assert_eq!(helper.next(), "ACQUIRED");
    assert!(helper.child.wait().unwrap().success());
}

#[test]
fn this_process_is_refused_while_another_holds_the_lock_and_gets_it_after() {
    let root = tempfile::tempdir().unwrap();
    let store = store_in(root.path());
    assert_eq!(store.update_lock_holder(), None);

    let holder = Helper::spawn("hold", root.path());
    let held = holder.next();
    assert_eq!(held, format!("HELD {}", holder.pid()));

    assert_eq!(
        store.acquire_update_lock().unwrap_err(),
        MoltError::UpdateLocked {
            pid: Some(holder.pid())
        }
    );
    assert_eq!(store.update_lock_holder(), Some(holder.pid()));

    holder.release();
    assert_eq!(store.update_lock_holder(), None);
    let lock = store.acquire_update_lock().unwrap();
    assert!(lock.path().ends_with("update.lock"));
}

#[test]
fn a_lock_left_by_a_killed_process_is_taken_over() {
    let root = tempfile::tempdir().unwrap();
    let store = store_in(root.path());

    let mut holder = Helper::spawn("hold", root.path());
    let dead_pid = holder.pid();
    assert_eq!(holder.next(), format!("HELD {dead_pid}"));
    // No chance to clean up: the process is killed while it holds the lock.
    holder.child.kill().unwrap();
    holder.child.wait().unwrap();

    // The lock file and the dead holder's pid file are still on disk.
    assert!(store.paths().lock_file().exists());
    assert_eq!(store.update_lock_holder(), None);
    let lock = store
        .acquire_update_lock()
        .expect("a dead holder's lock is free");

    // ...and the new holder is recorded, so a third process names the right pid.
    let mut helper = Helper::spawn("try", root.path());
    let me = std::process::id();
    assert_eq!(helper.next(), format!("LOCKED pid={me} holder={me}"));
    helper.child.wait().unwrap();
    drop(lock);
}

#[test]
fn within_one_process_a_second_acquire_is_refused_and_drop_releases() {
    let root = tempfile::tempdir().unwrap();
    let store = store_in(root.path());
    let first = store.acquire_update_lock().unwrap();
    let me = std::process::id();
    assert_eq!(
        store.acquire_update_lock().unwrap_err(),
        MoltError::UpdateLocked { pid: Some(me) }
    );
    // "Other than this one": the banner never reports the process itself.
    assert_eq!(store.update_lock_holder(), None);
    drop(first);
    let _second = store.acquire_update_lock().unwrap();
}

#[test]
fn dropping_the_lock_removes_the_pid_file_but_not_the_lock_file() {
    let root = tempfile::tempdir().unwrap();
    let store = store_in(root.path());
    let lock = store.acquire_update_lock().unwrap();
    let names_held = common::names(&store.paths().config_dir);
    assert_eq!(names_held, ["update.lock", "update.lock.pid"]);
    drop(lock);
    assert_eq!(common::names(&store.paths().config_dir), ["update.lock"]);
}
