//! `install_portable` on macOS with the real platform: `ditto`, `codesign` and the journaled
//! swap on throwaway signed bundles.
#![cfg(target_os = "macos")]

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use molt_core::MoltError;
use molt_install::fs::StdFs;
use molt_install::{PortableTarget, RetryPolicy, install_portable};
use molt_platform::{BundleCheck, Native, Platform};

fn block_on<T>(work: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(work)
}

fn tool(program: &str, args: &[&OsStr]) {
    let ok = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(ok, "{program} {args:?}");
}

fn signed_app(at: &Path, version: &str) {
    fs::create_dir_all(at.join("Contents/MacOS")).unwrap();
    fs::create_dir_all(at.join("Contents/Resources")).unwrap();
    fs::write(
        at.join("Contents/Info.plist"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
             <key>CFBundleExecutable</key><string>Main</string>\
             <key>CFBundleIdentifier</key><string>invalid.example.tiny</string>\
             <key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>"
        ),
    )
    .unwrap();
    fs::copy("/usr/bin/true", at.join("Contents/MacOS/Main")).unwrap();
    fs::write(at.join("Contents/Resources/version.txt"), version).unwrap();
    std::os::unix::fs::symlink("version.txt", at.join("Contents/Resources/link.txt")).unwrap();
    tool(
        "/usr/bin/codesign",
        &["-f".as_ref(), "-s".as_ref(), "-".as_ref(), at.as_os_str()],
    );
}

/// Zip the contents of `folder`.
fn zip(folder: &Path, to: &Path) {
    tool(
        "/usr/bin/ditto",
        &[
            "-c".as_ref(),
            "-k".as_ref(),
            folder.as_os_str(),
            to.as_os_str(),
        ],
    );
}

fn install(
    root: &Path,
    dir: &Path,
    archive: &Path,
    shipped: &[String],
) -> Result<Vec<String>, MoltError> {
    block_on(install_portable(
        &Native::new().unwrap(),
        &StdFs,
        &root.join("journal"),
        archive,
        &PortableTarget {
            dir: dir.to_path_buf(),
            strip: None,
        },
        shipped,
        &RetryPolicy { waits: Vec::new() },
    ))
}

fn check(dir: &Path) -> BundleCheck {
    block_on(Native::new().unwrap().verify_bundle(dir)).unwrap()
}

#[test]
fn an_update_replaces_the_bundle_whole_and_keeps_files_beside_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let archives: Vec<PathBuf> = ["1.0", "2.0"]
        .iter()
        .map(|v| {
            let src = root.join(format!("src-{v}"));
            signed_app(&src.join("Tiny.app"), v);
            let to = root.join(format!("tiny-{v}.zip"));
            zip(&src, &to);
            to
        })
        .collect();
    let dir = root.join("apps/tiny");
    let shipped = install(&root, &dir, &archives[0], &[]).expect("install");
    assert!(
        shipped.iter().all(|f| f.starts_with("Tiny.app/")),
        "{shipped:?}"
    );
    assert_eq!(check(&dir), BundleCheck::Valid);

    // The user's: one beside the bundle, one inside it. The second would break the seal of
    // the new version if it were carried over.
    fs::write(dir.join("notes.txt"), "mine").unwrap();
    fs::write(dir.join("Tiny.app/Contents/Resources/mine.txt"), "mine").unwrap();
    install(&root, &dir, &archives[1], &shipped).expect("update");

    let inside = dir.join("Tiny.app/Contents/Resources");
    assert_eq!(
        fs::read_to_string(inside.join("version.txt")).unwrap(),
        "2.0"
    );
    assert!(
        inside
            .join("link.txt")
            .symlink_metadata()
            .unwrap()
            .is_symlink()
    );
    assert!(!inside.join("mine.txt").exists());
    assert_eq!(fs::read_to_string(dir.join("notes.txt")).unwrap(), "mine");
    assert_eq!(check(&dir), BundleCheck::Valid);
    // No stage or parked folder left beside the app.
    assert_eq!(fs::read_dir(root.join("apps")).unwrap().count(), 1);
}

/// APFS ignores case by default: the user's `config.ini` and the release's `Config.ini` are
/// one file, and the user's contents win.
#[test]
fn a_user_file_that_differs_only_in_case_wins() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("tool"), "new").unwrap();
    fs::write(src.join("Config.ini"), "defaults").unwrap();
    let archive = root.join("tool.zip");
    zip(&src, &archive);
    let dir = root.join("apps/tool");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("tool"), "old").unwrap();
    fs::write(dir.join("config.ini"), "mine").unwrap();
    install(&root, &dir, &archive, &["tool".to_owned()]).expect("update");
    assert_eq!(fs::read_to_string(dir.join("tool")).unwrap(), "new");
    assert_eq!(fs::read_to_string(dir.join("config.ini")).unwrap(), "mine");
}
