//! macOS-only tests, against Apple's real tools on throwaway bundles and images.
//!
//! Nothing here installs a package, opens a window, mounts anything outside its own folder
//! or signals a process it did not start.

use std::fs;
use std::process::{Command, Stdio};

use molt_core::error::{DiskImageStep, WindowReason};
use molt_core::host::Flavor;

use super::*;

const LIMIT: Duration = Duration::from_secs(120);

fn platform(app_dirs: Vec<PathBuf>) -> MacPlatform {
    MacPlatform::with_config(
        HostInfo {
            os: Os::Macos,
            arch: Arch::Arm64,
            os_release: None,
        },
        MacConfig {
            app_dirs,
            ..MacConfig::system()
        },
    )
}

/// The tempdir with its symlinks resolved, as the tools report paths.
fn tmp() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().canonicalize().unwrap();
    (dir, real)
}

/// A folder that is not a temp folder, for what may be started.
fn outside_temp() -> tempfile::TempDir {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    fs::create_dir_all(&target).unwrap();
    tempfile::tempdir_in(target.canonicalize().unwrap()).unwrap()
}

fn sh(program: &str, args: &[&OsStr]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

fn plist_xml(id: &str, version: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
         <key>CFBundleExecutable</key><string>Main</string>\
         <key>CFBundleIdentifier</key><string>{id}</string>\
         <key>CFBundlePackageType</key><string>APPL</string>\
         <key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>"
    )
}

fn bundle(at: &Path, id: &str, version: &str) {
    fs::create_dir_all(at.join("Contents/MacOS")).unwrap();
    fs::write(at.join("Contents/Info.plist"), plist_xml(id, version)).unwrap();
}

/// A bundle with a real executable, an internal symlink and an ad-hoc signature.
fn signed_bundle(at: &Path) {
    bundle(at, "invalid.example.tiny", "1.2.3");
    fs::copy("/usr/bin/true", at.join("Contents/MacOS/Main")).unwrap();
    fs::create_dir_all(at.join("Contents/Resources")).unwrap();
    fs::write(at.join("Contents/Resources/data.txt"), "data").unwrap();
    std::os::unix::fs::symlink("data.txt", at.join("Contents/Resources/link.txt")).unwrap();
    assert!(sh(
        "/usr/bin/codesign",
        &["-f".as_ref(), "-s".as_ref(), "-".as_ref(), at.as_os_str()]
    ));
}

