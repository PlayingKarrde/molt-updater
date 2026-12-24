//! The bugs the Phase 3 gate review (R3) found, each with the case that showed it.

mod common;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use common::*;
use molt_core::config::{AppDef, Category, Config};

use molt_core::error::RateLimitKind;
use molt_core::state::InstalledRecord;
use molt_core::status::{QueueReason, RowState};
use molt_core::{AppType, MoltError};
use molt_engine::command::{Selection, UpdateScope};
use molt_engine::event::Event;
use molt_engine::{Command, EngineDeps, EngineSettings};
use molt_install::fs::{FsOps, StdFs};
use molt_store::MemorySecretStore;

fn update(apps: Selection) -> Command {
    Command::Update {
        apps,
        scope: UpdateScope::UpdatesAndInstalls,
        include_held: false,
        dry_run: false,
    }
}

/// `name` has a v2 zip holding one file, `tool`, that says `body`.
fn publish(env: &Env, name: &str, tag: &str, body: &str) {
    let asset = format!("{name}-{tag}-linux-x64.zip");
    env.releases.set(name, release(tag, &[&asset]));
    env.releases.file(&asset, zip_bytes(&[("tool", body)]));
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(&path).unwrap_or_else(|e| format!("<{e}>"))
}

/// What another Molt process (the CLI beside the window) does when it installs `name`.
fn installed_by_another(env: &Env, name: &str, dir: &Path, tag: &str, body: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("tool"), body).unwrap();
    let store = env.store();
    let mut state = store.load_state().unwrap();
    state.apps.insert(
        key(name, AppType::Portable),
        InstalledRecord {
            tag: tag.into(),
            version: tag.trim_start_matches('v').into(),
            asset_name: None,
            installed_at: None,
            files: vec!["tool".into()],
            extra: Default::default(),
        },
    );
    store.save_state(&state).unwrap();
}

/// Swaps of different folders run in parallel, and each ends with a read-change-write of
/// state.json: none may lose another's record.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn parallel_installs_keep_every_record() {
    let mut env = Env::new(linux());
    env.limits.downloads = 40;
    env.limits.net = 40;
    let names: Vec<String> = (0..40).map(|i| format!("app{i}")).collect();
    let apps = env.apps_dir();
    env.write_config(names.iter().map(|n| portable(n, &apps.join(n))).collect());
    for n in &names {
        publish(&env, n, "v2.0.0", "v2");
    }
    let mut e = env.start();
    e.ready().await;
    e.send(update(Selection::All)).await.unwrap();
    let s = e.batch_done().await;
    assert_eq!(s.counts.installed, 40, "{s:?}");
    assert_eq!(env.store().load_state().unwrap().apps.len(), 40);
    e.stop().await;
}

/// `StdFs`, except that startup recovery's first look at the journal folder takes a while,
/// and anything another task changes on disk meanwhile is counted.
#[derive(Clone)]
struct SlowRecovery(Arc<Slow>);

struct Slow {
    journal: PathBuf,
    looked: AtomicBool,
    recovering: AtomicBool,
    changes: AtomicUsize,
}

