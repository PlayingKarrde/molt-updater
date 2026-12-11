//! `install_portable` end to end: S8's real `unpack` feeding O3's journaled swap, on real
//! folders under a temp dir. The platform is a fake (it hands every archive back to the
//! generic extractor), and nothing reads the host.

#[path = "common_archive/mod.rs"]
mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::{FakePlatform, TarEntry, block_on, gzip, make_tar};
use molt_core::MoltError;
use molt_core::host::Os;
use molt_install::fs::StdFs;
use molt_install::{PortableTarget, RetryPolicy, install_portable};
use molt_platform::{BundleCheck, Extracted};

fn retry() -> RetryPolicy {
    RetryPolicy { waits: Vec::new() }
}

#[test]
fn an_archive_is_unpacked_flattened_and_swapped_in_with_user_files_kept() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let archive = root.join("app-2.0.tar.gz");
    let tar = make_tar(&[
        TarEntry::dir("app-2.0/", 0o755),
        TarEntry::file("app-2.0/app.bin", "new binary", 0o755),
        TarEntry::file("app-2.0/data/readme.txt", "new readme", 0o644),
    ]);
    fs::write(&archive, gzip(&tar)).unwrap();

    let dir = root.join("apps").join("app");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("app.bin"), "old binary").unwrap();
    fs::write(dir.join("stale.txt"), "shipped by 1.0").unwrap();
    fs::write(dir.join("settings.ini"), "the user's file").unwrap();
    let journal = root.join("journal");

    let platform = FakePlatform::new(Os::Linux);
    let files = block_on(install_portable(
        &platform,
        &StdFs,
        &journal,
        &archive,
        &PortableTarget {
            dir: dir.clone(),
            strip: None,
        },
        &["app.bin".to_owned(), "stale.txt".to_owned()],
        &retry(),
    ))
    .expect("install");

    let mut files = files;
    files.sort();
    assert_eq!(files, ["app.bin", "data/readme.txt"]);
    assert_eq!(
        fs::read_to_string(dir.join("app.bin")).unwrap(),
        "new binary"
    );
    assert_eq!(
        fs::read_to_string(dir.join("data/readme.txt")).unwrap(),
        "new readme"
    );
    assert!(
        !dir.join("stale.txt").exists(),
        "a file 1.0 shipped is dropped"
    );
    assert_eq!(
        fs::read_to_string(dir.join("settings.ini")).unwrap(),
        "the user's file"
    );
    let beside: Vec<_> = fs::read_dir(dir.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(beside, ["app"], "no stage or parked folder is left behind");
}

#[test]
fn an_archive_with_nothing_in_it_leaves_the_old_version_untouched() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let archive = root.join("empty.tar.gz");
    fs::write(&archive, gzip(&make_tar(&[]))).unwrap();
    let dir = root.join("app");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("app.bin"), "old binary").unwrap();

    let platform = FakePlatform::new(Os::Linux);
    let err = block_on(install_portable(
        &platform,
        &StdFs,
        &root.join("journal"),
        &archive,
        &PortableTarget {
            dir: dir.clone(),
            strip: None,
        },
        &["app.bin".to_owned()],
        &retry(),
    ))
    .expect_err("empty archive");
    assert!(matches!(err, MoltError::Extract { .. }), "{err:?}");
    assert_eq!(
        fs::read_to_string(dir.join("app.bin")).unwrap(),
        "old binary"
    );
    let beside: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "empty.tar.gz" && n != "journal")
        .collect();
    assert_eq!(beside, ["app"], "the stage folder was removed");
}

// ---- R2: the stage location and the differential bundle check (D8-F17) -------------------

/// `apps/app` holding 1.0, and a 2.0 tarball beside `apps`.
fn old_app_and_new_archive(root: &Path) -> (PathBuf, PathBuf) {
    let archive = root.join("app-2.0.tar.gz");
    let tar = make_tar(&[TarEntry::file("app.bin", "new binary", 0o755)]);
    fs::write(&archive, gzip(&tar)).unwrap();
    let dir = root.join("apps").join("app");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("app.bin"), "old binary").unwrap();
    (archive, dir)
}