/// `hdiutil`, which now and then reports a busy device while other tests use it.
fn hdiutil(args: &[&OsStr]) {
    for _ in 0..5 {
        if sh("/usr/bin/hdiutil", args) {
            return;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    panic!("hdiutil kept failing: {args:?}");
}

/// An image of `from`. On a busy machine `hdiutil create` sometimes succeeds and still leaves
/// the new image attached (measured), which would look like Molt's doing: let go of it.
fn image(from: &Path, to: &Path) {
    hdiutil(&[
        "create".as_ref(),
        "-srcfolder".as_ref(),
        from.as_os_str(),
        "-format".as_ref(),
        "UDZO".as_ref(),
        "-ov".as_ref(),
        to.as_os_str(),
    ]);
    for _ in 0..20 {
        let info = Command::new("/usr/bin/hdiutil")
            .args(["info", "-plist"])
            .output()
            .unwrap();
        let left = bundle::ours(&info.stdout, to, Path::new("/nowhere"));
        if left.is_empty() {
            return;
        }
        for device in left {
            sh(
                "/usr/bin/hdiutil",
                &["detach".as_ref(), device.as_ref(), "-force".as_ref()],
            );
        }
    }
    panic!("the new image stays attached");
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Is `image` still attached anywhere? `hdiutil info` lists every image by path.
fn attached(image: &Path) -> bool {
    let info = Command::new("/usr/bin/hdiutil")
        .arg("info")
        .output()
        .unwrap();
    String::from_utf8_lossy(&info.stdout).contains(&*image.to_string_lossy())
}

// ---- inventory ---------------------------------------------------------------------------

#[tokio::test]
async fn the_fast_scan_reads_both_plist_forms_and_leaves_store_apps_out() {
    let (_t, root) = tmp();
    bundle(&root.join("Xml Tool.app"), "invalid.example.xml", "1.0");
    bundle(
        &root.join("Vendor/Nested.app"),
        "invalid.example.nested",
        "2.0",
    );
    let binary = root.join("Binary.app");
    bundle(&binary, "invalid.example.binary", "3.0");
    assert!(sh(
        "/usr/bin/plutil",
        &[
            "-convert".as_ref(),
            "binary1".as_ref(),
            binary.join("Contents/Info.plist").as_os_str()
        ]
    ));
    assert!(
        fs::read(binary.join("Contents/Info.plist"))
            .unwrap()
            .starts_with(b"bplist00")
    );
    bundle(&root.join(".Hidden.app"), "invalid.example.hidden", "8.0");
    // Left out: a hidden one, a store's, Apple's, a helper inside a bundle, too deep, no version.
    let store = root.join("Store.app");
    bundle(&store, "invalid.example.store", "4.0");
    fs::create_dir_all(store.join("Contents/_MASReceipt")).unwrap();
    fs::write(store.join("Contents/_MASReceipt/receipt"), "r").unwrap();
    bundle(&root.join("Apple.app"), "com.apple.Thing", "5.0");
    bundle(
        &root.join("Xml Tool.app/Contents/Helper.app"),
        "invalid.example.h",
        "6.0",
    );
    bundle(&root.join("a/b/Deep.app"), "invalid.example.deep", "7.0");
    fs::create_dir_all(root.join("Empty.app/Contents")).unwrap();

    let p = platform(vec![root.clone()]);
    let mut found = p.installed_apps(InventoryScope::Fast).await.unwrap();
    found.sort_by(|a, b| a.version.cmp(&b.version));
    let got: Vec<_> = found
        .iter()
        .map(|r| (r.name.as_str(), r.version.as_str()))
        .collect();
    assert_eq!(
        got,
        [("Xml Tool", "1.0"), ("Nested", "2.0"), ("Binary", "3.0")]
    );
    assert!(found.iter().all(|r| r.flavor == Some(Flavor::App)));
    assert_eq!(
        found[1].path.as_deref(),
        root.join("Vendor/Nested.app").to_str()
    );

    let probed = p.probe_installed("xml-tool").await.unwrap();
    assert_eq!(probed.len(), 1);
    assert_eq!(probed[0].name, "Xml Tool");
}

/// The fast scan stands in for `system_profiler`, so on a real Mac they must agree.
#[tokio::test]
#[ignore = "live: reads this Mac's own Applications folders and runs system_profiler"]
async fn live_the_fast_scan_agrees_with_system_profiler() {
    let p = MacPlatform::new().unwrap();
    let key = |r: InventoryRecord| (r.path.unwrap(), r.version);
    let fast: std::collections::BTreeSet<_> = p
        .installed_apps(InventoryScope::Fast)
        .await
        .unwrap()
        .into_iter()
        .map(key)
        .collect();
    let full: std::collections::BTreeSet<_> = p
        .installed_apps(InventoryScope::Full)
        .await
        .unwrap()
        .into_iter()
        // iPhone apps have no Contents/Info.plist.
        .filter(|r| {
            Path::new(r.path.as_ref().unwrap())
                .join("Contents/Info.plist")
                .exists()
        })
        .map(key)
        .collect();
    assert!(!fast.is_empty());
    let only_fast: Vec<_> = fast.difference(&full).collect();
    let only_full: Vec<_> = full.difference(&fast).collect();
    assert!(
        only_fast.is_empty() && only_full.is_empty(),
        "fast scan: {only_fast:?}\nsystem_profiler: {only_full:?}"
    );
}

// ---- processes ---------------------------------------------------------------------------

#[tokio::test]
async fn a_listed_process_is_signalled_and_a_stranger_with_its_pid_is_not() {
    let p = platform(vec![]);
    let mut child = Command::new("/bin/sleep").arg("60").spawn().unwrap();
    let listed = p
        .running_processes()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.pid == child.id())
        .expect("our child is listed");
    assert_eq!(listed.name, "sleep");
    let started = listed.started_at.expect("our own process has a start time");

    let stranger = ProcessRecord {
        started_at: Some(started - 1),
        ..listed.clone()
    };
    p.signal_process(&stranger, true).await.unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        child.try_wait().unwrap().is_none(),
        "the stranger was left alone"
    );

    p.signal_process(&listed, false).await.unwrap();
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(child.wait().unwrap().signal(), Some(15));
    // Gone now: what was asked for.
    p.signal_process(&listed, true).await.unwrap();
}

#[tokio::test]
async fn some_pids_are_never_signalled() {
    let p = platform(vec![]);
    for pid in [0, 1, std::process::id(), u32::MAX] {
        let record = ProcessRecord {
            name: "x".into(),
            pid,
            started_at: None,
        };
        assert!(p.signal_process(&record, true).await.is_err(), "{pid}");
    }
}

// ---- starting things -----------------------------------------------------------------------

#[test]
fn nothing_starts_from_a_temp_folder_even_through_a_symlink() {
    let temp = guard::temp_dirs();
    let (_t, root) = tmp();
    let file = root.join("a.pkg");
    fs::write(&file, "x").unwrap();
    assert!(
        guard::startable(&file, &temp)
            .unwrap_err()
            .contains("temporary")
    );

    let out = outside_temp();
    let good = out.path().join("b.pkg");
    fs::write(&good, "x").unwrap();
    assert_eq!(guard::startable(&good, &temp), Ok(good.clone()));
    let link = out.path().join("link.pkg");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert!(
        guard::startable(&link, &temp)
            .unwrap_err()
            .contains("temporary")
    );

    assert!(guard::startable(Path::new("b.pkg"), &temp).is_err());
    assert!(guard::startable(&out.path().join("gone.pkg"), &temp).is_err());
}

#[tokio::test]
async fn only_installer_files_and_real_targets_are_opened() {
    let p = platform(vec![]);
    let out = outside_temp();
    for name in ["run.command", "Tool.app", "script.sh", "noextension"] {
        let f = out.path().join(name);
        fs::write(&f, "x").unwrap();
        assert!(p.open_installer(&f).await.is_err(), "{name}");
    }
    for target in ["file:///bin/sh", "-a", "x-thing:y", "/definitely/not/here"] {
        assert!(p.open(target).await.is_err(), "{target}");
    }
    assert!(
        p.launch(Path::new("/definitely/not/Here.app"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn run_starts_apples_installer_and_nothing_else() {
    let p = platform(vec![]);
    let out = outside_temp();
    let file = out.path().join("bad.pkg");
    fs::write(&file, "not a package").unwrap();
    let command = |program: &str, file: &Path| InstallerCommand {
        program: program.into(),
        args: vec![
            "-pkg".into(),
            file.to_string_lossy().into_owned(),
            "-target".into(),
            "/".into(),
        ],
    };
    // A file that isn't a package fails in the installer itself, before it changes anything.
    let exit = p.run(&command("installer", &file), LIMIT).await.unwrap();
    assert_eq!(
        (exit.code, exit.timed_out, exit.needs_elevation),
        (Some(1), false, true)
    );

    for program in ["/bin/sh", "sh", "dpkg", "./installer", "/tmp/installer", ""] {
        assert!(
            p.run(&command(program, &file), LIMIT).await.is_err(),
            "{program}"
        );
    }
    let (_t, temp) = tmp();
    let in_temp = temp.join("a.pkg");
    fs::write(&in_temp, "x").unwrap();
    assert!(p.run(&command("installer", &in_temp), LIMIT).await.is_err());
}

// ---- archives and signatures -----------------------------------------------------------------

#[tokio::test]
async fn a_disk_image_gives_up_its_app_intact_and_is_unmounted() {
    let (_t, root) = tmp();
    let src = root.join("src");
    signed_bundle(&src.join("Tiny.app"));
    fs::write(src.join(".hidden"), "x").unwrap();
    std::os::unix::fs::symlink("/Applications", src.join("Applications")).unwrap();
    // D8-F25: the shortcut under another name. ditto would copy what it points at.
    let elsewhere = root.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("private.txt"), "x").unwrap();
    std::os::unix::fs::symlink(&elsewhere, src.join("Programme")).unwrap();
    let dmg = root.join("Tiny.DMG");
    image(&src, &dmg);

    let dest = root.join("dest");
    fs::create_dir(&dest).unwrap();
    let p = platform(vec![]);
    assert_eq!(p.extract_bundle(&dmg, &dest).await, Ok(Extracted::Handled));
    assert_eq!(names(&dest), ["Tiny.app"]);
    let link = dest.join("Tiny.app/Contents/Resources/link.txt");
    assert_eq!(fs::read_link(link).unwrap(), Path::new("data.txt"));
    assert_eq!(p.verify_bundle(&dest).await, Ok(BundleCheck::Valid));
    assert!(!attached(&dmg));
}

#[tokio::test]
async fn an_image_holding_only_a_package_is_refused_and_unmounted() {
    let (_t, root) = tmp();
    let src = root.join("src");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("Install.pkg"), "xar!").unwrap();
    let dmg = root.join("pkg.dmg");
    image(&src, &dmg);
    let dest = root.join("dest");
    fs::create_dir(&dest).unwrap();
    assert_eq!(
        platform(vec![]).extract_bundle(&dmg, &dest).await,
        Err(MoltError::DmgContainsPkg)
    );
    assert!(names(&dest).is_empty());
    assert!(!attached(&dmg));
}

/// A real licence agreement, embedded the way vendors do it. Molt never agrees for the user.
#[tokio::test]
async fn an_image_with_a_licence_needs_its_own_window() {
    let (_t, root) = tmp();
    let src = root.join("src");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("a.txt"), "a").unwrap();
    let dmg = root.join("licensed.dmg");
    image(&src, &dmg);
    // Base64: LPic names English, STR# the buttons, TEXT is "Example licence".
    let one = |kind: &str, data: &str| {
        format!(
            "<key>{kind}</key><array><dict><key>Attributes</key><string>0x0000</string>\
             <key>Data</key><data>{data}</data><key>ID</key><string>5000</string>\
             <key>Name</key><string>English</string></dict></array>"
        )
    };
    let resources = root.join("licence.xml");
    fs::write(
        &resources,
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>{}{}{}</dict></plist>",
            one("LPic", "AAAAAQAAAAAAAA=="),
            one("STR#", "AAkHRW5nbGlzaAVBZ3JlZQhEaXNhZ3JlZQVQcmludARTYXZlC1ByZXNzIEFncmVlBUVycm9yBUVycm9yBUVycm9y"),
            one("TEXT", "RXhhbXBsZSBsaWNlbmNl"),
        ),
    )
    .unwrap();
    hdiutil(&[
        "udifrez".as_ref(),
        dmg.as_os_str(),
        "-xml".as_ref(),
        resources.as_os_str(),
    ]);
    let dest = root.join("dest");
    fs::create_dir(&dest).unwrap();
    assert_eq!(
        platform(vec![]).extract_bundle(&dmg, &dest).await,
        Err(MoltError::InstallerNeedsWindow {
            why: WindowReason::LicenceAgreement,
            file: dmg.to_string_lossy().into_owned(),
        })
    );
    assert!(names(&dest).is_empty());
    assert!(!attached(&dmg));
}

/// Dropping the future (a cancelled job) must not leave the image mounted.
#[tokio::test]
async fn a_cancelled_extraction_unmounts_the_image() {
    let (_t, root) = tmp();
    let src = root.join("src");
    fs::create_dir(&src).unwrap();
    // Random bytes, so there is something to copy.
    assert!(sh(
        "/bin/dd",
        &[
            "if=/dev/urandom".as_ref(),
            OsStr::new(&format!("of={}", src.join("big.bin").display())),
            "bs=1m".as_ref(),
            "count=8".as_ref()
        ]
    ));
    let dmg = root.join("big.dmg");
    image(&src, &dmg);
    let dest = root.join("dest");
    fs::create_dir(&dest).unwrap();
    let p = platform(vec![]);
    {
        let work = p.extract_bundle(&dmg, &dest);
        tokio::pin!(work);
        let until_mounted = async {
            while !attached(&dmg) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::select! {
            biased;
            () = until_mounted => {}
            r = &mut work => panic!("finished before it could be cancelled: {r:?}"),
        }
    }
    for _ in 0..200 {
        if !attached(&dmg) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("still mounted");
}

#[tokio::test]
async fn bad_archives_say_why_in_the_tools_own_words() {
    let (_t, root) = tmp();
    let dest = root.join("dest");
    fs::create_dir(&dest).unwrap();
    let p = platform(vec![]);
    let dmg = root.join("bad.dmg");
    fs::write(&dmg, "not an image").unwrap();
    match p.extract_bundle(&dmg, &dest).await {
        Err(MoltError::DiskImage {
            step: DiskImageStep::Mount,
            file,
            timed_out: false,
            reason,
        }) => {
            assert_eq!(file, "bad.dmg");
            assert!(reason.contains("not recognized"), "{reason}");
            assert!(!reason.contains("deprecated"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    let zip = root.join("bad.zip");
    fs::write(&zip, "not a zip").unwrap();
    match p.extract_bundle(&zip, &dest).await {
        Err(MoltError::Extract {
            file,
            timed_out: false,
            detail,
        }) => {
            assert_eq!(file, "bad.zip");
            assert!(detail.contains("PKZip"), "{detail}");
        }
        other => panic!("{other:?}"),
    }
    let tar = root.join("a.tar.gz");
    assert_eq!(
        p.extract_bundle(&tar, &dest).await,
        Ok(Extracted::NotHandled)
    );
}

#[tokio::test]
async fn a_zipped_bundle_keeps_its_links_and_signature() {
    let (_t, root) = tmp();
    let app = root.join("src/Tiny.app");
    signed_bundle(&app);
    let zip = root.join("Tiny.zip");
    let args: [&OsStr; 5] = [
        "-c".as_ref(),
        "-k".as_ref(),
        "--keepParent".as_ref(),
        app.as_os_str(),
        zip.as_os_str(),
    ];
    assert!(sh("/usr/bin/ditto", &args));
    let dest = root.join("dest");
    fs::create_dir(&dest).unwrap();
    let p = platform(vec![]);
    assert_eq!(p.extract_bundle(&zip, &dest).await, Ok(Extracted::Handled));
    assert!(
        dest.join("Tiny.app/Contents/Resources/link.txt")
            .symlink_metadata()
            .unwrap()
            .is_symlink()
    );
    assert_eq!(p.verify_bundle(&dest).await, Ok(BundleCheck::Valid));
}

#[tokio::test]
async fn a_damaged_or_unsigned_bundle_is_invalid_and_no_verdict_is_not() {
    let (_t, root) = tmp();
    let p = platform(vec![]);
    assert_eq!(p.verify_bundle(&root).await, Ok(BundleCheck::NoBundle));
    assert_eq!(
        p.verify_bundle(&root.join("gone")).await,
        Ok(BundleCheck::NoBundle)
    );
    let app = root.join("Tiny.app");
    signed_bundle(&app);
    assert_eq!(p.verify_bundle(&root).await, Ok(BundleCheck::Valid));
    // A timeout is no verdict on the app, and never an error.
    assert_eq!(
        bundle::verify(&root, Duration::ZERO).await,
        BundleCheck::NoBundle
    );

    fs::write(app.join("Contents/junk"), "x").unwrap();
    let invalid = |reason: &str| BundleCheck::Invalid {
        app: "Tiny.app".into(),
        reason: reason.into(),
    };
    assert_eq!(
        p.verify_bundle(&root).await,
        Ok(invalid("a sealed resource is missing or invalid"))
    );
    fs::remove_file(app.join("Contents/junk")).unwrap();
    assert!(sh(
        "/usr/bin/codesign",
        &["--remove-signature".as_ref(), app.as_os_str()]
    ));
    assert_eq!(
        p.verify_bundle(&root).await,
        Ok(invalid("code object is not signed at all"))
    );
}

/// Real vendor files: `MOLT_VENDOR_DIR=<folder of .dmg/.zip>`. A file with `licence` in its
/// name must ask for its own window; one with `pkg` in its name must be refused; every other
/// must yield an app whose signature still verifies.
#[tokio::test]
#[ignore = "live: needs vendor disk images in MOLT_VENDOR_DIR"]
async fn live_vendor_images_extract_with_their_signatures() {
    let dir = PathBuf::from(std::env::var_os("MOLT_VENDOR_DIR").expect("MOLT_VENDOR_DIR"));
    let p = platform(vec![]);
    let mut seen = 0;
    for name in names(&dir) {
        let lower = name.to_ascii_lowercase();
        if !(lower.ends_with(".dmg") || lower.ends_with(".zip")) {
            continue;
        }
        seen += 1;
        let (_t, dest) = tmp();
        let got = p.extract_bundle(&dir.join(&name), &dest).await;
        if lower.contains("licence") {
            assert!(
                matches!(
                    got,
                    Err(MoltError::InstallerNeedsWindow {
                        why: WindowReason::LicenceAgreement,
                        ..
                    })
                ),
                "{name}: {got:?}"
            );
        } else if lower.contains("pkg") {
            assert_eq!(got, Err(MoltError::DmgContainsPkg), "{name}");
        } else {
            assert_eq!(got, Ok(Extracted::Handled), "{name}");
            eprintln!("{name}: {:?}", names(&dest));
            assert_eq!(
                p.verify_bundle(&dest).await,
                Ok(BundleCheck::Valid),
                "{name}"
            );
        }
        assert!(!attached(&dir.join(&name)), "{name} is still mounted");
    }
    assert!(seen > 0, "no images in {}", dir.display());
}

#[test]
fn the_build_decides_the_architecture() {
    assert_eq!(host_info("x86_64").unwrap().arch, Arch::X64);
    assert_eq!(host_info("aarch64").unwrap().arch, Arch::Arm64);
    assert!(host_info("riscv64").is_err());
}