impl SlowRecovery {
    fn change(&self) {
        if self.0.recovering.load(Ordering::SeqCst) {
            self.0.changes.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl FsOps for SlowRecovery {
    fn exists(&self, path: &Path) -> bool {
        StdFs.exists(path)
    }
    fn is_dir(&self, path: &Path) -> bool {
        StdFs.is_dir(path)
    }
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<String>> {
        if dir == self.0.journal && !self.0.looked.swap(true, Ordering::SeqCst) {
            self.0.recovering.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(1500));
            self.0.recovering.store(false, Ordering::SeqCst);
        }
        StdFs.read_dir(dir)
    }
    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        self.change();
        StdFs.create_dir_all(dir)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.change();
        StdFs.rename(from, to)
    }
    fn remove_dir_all(&self, dir: &Path) -> io::Result<()> {
        StdFs.remove_dir_all(dir)
    }
    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        StdFs.remove_dir(dir)
    }
    fn copy_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        StdFs.copy_file(from, to)
    }
    fn copy_tree(&self, from: &Path, to: &Path) -> io::Result<()> {
        StdFs.copy_tree(from, to)
    }
    fn walk(&self, root: &Path) -> io::Result<Vec<String>> {
        StdFs.walk(root)
    }
    fn make_temp_dir(&self, parent: &Path, prefix: &str) -> io::Result<PathBuf> {
        self.change();
        StdFs.make_temp_dir(parent, prefix)
    }
    fn create_dir(&self, dir: &Path) -> io::Result<()> {
        self.change();
        StdFs.create_dir(dir)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        StdFs.remove_file(path)
    }
    fn read_file(&self, path: &Path) -> io::Result<Vec<u8>> {
        StdFs.read_file(path)
    }
    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.change();
        StdFs.write_atomic(path, bytes)
    }
    fn modified(&self, path: &Path) -> io::Result<SystemTime> {
        StdFs.modified(path)
    }
    fn sync_file(&self, path: &Path) -> io::Result<()> {
        StdFs.sync_file(path)
    }
}

/// Recovery that had to wait for the update lock rolls back every journal it finds, so no
/// job may start a swap until it is over: also not a second job sharing the lock.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_swap_starts_while_deferred_recovery_runs() {
    let env = Env::new(linux());
    let apps = env.apps_dir();
    let names = ["one", "two", "three"];
    env.write_config(names.iter().map(|n| portable(n, &apps.join(n))).collect());
    for n in names {
        publish(&env, n, "v2.0.0", "v2");
    }
    let fs = SlowRecovery(Arc::new(Slow {
        journal: env.paths.journal_dir(),
        looked: AtomicBool::new(false),
        recovering: AtomicBool::new(false),
        changes: AtomicUsize::new(0),
    }));
    let lock = env.store().acquire_update_lock().unwrap();
    let (handle, events) = molt_engine::spawn(
        EngineDeps {
            platform: env.platform.clone(),
            releases: env.releases.clone(),
            fs: fs.clone(),
            secrets: MemorySecretStore::new(),
            clock: env.clock.clone(),
            store: env.store(),
        },
        EngineSettings {
            limits: env.limits.clone(),
            molt_version: "0.1.0".into(),
            self_repo: repo("molt"),
            check_on_open: false,
            env_token: false,
        },
    );
    let mut e = Engine {
        handle,
        events,
        seen: Vec::new(),
    };
    e.ready().await;
    e.send(update(Selection::All)).await.unwrap();
    e.until("queued for the update lock", |ev| {
        matches!(ev, Event::AppState { app }
            if matches!(app.state, RowState::Queued { reason: QueueReason::UpdateLock, .. }))
    })
    .await;
    drop(lock);
    let s = e.batch_done().await;
    assert_eq!(s.counts.installed, 3, "{s:?}");
    assert!(fs.0.looked.load(Ordering::SeqCst), "recovery ran");
    assert_eq!(fs.0.changes.load(Ordering::SeqCst), 0);
    e.stop().await;
}

/// A job that waits in the queue installs where the app lives when its turn comes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_changed_while_queued_is_where_the_update_goes() {
    let mut env = Env::new(linux());
    env.limits.downloads = 1;
    let (old, new) = (env.apps_dir().join("old"), env.apps_dir().join("new"));
    let mut tool = AppDef::new(repo("tool"), AppType::Portable);
    tool.category = Some("Games".into());
    env.store()
        .save_config(&Config {
            categories: vec![Category {
                name: "Games".into(),
                dir: old.to_string_lossy().into_owned(),
                extra: Default::default(),
            }],
            apps: vec![portable("slow", &env.apps_dir().join("slow")), tool],
            ..Config::default()
        })
        .unwrap();
    installed_by_another(&env, "tool", &old.join("tool"), "v1.0.0", "v1");
    publish(&env, "slow", "v2.0.0", "v2");
    publish(&env, "tool", "v2.0.0", "v2");
    *env.releases.0.chunk_delay.lock().unwrap() = Duration::from_millis(300);
    // `slow` gets the only download slot.
    env.releases.delay("tool", Duration::from_millis(300));
    let mut e = env.start();
    e.ready().await;
    let slow = key("slow", AppType::Portable);
    e.send(update(Selection::All)).await.unwrap();
    e.until("slow downloads", |ev| {
        matches!(ev, Event::AppState { app } if app.key == slow && app.state == RowState::Downloading)
    })
    .await;
    e.send(Command::EditCategory {
        name: "Games".into(),
        rename: None,
        dir: Some(new.to_string_lossy().into_owned()),
    })
    .await
    .unwrap();
    let s = e.batch_done().await;
    assert_eq!(s.counts.failed, 0, "{s:?}");
    assert_eq!(read(new.join("tool/tool")), "v2");
    assert!(!old.join("tool").exists(), "nothing left in the old folder");
    e.stop().await;
}