fn install(
    platform: &FakePlatform,
    root: &Path,
    dir: &Path,
    archive: &Path,
) -> Result<Vec<String>, MoltError> {
    block_on(install_portable(
        platform,
        &StdFs,
        &root.join("journal"),
        archive,
        &PortableTarget {
            dir: dir.to_path_buf(),
            strip: None,
        },
        &["app.bin".to_owned()],
        &retry(),
    ))
}

fn beside(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = fs::read_dir(dir.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn journal_is_empty(root: &Path) -> bool {
    fs::read_dir(root.join("journal"))
        .map(|mut rd| rd.next().is_none())
        .unwrap_or(true)
}

/// A platform whose bundle check answers `before` for the staged payload and `after` for
/// the app folder, recording every folder it was asked about.
fn checking(
    dir: &Path,
    before: BundleCheck,
    after: Result<BundleCheck, MoltError>,
) -> (FakePlatform, Arc<Mutex<Vec<PathBuf>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let mut platform = FakePlatform::new(Os::Macos);
    let (target, log) = (dir.to_path_buf(), Arc::clone(&asked));
    platform.verify = Box::new(move |p| {
        log.lock().unwrap().push(p.to_path_buf());
        if p == target {
            after.clone()
        } else {
            Ok(before.clone())
        }
    });
    (platform, asked)
}

#[test]
fn the_stage_is_created_beside_the_app_folder_never_in_system_temp() {
    // PLAN §2: staging stays on the app's volume (the swap is two renames) and out of temp.
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let (archive, dir) = old_app_and_new_archive(root);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut platform = FakePlatform::new(Os::Linux);
    let log = Arc::clone(&seen);
    platform.bundle = Box::new(move |_, stage| {
        log.lock().unwrap().push(stage.to_path_buf());
        Ok(Extracted::NotHandled)
    });
    install(&platform, root, &dir, &archive).expect("install");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].parent(), dir.parent(), "{seen:?}");
    let name = seen[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with(".molt-stage-app-"), "{name}");
}

#[test]
fn a_bundle_the_update_broke_is_rolled_back_to_the_old_version() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let (archive, dir) = old_app_and_new_archive(root);
    let broken = BundleCheck::Invalid {
        app: "App.app".into(),
        reason: "a sealed resource is missing or invalid".into(),
    };
    let (platform, asked) = checking(&dir, BundleCheck::Valid, Ok(broken));
    let err = install(&platform, root, &dir, &archive).expect_err("rolled back");
    assert!(
        matches!(&err, MoltError::SignatureBroken { reason } if reason.contains("sealed")),
        "{err:?}"
    );
    assert_eq!(asked.lock().unwrap().len(), 2, "checked before and after");
    assert_eq!(
        fs::read_to_string(dir.join("app.bin")).unwrap(),
        "old binary"
    );
    assert_eq!(beside(&dir), ["app"]);
    assert!(journal_is_empty(root));
}

#[test]
fn an_error_from_the_after_check_restores_the_old_version() {
    // D8-F17: git-updater kept the new version when the "after" check itself failed.
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let (archive, dir) = old_app_and_new_archive(root);
    let failed = Err(MoltError::Internal {
        detail: "codesign could not run".into(),
    });
    let (platform, _) = checking(&dir, BundleCheck::Valid, failed);
    let err = install(&platform, root, &dir, &archive).expect_err("rolled back");
    assert!(matches!(err, MoltError::Internal { .. }), "{err:?}");
    assert_eq!(
        fs::read_to_string(dir.join("app.bin")).unwrap(),
        "old binary"
    );
    assert_eq!(beside(&dir), ["app"]);
    assert!(journal_is_empty(root));
}

#[test]
fn a_bundle_that_was_already_invalid_before_is_not_held_against_the_update() {
    // Differential, never absolute: only valid-before, invalid-after is a failure.
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let (archive, dir) = old_app_and_new_archive(root);
    let unsigned = BundleCheck::Invalid {
        app: "App.app".into(),
        reason: "code object is not signed at all".into(),
    };
    let (platform, asked) = checking(&dir, unsigned.clone(), Ok(unsigned));
    install(&platform, root, &dir, &archive).expect("installed");
    assert_eq!(
        fs::read_to_string(dir.join("app.bin")).unwrap(),
        "new binary"
    );
    assert_eq!(asked.lock().unwrap().len(), 1, "no after check");
    assert_eq!(beside(&dir), ["app"]);
    assert!(journal_is_empty(root));
}
