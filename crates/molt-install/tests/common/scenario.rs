//! The swap and relocation scenarios the fault-injection and kill tests drive.

use std::path::{Path, PathBuf};

use molt_core::MoltError;
use molt_core::config::Relocation;
use molt_install::RetryPolicy;
use molt_install::fs::FsOps;
use molt_install::swap::{self, SwapOptions};

use super::{Snapshot, files_of, snapshot, write_tree};

/// The installed version: shipped files, user files, a bundle with a file that only the
/// old bundle has, an executable and (Unix) a symlink.
pub const OLD: &[(&str, &str)] = &[
    ("app.exe", "v1"),
    ("keep.dll", "old"),
    ("stale.dll", "dropped by the new version"),
    ("settings/user.cfg", "my settings"),
    ("data/cache.bin", "user data"),
    ("Foo.app/Contents/Info.plist", "old plist"),
    ("Foo.app/Contents/stale.dylib", "only in the old bundle"),
    ("bin/run.sh*", "#!/bin/sh\necho v1\n"),
    ("current", "->bin"),
];

/// What Molt shipped last time.
pub const PREV_MANIFEST: &[&str] = &[
    "app.exe",
    "keep.dll",
    "stale.dll",
    "Foo.app/Contents/Info.plist",
    "bin/run.sh",
    "current",
];

/// The new version, inside a wrapper folder in the stage (as after flattening).
pub const NEW: &[(&str, &str)] = &[
    ("app.exe", "v2"),
    ("keep.dll", "new"),
    ("extra.txt", "new file"),
    ("Foo.app/Contents/Info.plist", "new plist"),
    ("bin/run.sh*", "#!/bin/sh\necho v2\n"),
    ("current", "->bin"),
];

/// The user files carry-over must bring across (each alone in its top folder).
pub const CARRIED: &[&str] = &["settings/user.cfg", "data/cache.bin"];

#[derive(Debug)]
pub struct SwapCase {
    pub base: PathBuf,
    pub target: PathBuf,
    pub journal: PathBuf,
    /// The target before (`None`: a fresh install).
    pub old: Option<Snapshot>,
    /// The target after a successful update.
    pub new: Snapshot,
}

pub fn no_waits() -> RetryPolicy {
    RetryPolicy { waits: Vec::new() }
}

/// Lays out `base/apps/App` (unless `fresh`) and computes the expected new tree.
pub fn setup_swap(base: &Path, fresh: bool) -> SwapCase {
    let target = base.join("apps").join("App");
    std::fs::create_dir_all(base.join("apps")).expect("apps");
    if !fresh {
        write_tree(&target, OLD);
    }
    // Expected: the new payload plus the carried user files.
    let expect_dir = base.join("expected");
    write_tree(&expect_dir, NEW);
    if !fresh {
        let carried: Vec<(&str, &str)> = OLD
            .iter()
            .copied()
            .filter(|(p, _)| CARRIED.contains(p))
            .collect();
        write_tree(&expect_dir, &carried);
    }
    let new = snapshot(&expect_dir).expect("expected");
    std::fs::remove_dir_all(&expect_dir).expect("cleanup");
    SwapCase {
        base: base.to_path_buf(),
        old: snapshot(&target),
        target,
        journal: base.join("journal"),
        new,
    }
}

/// How the swap ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    Commit,
    /// As after a failed post-swap signature check.
    Rollback,
}

/// The whole swap through `fs`. Extraction writes straight to disk, as the archive
/// readers do; everything the swap itself does goes through `fs`.
pub fn run_swap<F: FsOps>(fs: &F, c: &SwapCase, ending: Ending) -> Result<(), MoltError> {
    let staged = swap::begin(fs, &c.journal, &c.target)?;
    let payload = staged.stage().join("app-2.0");
    write_tree(&payload, NEW);
    let files = files_of(&payload);
    let prev: Vec<String> = PREV_MANIFEST.iter().map(|s| s.to_string()).collect();
    let retry = no_waits();
    let opts = SwapOptions {
        prev_manifest: &prev,
        carry_over: true,
        retry: &retry,
    };
    let swapped = staged.swap_in(fs, &payload, &files, &opts)?;
    match ending {
        Ending::Commit => swapped.commit(fs),
        Ending::Rollback => swapped.rollback(fs),
    }
}

// ---- relocation ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct RelocCase {
    pub base: PathBuf,
    pub journal: PathBuf,
    pub other_volume: PathBuf,
    pub moves: Vec<Relocation>,
    /// (from, to, content) of every move that should happen.
    pub moving: Vec<(PathBuf, PathBuf, Snapshot)>,
    /// Folders that must never change, with their content.
    pub untouched: Vec<(PathBuf, Snapshot)>,
}

fn key(repo: &str) -> molt_core::AppKey {
    format!("owner/{repo}#portable").parse().expect("key")
}

/// Four moves: A renames on the same volume (onto an empty folder already there), B copies
/// to another volume, C's destination already has files (skipped, a note), D isn't
/// installed (skipped).
pub fn setup_relocation(base: &Path) -> RelocCase {
    let vol1 = base.join("vol1");
    let vol2 = base.join("vol2");
    let a = (vol1.join("apps/A"), vol1.join("games/A"));
    let b = (vol1.join("apps/B"), vol2.join("B"));
    let c = (vol1.join("apps/C"), vol1.join("games/C"));
    let d = (vol1.join("apps/D"), vol1.join("games/D"));
    write_tree(&a.0, &[("a.exe", "A"), ("cfg/a.ini", "a settings")]);
    write_tree(&a.1, &[]); // an empty folder at the destination
    write_tree(
        &b.0,
        &[("b.exe", "B"), ("lib/b.so*", "elf"), ("link", "->lib")],
    );
    std::fs::create_dir_all(&vol2).expect("vol2");
    write_tree(&c.0, &[("c.exe", "C old place")]);
    write_tree(&c.1, &[("c.exe", "C new place")]);
    let mv = |k: &str, (from, to): &(PathBuf, PathBuf)| Relocation {
        key: key(k),
        from: from.to_string_lossy().into_owned(),
        to: to.to_string_lossy().into_owned(),
    };
    RelocCase {
        base: base.to_path_buf(),
        journal: base.join("journal"),
        other_volume: vol2.clone(),
        moves: vec![mv("a", &a), mv("b", &b), mv("c", &c), mv("d", &d)],
        moving: vec![
            (a.0.clone(), a.1.clone(), snapshot(&a.0).expect("a")),
            (b.0.clone(), b.1.clone(), snapshot(&b.0).expect("b")),
        ],
        untouched: vec![
            (c.0.clone(), snapshot(&c.0).expect("c")),
            (c.1.clone(), snapshot(&c.1).expect("c2")),
        ],
    }
}

/// The engine's sequence: relocate, save the config (modelled as one more operation that
/// can fail or crash), commit; undo if the save fails. [`config_saved`] says afterwards
/// whether the save landed.
pub fn run_relocation<F: FsOps>(fs: &F, c: &RelocCase) -> Result<(), MoltError> {
    let txn = molt_install::relocate(fs, &c.journal, &c.moves)?;
    // The config save: a write_atomic of config.json through the same seam.
    let config = c.base.join("config.json");
    if let Err(e) = fs.write_atomic(&config, b"{\"moved\":true}") {
        txn.undo(fs);
        return Err(MoltError::Io {
            op: "saving the config".into(),
            path: config.display().to_string(),
            detail: e.to_string(),
        });
    }
    let _notes = txn.commit(fs);
    Ok(())
}

pub fn config_saved(c: &RelocCase) -> bool {
    c.base.join("config.json").exists()
}