/// The window can stay open for days while the CLI updates apps beside it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_another_molt_installed_is_seen() {
    let env = Env::new(linux());
    let dir = env.apps_dir().join("tool");
    env.write_config(vec![portable("tool", &dir)]);
    installed_by_another(&env, "tool", &dir, "v1.0.0", "v1");
    publish(&env, "tool", "v2.0.0", "v2");
    let mut e = env.start();
    e.ready().await;
    let s = e.check(Selection::All).await;
    assert_eq!(s.counts.available, 1, "{s:?}");

    installed_by_another(&env, "tool", &dir, "v2.0.0", "v2 by the CLI");
    let s = e.check(Selection::All).await;
    assert_eq!(s.counts.current, 1, "{s:?}");
    e.stop().await;
}

/// Waiting for another Molt's update lock, and that Molt updates the same app: there is
/// nothing left to do.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_app_updated_while_waiting_for_the_lock_is_not_installed_again() {
    let env = Env::new(linux());
    let dir = env.apps_dir().join("tool");
    env.write_config(vec![portable("tool", &dir)]);
    installed_by_another(&env, "tool", &dir, "v1.0.0", "v1");
    publish(&env, "tool", "v2.0.0", "v2");
    let mut e = env.start();
    e.ready().await;
    let lock = env.store().acquire_update_lock().unwrap();
    e.send(update(Selection::All)).await.unwrap();
    e.until("queued for the update lock", |ev| {
        matches!(ev, Event::AppState { app }
            if matches!(app.state, RowState::Queued { reason: QueueReason::UpdateLock, .. }))
    })
    .await;
    installed_by_another(&env, "tool", &dir, "v2.0.0", "v2 by the CLI");
    drop(lock);
    let s = e.batch_done().await;
    assert_eq!((s.counts.current, s.counts.updated), (1, 0), "{s:?}");
    assert_eq!(read(dir.join("tool")), "v2 by the CLI");
    e.stop().await;
}

/// After an install only that app's entry is re-read. The next check must not go on using
/// that entry: the user can update the app outside Molt.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_later_check_looks_at_the_inventory_again() {
    let env = Env::new(linux());
    let mut def = installer("tool");
    def.installer_kind = Some(molt_core::config::InstallerKind::Deb);
    env.write_config(vec![def]);
    env.platform.set_inventory(vec![record("tool", "1.0.0")]);
    env.platform
        .0
        .installs
        .lock()
        .unwrap()
        .insert("tool_2.0.0".into(), record("tool", "2.0.0"));
    env.releases
        .set("tool", release("v2.0.0", &["tool_2.0.0_amd64.deb"]));
    env.releases
        .file("tool_2.0.0_amd64.deb", b"!<arch>\ndebian-binary".to_vec());
    let mut e = env.start();
    e.ready().await;
    let k = key("tool", AppType::Installer);
    e.send(update(Selection::All)).await.unwrap();
    let s = e.batch_done().await;
    assert_eq!(s.counts.updated, 1, "{s:?}");

    env.platform.set_inventory(vec![record("tool", "3.0.0")]);
    env.releases
        .set("tool", release("v3.0.0", &["tool_3.0.0_amd64.deb"]));
    let s = e.check(Selection::Apps(vec![k])).await;
    assert_eq!(s.counts.current, 1, "{s:?}");
    e.stop().await;
}

