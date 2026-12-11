//! `install_portable` end to end: S8's real `unpack` feeding O3's journaled swap, on real
//! folders under a temp dir. The platform is a fake (it hands every archive back to the
//! generic extractor), and nothing reads the host.

#[path = "common_archive/mod.rs"]
mod common;

use std::fs;

use common::{FakePlatform, TarEntry, block_on, gzip, make_tar};
use molt_core::MoltError;
use molt_core::host::Os;
use molt_install::fs::StdFs;
use molt_install::{PortableTarget, RetryPolicy, install_portable};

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