/// Brave installs as `152.1.94.110` and tags `v1.94.117`, so the version Molt compares is
/// not the one the system lists. The watcher must compare like with like.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_watcher_waits_when_the_installed_version_has_extra_parts() {
    let env = Env::new(windows());
    env.write_config(vec![installer("tool")]);
    env.platform
        .set_inventory(vec![record("tool", "152.1.94.110")]);
    env.releases
        .set("tool", release("v1.94.117", &["tool-1.94.117-setup.exe"]));
    env.releases
        .file("tool-1.94.117-setup.exe", b"MZ unknown".to_vec());
    let mut e = env.start();
    e.ready().await;
    e.send(update(Selection::All)).await.unwrap();
    e.batch_done().await;
    // The first look comes after 3 s; the installer window is still open.
    tokio::time::sleep(Duration::from_millis(3600)).await;
    let row = e.row(&key("tool", AppType::Installer)).await;
    assert!(
        matches!(row.state, RowState::WaitingInstaller { .. }),
        "{:?}",
        row.state
    );
    e.stop().await;
}

/// Many projects call their installer `setup.exe`. Each window must be that app's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn installers_with_one_name_are_kept_apart() {
    let env = Env::new(windows());
    env.write_config(vec![installer("one"), installer("two")]);
    for name in ["one", "two"] {
        let mut rel = release("v2.0.0", &["setup.exe"]);
        rel.assets[0].download_url = format!("https://downloads.example.test/{name}");
        env.releases.set(name, rel);
        env.releases
            .file(name, format!("MZ unknown {name}").into_bytes());
    }
    let mut e = env.start();
    e.ready().await;
    e.send(update(Selection::All)).await.unwrap();
    let s = e.batch_done().await;
    assert_eq!(s.counts.failed, 0, "{s:?}");
    let opened = env.platform.0.installers_opened.lock().unwrap().clone();
    let mut bodies: Vec<String> = opened.into_iter().map(read).collect();
    bodies.sort();
    assert_eq!(bodies, ["MZ unknown one", "MZ unknown two"]);
    e.stop().await;
}

/// A pause during the checksums lookup goes back to `queued`: the download hasn't begun,
/// and `downloading` would lock the row's settings.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pause_before_the_download_returns_to_queued() {
    let env = Env::new(linux());
    env.write_config(vec![portable("tool", &env.apps_dir().join("tool"))]);
    publish(&env, "tool", "v2.0.0", "v2");
    env.releases
        .0
        .checksum_errors
        .lock()
        .unwrap()
        .push_back(MoltError::RateLimited {
            limit: RateLimitKind::Secondary {
                retry_after_secs: Some(1),
            },
            authenticated: false,
        });
    let mut e = env.start();
    e.ready().await;
    e.send(update(Selection::All)).await.unwrap();
    let s = e.batch_done().await;
    assert_eq!(s.counts.installed, 1, "{s:?}");
    let states = e.states_of(&key("tool", AppType::Portable));
    let paused = states
        .iter()
        .position(|s| matches!(s, RowState::WaitingGithub { .. }))
        .expect("it paused");
    assert!(
        matches!(states[paused + 1], RowState::Queued { .. }),
        "{states:#?}"
    );
    assert_transitions(&states);
    e.stop().await;
}

/// The asset's name becomes a file name in Molt's staging folder, so it can't be a path.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_asset_name_that_is_a_path_is_refused() {
    let env = Env::new(linux());
    env.write_config(vec![portable("tool", &env.apps_dir().join("tool"))]);
    let name = "../../tool-linux-x64.zip";
    env.releases.set("tool", release("v2.0.0", &[name]));
    env.releases.file(name, zip_bytes(&[("tool", "v2")]));
    let mut e = env.start();
    e.ready().await;
    e.send(update(Selection::All)).await.unwrap();
    let s = e.batch_done().await;
    assert_eq!(s.counts.failed, 1, "{s:?}");
    assert_eq!(env.releases.0.downloads.load(Ordering::SeqCst), 0);
    e.stop().await;
}
