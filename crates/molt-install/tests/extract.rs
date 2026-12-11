//! Archive extraction: ports of git-updater's `extract.test.js` (tar, zip, link targets,
//! bundle preservation, symlink containment) and the pure half of `hardening.test.js`
//! (a bad archive, the empty archive), plus tests for the formats the JS leaves to 7-Zip.
//!
//! The permission bits are asserted from the extractor's own report on every OS, and from
//! the filesystem where the OS has them: gating a whole test on the OS is how a vacuous test
//! goes unnoticed.

#[path = "common_archive/mod.rs"]
mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::*;
use molt_core::MoltError;
use molt_core::host::Os;
use molt_install::archive::{
    Containment, EntryKind, Written, extract_archive, extract_tar, extract_tar_file,
    safe_link_target,
};
use molt_install::fs::{FsOps, StdFs};
use molt_platform::Extracted;

fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn tar_into(entries: &[TarEntry], dest: &Path) -> Vec<Written> {
    extract_tar(&make_tar(entries)[..], dest).unwrap()
}

fn paths(written: &[Written]) -> Vec<String> {
    let mut p: Vec<_> = written.iter().map(|w| w.path.clone()).collect();
    p.sort();
    p
}

fn modes(written: &[Written]) -> Vec<(String, u32)> {
    let mut m: Vec<_> = written.iter().map(|w| (w.path.clone(), w.mode)).collect();
    m.sort();
    m
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut f = StdFs.walk(dir).unwrap();
    f.sort();
    f
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

fn exists_or_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn unpack_with(
    platform: &FakePlatform,
    archive: &Path,
    stage: &Path,
    strip: Option<u32>,
) -> Result<molt_install::Unpacked, MoltError> {
    block_on(molt_install::unpack(platform, archive, stage, strip))
}

fn unpack_plain(archive: &Path, stage: &Path) -> Result<molt_install::Unpacked, MoltError> {
    unpack_with(&FakePlatform::new(Os::Linux), archive, stage, None)
}

fn detail(e: &MoltError) -> String {
    match e {
        MoltError::Extract { detail, .. } => detail.clone(),
        other => panic!("not an Extract error: {other:?}"),
    }
}

// ---- tar ----------------------------------------------------------------------------------

#[test]
fn tar_extracts_files_and_directories_with_their_contents() {
    let dir = tmp();
    let written = tar_into(
        &[
            TarEntry::dir("app/", 0o755),
            TarEntry::file("app/README", "hello", 0o644),
            TarEntry::file("app/bin/run", "#!/bin/sh\n", 0o755),
        ],
        dir.path(),
    );
    assert_eq!(read(dir.path().join("app/README")), "hello");
    assert_eq!(read(dir.path().join("app/bin/run")), "#!/bin/sh\n");
    assert_eq!(paths(&written), ["app/README", "app/bin/run"]);
}

#[test]
fn tar_the_executable_bit_is_read_off_the_header_and_applied_where_the_os_has_one() {
    let dir = tmp();
    let written = tar_into(
        &[
            TarEntry::file("run.sh", "#!/bin/sh\n", 0o755),
            TarEntry::file("data.txt", "x", 0o644),
        ],
        dir.path(),
    );
    // Header parsing is platform-independent, so it is asserted on every host.
    assert_eq!(
        modes(&written),
        [("data.txt".to_owned(), 0o644), ("run.sh".to_owned(), 0o755)]
    );
    assert!(written.iter().all(|w| w.kind == EntryKind::File));
    #[cfg(unix)]
    {
        assert_eq!(mode_of(&dir.path().join("run.sh")), 0o755);
        assert_eq!(mode_of(&dir.path().join("data.txt")), 0o644);
    }
}

#[test]
fn tar_a_file_with_mode_zero_keeps_the_default_mode() {
    // `if (mode)` in the JS: a header with no mode is not chmod'ed to 0.
    let dir = tmp();
    let written = tar_into(&[TarEntry::file("plain.txt", "x", 0)], dir.path());
    assert_eq!(modes(&written), [("plain.txt".to_owned(), 0)]);
    #[cfg(unix)]
    {
        fs::write(dir.path().join("reference"), "x").unwrap();
        assert_eq!(
            mode_of(&dir.path().join("plain.txt")),
            mode_of(&dir.path().join("reference"))
        );
    }
}

#[test]
fn tar_setuid_setgid_and_sticky_bits_are_dropped() {
    // D8-F16: git-updater applies `mode & 0o7777`; Molt keeps only the rwx bits.
    let dir = tmp();
    let written = tar_into(
        &[
            TarEntry::file("tool", "x", 0o6755),
            TarEntry::file("sticky", "x", 0o1644),
            TarEntry::dir("shared/", 0o1777),
        ],
        dir.path(),
    );
    assert_eq!(
        modes(&written),
        [("sticky".to_owned(), 0o644), ("tool".to_owned(), 0o755)]
    );
    #[cfg(unix)]
    {
        assert_eq!(mode_of(&dir.path().join("tool")), 0o755);
        assert_eq!(mode_of(&dir.path().join("sticky")), 0o644);
        assert_eq!(mode_of(&dir.path().join("shared")), 0o777);
    }
}

#[test]
fn tar_path_traversal_entries_are_dropped_and_the_rest_still_extract() {
    let base = tmp();
    let inner = base.path().join("inner");
    fs::create_dir(&inner).unwrap();
    let written = tar_into(
        &[
            TarEntry::file("../outside.txt", "pwned", 0o644),
            TarEntry::file("/etc/passwd", "pwned", 0o644),
            TarEntry::file("a/../../outside2.txt", "pwned", 0o644),
            TarEntry::file("C:/windows/evil.txt", "pwned", 0o644),
            TarEntry::file("..\\outside3.txt", "pwned", 0o644),
            TarEntry::file("safe.txt", "ok", 0o644),
        ],
        &inner,
    );
    assert!(!base.path().join("outside.txt").exists());
    assert!(!base.path().join("outside2.txt").exists());
    assert!(!base.path().join("outside3.txt").exists());
    assert_eq!(files_in(base.path()), ["inner/safe.txt"]);
    assert_eq!(paths(&written), ["safe.txt"]);
    assert_eq!(read(inner.join("safe.txt")), "ok");
}

#[test]
fn tar_gnu_long_names_are_applied_to_the_entry_that_follows() {
    let dir = tmp();
    let long = format!("a-very/deeply/nested/{}/file.txt", "x".repeat(120));
    tar_into(
        &[
            TarEntry::special("././@LongLink", b'L', format!("{long}\0").as_bytes()),
            TarEntry::file("truncated-placeholder", "content", 0o644),
        ],
        dir.path(),
    );
    assert_eq!(read(dir.path().join(&long)), "content");
    assert!(!dir.path().join("truncated-placeholder").exists());
}

#[test]
fn tar_a_pax_path_header_names_the_entry_that_follows() {
    let dir = tmp();
    let path = format!("pax/{}/deep.txt", "y".repeat(150));
    // "<len> path=<value>\n", len counting the whole record including its own digits.
    let body = format!(" path={path}\n");
    let len = (1..)
        .find(|l: &usize| l.to_string().len() + body.len() == *l)
        .unwrap();
    let record = format!("{len}{body}");
    assert_eq!(record.len(), len, "the test's own record is well formed");
    let written = tar_into(
        &[
            TarEntry::special("PaxHeader/x", b'x', record.as_bytes()),
            TarEntry::file("short", "pax!", 0o644),
        ],
        dir.path(),
    );
    assert_eq!(read(dir.path().join(&path)), "pax!");
    assert_eq!(paths(&written), [path]);
}

#[test]
fn tar_a_global_pax_header_is_ignored() {
    let dir = tmp();
    tar_into(
        &[
            TarEntry::special("pax_global_header", b'g', b"52 comment=abcdef0123456789\n"),
            TarEntry::file("kept.txt", "k", 0o644),
        ],
        dir.path(),
    );
    assert_eq!(files_in(dir.path()), ["kept.txt"]);
}

#[test]
fn tar_symlinks_are_recreated_not_flattened_into_copies() {
    if !can_symlink() {
        eprintln!("skipped: needs symlink privilege");
        return;
    }
    let dir = tmp();
    let written = tar_into(
        &[
            TarEntry::dir("Versions/A/", 0o755),
            TarEntry::file("Versions/A/lib", "real", 0o644),
            TarEntry::symlink("Versions/Current", "A"),
        ],
        dir.path(),
    );
    let link = dir.path().join("Versions/Current");
    assert!(is_symlink(&link));
    assert_eq!(fs::read_link(&link).unwrap(), Path::new("A"));
    assert!(
        written
            .iter()
            .any(|w| w.path == "Versions/Current" && w.kind == EntryKind::Symlink)
    );
}

#[test]
fn tar_gz_on_disk_is_gunzipped_transparently() {
    let dir = tmp();
    let gz = dir.path().join("app-1.0-linux-x86_64.tar.gz");
    fs::write(
        &gz,
        gzip(&make_tar(&[TarEntry::file("app/run", "go", 0o755)])),
    )
    .unwrap();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    extract_tar_file(&gz, &out).unwrap();
    assert_eq!(read(out.join("app/run")), "go");
}

#[test]
fn tar_gzip_is_recognised_by_its_magic_even_without_the_name() {
    let dir = tmp();
    let odd = dir.path().join("download.tar");
    fs::write(&odd, gzip(&make_tar(&[TarEntry::file("run", "go", 0o755)]))).unwrap();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    extract_tar_file(&odd, &out).unwrap();
    assert_eq!(read(out.join("run")), "go");
}

#[test]
fn tar_a_corrupt_gzip_is_an_error_even_when_only_the_trailer_is_damaged() {
    let dir = tmp();
    let mut bytes = gzip(&make_tar(&[TarEntry::file("run", "go", 0o755)]));
    let n = bytes.len();
    bytes[n - 8] ^= 0xff; // the CRC32 in the gzip trailer, after the tar's end marker
    let gz = dir.path().join("x.tar.gz");
    fs::write(&gz, bytes).unwrap();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    assert!(extract_tar_file(&gz, &out).is_err());
    // And a file that only claims to be gzip.
    fs::write(&gz, b"definitely not gzip").unwrap();
    assert!(extract_tar_file(&gz, &out).is_err());
}

#[test]
fn tar_a_truncated_plain_tar_is_an_extract_error() {
    // D8-F16: git-updater slices the buffer and keeps the part that exists; compressed streams
    // already failed, and now so does a plain tar.
    let full = make_tar(&[
        TarEntry::file("whole.txt", "complete", 0o644),
        TarEntry::file("cut.txt", "0123456789", 0o644),
        TarEntry::file("never.txt", "x", 0o644),
    ]);
    // Cut inside a data block, inside a header, and just short of a padded block's end.
    for keep in [512 * 3 + 4, 512 * 2 + 100, 512 * 4 - 1, 512 * 3] {
        let dir = tmp();
        let err = extract_tar(&full[..keep], dir.path()).unwrap_err();
        assert_eq!(
            err.kind(),
            std::io::ErrorKind::UnexpectedEof,
            "cut at {keep}"
        );

        // The same through the format dispatch: an `Extract` error naming the file.
        let archive = dir.path().join("cut.tar");
        fs::write(&archive, &full[..keep]).unwrap();
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        match extract_archive(&archive, &out) {
            Err(MoltError::Extract { file, .. }) => assert_eq!(file, "cut.tar"),
            other => panic!("cut at {keep}: {other:?}"),
        }
    }
    // A tar that simply ends on a block boundary without its zero blocks is complete.
    let dir = tmp();
    extract_tar(&full[..512 * 2], dir.path()).unwrap();
    assert_eq!(read(dir.path().join("whole.txt")), "complete");
}

#[test]
fn tar_unsupported_entry_types_are_skipped_without_losing_sync() {
    let dir = tmp();
    let fifo = TarEntry::special("a-fifo", b'6', b"");
    let device = TarEntry::special("a-device", b'3', b"");
    let gnu_long_link = TarEntry::special("././@LongLink", b'K', b"ignored-link-target\0");
    tar_into(
        &[
            fifo,
            device,
            gnu_long_link,
            TarEntry::file("after.txt", "still here", 0o644),
        ],
        dir.path(),
    );
    assert_eq!(files_in(dir.path()), ["after.txt"]);
}

#[test]
fn tar_a_file_in_the_way_of_a_directory_entry_is_an_error() {
    let dir = tmp();
    let err = extract_tar(
        &make_tar(&[
            TarEntry::file("thing", "i am a file", 0o644),
            TarEntry::dir("thing/", 0o755),
        ])[..],
        dir.path(),
    );
    assert!(err.is_err());
}

#[test]
fn tar_an_old_style_entry_with_a_nul_type_is_a_regular_file() {
    let dir = tmp();
    let mut old = TarEntry::file("old.txt", "v7", 0o644);
    old.kind = 0;
    tar_into(&[old], dir.path());
    assert_eq!(read(dir.path().join("old.txt")), "v7");
}

#[test]
fn tar_directory_modes_are_applied_last_so_a_read_only_dir_can_still_be_filled() {
    let dir = tmp();
    let written = tar_into(
        &[
            TarEntry::dir("ro/", 0o555),
            TarEntry::file("ro/inside.txt", "x", 0o644),
        ],
        dir.path(),
    );
    assert_eq!(paths(&written), ["ro/inside.txt"]);
    #[cfg(unix)]
    {
        assert_eq!(mode_of(&dir.path().join("ro")), 0o555);
        // let the temp dir clean up after itself
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.path().join("ro"), fs::Permissions::from_mode(0o755)).unwrap();
    }
}

// ---- symlink containment (CVE-2026-76845 shape) -------------------------------------------
// Lexical path checks alone are not enough. If a path component at the destination already
// exists as a symlink pointing outside the extraction root, an archive with no "..", no
// absolute path and nothing else suspicious writes straight through it.

#[test]
fn tar_never_writes_through_a_preexisting_symlinked_path_component() {
    if !can_symlink() {
        return;
    }
    let base = tmp();
    let dest = base.path().join("stage");
    let outside = base.path().join("outside");
    fs::create_dir(&dest).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep.txt"), "ORIGINAL").unwrap();
    make_dir_symlink(&outside, &dest.join("cfg"));

    // An innocent-looking entry name: the escape is entirely in the planted symlink.
    tar_into(&[TarEntry::file("cfg/keep.txt", "PWNED", 0o644)], &dest);

    assert_eq!(read(outside.join("keep.txt")), "ORIGINAL");
}

#[test]
fn tar_a_symlinked_component_does_not_let_a_directory_entry_escape_either() {
    if !can_symlink() {
        return;
    }
    let base = tmp();
    let dest = base.path().join("stage");
    let outside = base.path().join("outside");
    fs::create_dir(&dest).unwrap();
    fs::create_dir(&outside).unwrap();
    make_dir_symlink(&outside, &dest.join("cfg"));
    tar_into(&[TarEntry::dir("cfg/sub/", 0o755)], &dest);
    assert!(!outside.join("sub").exists());
}

#[test]
fn containment_accepts_paths_inside_and_rejects_ones_reached_via_a_symlink() {
    if !can_symlink() {
        return;
    }
    let base = tmp();
    let dest = base.path().join("stage");
    let outside = base.path().join("outside");
    fs::create_dir(&dest).unwrap();
    fs::create_dir(&outside).unwrap();
    make_dir_symlink(&outside, &dest.join("cfg"));
    let mut c = Containment::new(&dest);
    assert!(c.allows(&dest.join("ok.txt")));
    assert!(c.allows(&dest.join("new/deep/ok.txt"))); // not created yet
    assert!(!c.allows(&dest.join("cfg/keep.txt")));
}

#[test]
fn containment_memoising_one_directory_does_not_let_a_sibling_escape() {
    if !can_symlink() {
        return;
    }
    let base = tmp();
    let dest = base.path().join("stage");
    let outside = base.path().join("outside");
    fs::create_dir_all(dest.join("good")).unwrap();
    fs::create_dir(&outside).unwrap();
    make_dir_symlink(&outside, &dest.join("evil"));
    let mut c = Containment::new(&dest);
    // Warm the cache with a legitimate directory first: the escape must still be rejected
    // afterwards, i.e. the memo is per directory and never a blanket verdict.
    assert!(c.allows(&dest.join("good/a.txt")));
    assert!(!c.allows(&dest.join("evil/a.txt")));
    assert!(c.allows(&dest.join("good/b.txt"))); // cache hit, still allowed
    assert!(!c.allows(&dest.join("evil/b.txt"))); // cache hit, still denied
}

#[test]
fn containment_with_a_vanished_destination_allows_nothing() {
    let base = tmp();
    let gone = base.path().join("gone");
    let mut c = Containment::new(&gone);
    assert!(!c.allows(&gone.join("a.txt")));
}

/// A link the archive itself plants: lexically inside the root, really outside it. `c`
/// resolves to the stage's parent: `p/q/b` is a link up to the root, and `c` goes "up" from
/// that link. Layout: `base/{stage,victim.txt}`; the stage is `base/stage`.
fn escape_via_planted_link_entries() -> Vec<TarEntry> {
    vec![
        TarEntry::dir("p/q/", 0o755),
        TarEntry::symlink("p/q/b", "../.."),
        TarEntry::symlink("c-link", "p/q/b/.."),
    ]
}

#[test]
fn tar_a_link_that_resolves_outside_only_after_extraction_cannot_be_written_through() {
    // D8-F16: the memo is cleared after a link, and a file entry replaces a link.
    if !can_symlink() {
        return;
    }
    let base = tmp();
    let dest = base.path().join("stage");
    fs::create_dir(&dest).unwrap();
    fs::write(base.path().join("victim.txt"), "ORIGINAL").unwrap();

    let mut entries = escape_via_planted_link_entries();
    // The verdict for `c-link/` is cached before the link exists (a hardlink to nothing is
    // skipped without creating the directory), then the link appears.
    entries.insert(0, TarEntry::hardlink("c-link/early", "nothing"));
    entries.push(TarEntry::file("c-link/pwned.txt", "PWNED", 0o644));
    entries.push(TarEntry::file("c-link/victim.txt", "PWNED", 0o644));
    // A file entry named like a link planted earlier must replace the link, not write
    // through it.
    entries.push(TarEntry::symlink("evil", "c-link/victim.txt"));
    entries.push(TarEntry::file("evil", "PWNED", 0o644));
    tar_into(&entries, &dest);

    assert!(
        !base.path().join("pwned.txt").exists(),
        "wrote through the planted link"
    );
    assert_eq!(read(base.path().join("victim.txt")), "ORIGINAL");
    // `evil` is now a plain file inside the stage.
    assert!(!is_symlink(&dest.join("evil")));
    assert_eq!(read(dest.join("evil")), "PWNED");
}

#[test]
fn tar_a_hardlink_whose_source_really_lives_outside_the_root_is_refused() {
    // D8-F16.
    if !can_symlink() {
        return;
    }
    let base = tmp();
    let dest = base.path().join("stage");
    fs::create_dir(&dest).unwrap();
    fs::write(base.path().join("victim.txt"), "SECRET").unwrap();
    let mut entries = escape_via_planted_link_entries();
    entries.push(TarEntry::hardlink("stolen.txt", "c-link/victim.txt"));
    tar_into(&entries, &dest);
    assert!(!exists_or_link(&dest.join("stolen.txt")));
}

#[test]
fn tar_a_directory_entry_on_top_of_a_planted_link_never_chmods_its_target() {
    // D8-F16: git-updater's `chmodSync` follows the link.
    if !can_symlink() {
        return;
    }
    let base = tmp();
    let dest = base.path().join("stage");
    let outside = base.path().join("outside");
    fs::create_dir(&dest).unwrap();
    fs::create_dir(&outside).unwrap();
    // An existing link in the stage to a directory that is not part of it.
    make_dir_symlink(&outside, &dest.join("lnk"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o750)).unwrap();
        tar_into(&[TarEntry::dir("lnk/", 0o777)], &dest);
        assert_eq!(mode_of(&outside), 0o750);
    }
}

// ---- link targets --------------------------------------------------------------------------
// A .app bundle and every framework inside it is held together by relative symlinks, most of
// them upward. Validating a target against the LINK'S OWN directory rather than the extraction
// root rejects anything containing "..", which drops those links and produces a bundle that
// extracts clean and then fails at first launch.

#[test]
fn tar_link_targets_may_point_upward_inside_the_root_but_never_out_of_it() {
    if !can_symlink() {
        return;
    }
    let dir = tmp();
    tar_into(
        &[
            TarEntry::dir("Contents/Frameworks/", 0o755),
            TarEntry::file("Contents/Frameworks/libfoo.dylib", "REAL", 0o755),
            TarEntry::dir("Contents/MacOS/", 0o755),
            TarEntry::symlink("Contents/Frameworks/Current", "libfoo.dylib"),
            TarEntry::symlink("Contents/MacOS/libfoo.dylib", "../Frameworks/libfoo.dylib"),
            TarEntry::symlink("Contents/MacOS/deep", "../Frameworks"),
            TarEntry::symlink("Contents/MacOS/escape", "../../../../../../etc/passwd"),
            TarEntry::symlink("Contents/MacOS/absolute", "/etc/passwd"),
        ],
        dir.path(),
    );
    let has = |p: &str| exists_or_link(&dir.path().join(p));
    assert!(
        has("Contents/Frameworks/Current"),
        "same-directory target kept"
    );
    assert!(
        has("Contents/MacOS/libfoo.dylib"),
        "upward target inside the root kept"
    );
    assert!(
        has("Contents/MacOS/deep"),
        "upward target to a directory kept"
    );
    assert!(
        !has("Contents/MacOS/escape"),
        "target leaving the root dropped"
    );
    assert!(!has("Contents/MacOS/absolute"), "absolute target dropped");
    // The link is written verbatim so the bundle keeps its own relative form.
    assert_eq!(
        fs::read_link(dir.path().join("Contents/MacOS/libfoo.dylib"))
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/"),
        "../Frameworks/libfoo.dylib"
    );
    assert_eq!(read(dir.path().join("Contents/MacOS/libfoo.dylib")), "REAL");
}

#[test]
fn tar_a_hardlink_target_is_resolved_against_the_archive_root_not_the_entry_directory() {
    let dir = tmp();
    let written = tar_into(
        &[
            TarEntry::dir("lib/", 0o755),
            TarEntry::file("lib/real.so", "PAYLOAD", 0o755),
            TarEntry::dir("bin/", 0o755),
            TarEntry::hardlink("bin/linked.so", "lib/real.so"),
            TarEntry::hardlink("bin/missing.so", "lib/nothing.so"),
        ],
        dir.path(),
    );
    assert_eq!(read(dir.path().join("bin/linked.so")), "PAYLOAD");
    // A hardlink to something that is not there is skipped silently.
    assert!(!dir.path().join("bin/missing.so").exists());
    assert!(
        written
            .iter()
            .any(|w| w.path == "bin/linked.so" && w.kind == EntryKind::Hardlink)
    );
}

#[test]
fn safe_link_target_upward_inside_the_root_resolves_escaping_and_absolute_do_not() {
    let root = Path::new("/tmp/stage");
    let link_dir = root.join("Contents/MacOS");
    let norm = |p: Option<PathBuf>| p.map(|p| p.to_string_lossy().replace('\\', "/"));
    assert_eq!(
        norm(safe_link_target(
            root,
            &link_dir,
            "../Frameworks/libfoo.dylib"
        )),
        Some("/tmp/stage/Contents/Frameworks/libfoo.dylib".to_owned())
    );
    assert_eq!(
        norm(safe_link_target(root, &link_dir, "sibling.dylib")),
        Some("/tmp/stage/Contents/MacOS/sibling.dylib".to_owned())
    );
    assert_eq!(
        safe_link_target(root, &link_dir, "../../../../etc/passwd"),
        None
    );
    assert_eq!(safe_link_target(root, &link_dir, "/etc/passwd"), None);
    assert_eq!(safe_link_target(root, &link_dir, ""), None);
}

// ---- the other compressors ----------------------------------------------------------------

fn tarball_entries() -> Vec<TarEntry> {
    vec![
        TarEntry::dir("tool-2.0/", 0o755),
        TarEntry::file("tool-2.0/tool", "bin", 0o755),
        TarEntry::file("tool-2.0/README", "doc", 0o644),
    ]
}

fn extract_named(name: &str, bytes: Vec<u8>) -> (tempfile::TempDir, Vec<Written>) {
    let dir = tmp();
    let archive = dir.path().join(name);
    fs::write(&archive, bytes).unwrap();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let written = extract_archive(&archive, &out).unwrap();
    (dir, written)
}

#[test]
fn tar_xz_keeps_the_unix_modes() {
    let (dir, written) = extract_named("tool-2.0-linux.tar.xz", xz(&make_tar(&tarball_entries())));
    assert_eq!(
        modes(&written),
        [
            ("tool-2.0/README".to_owned(), 0o644),
            ("tool-2.0/tool".to_owned(), 0o755)
        ]
    );
    assert_eq!(read(dir.path().join("out/tool-2.0/tool")), "bin");
    #[cfg(unix)]
    assert_eq!(mode_of(&dir.path().join("out/tool-2.0/tool")), 0o755);
}

#[test]
fn tar_bz2_keeps_the_unix_modes() {
    let (dir, written) = extract_named(
        "tool-2.0-linux.tar.bz2",
        bzip(&make_tar(&tarball_entries())),
    );
    assert_eq!(paths(&written), ["tool-2.0/README", "tool-2.0/tool"]);
    #[cfg(unix)]
    assert_eq!(mode_of(&dir.path().join("out/tool-2.0/tool")), 0o755);
    assert_eq!(read(dir.path().join("out/tool-2.0/README")), "doc");
}

#[test]
fn tar_bz2_with_several_concatenated_streams_is_read_to_the_end() {
    let tar = make_tar(&tarball_entries());
    let mid = 512 * 3;
    let mut two = bzip(&tar[..mid]);
    two.extend(bzip(&tar[mid..]));
    let (dir, written) = extract_named("multi.tar.bz2", two);
    assert_eq!(written.len(), 2);
    assert_eq!(read(dir.path().join("out/tool-2.0/tool")), "bin");
}

#[test]
fn tar_xz_and_bz2_that_are_cut_short_or_not_compressed_at_all_are_errors() {
    for (name, bytes) in [
        ("a.tar.xz", xz(&make_tar(&tarball_entries()))),
        ("a.tar.bz2", bzip(&make_tar(&tarball_entries()))),
    ] {
        let dir = tmp();
        let archive = dir.path().join(name);
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        fs::write(&archive, &bytes[..bytes.len() / 2]).unwrap();
        assert!(extract_archive(&archive, &out).is_err(), "{name} truncated");
        fs::write(&archive, b"plain text, not compressed").unwrap();
        assert!(extract_archive(&archive, &out).is_err(), "{name} garbage");
    }
}

#[test]
fn the_format_is_chosen_from_the_name_without_regard_to_case() {
    for name in ["APP.TGZ", "App.Tar.Gz"] {
        let (dir, written) =
            extract_named(name, gzip(&make_tar(&[TarEntry::file("r", "x", 0o644)])));
        assert_eq!(paths(&written), ["r"], "{name}");
        assert!(dir.path().join("out/r").exists());
    }
    let (dir, written) = extract_named("PLAIN.TAR", make_tar(&[TarEntry::file("r", "x", 0o644)]));
    assert_eq!(paths(&written), ["r"]);
    assert!(dir.path().join("out/r").exists());
}

// ---- zip -----------------------------------------------------------------------------------

use std::io::Write as _;
use zip::write::SimpleFileOptions;

enum Z<'a> {
    File(&'a str, &'a [u8], u32),
    Dir(&'a str),
    Symlink(&'a str, &'a str),
}

fn make_zip(entries: &[Z<'_>], method: zip::CompressionMethod) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for e in entries {
        match e {
            Z::File(name, body, mode) => {
                let opts = SimpleFileOptions::default()
                    .compression_method(method)
                    .unix_permissions(*mode);
                w.start_file(*name, opts).unwrap();
                w.write_all(body).unwrap();
            }
            Z::Dir(name) => w
                .add_directory(*name, SimpleFileOptions::default())
                .unwrap(),
            Z::Symlink(name, target) => w
                .add_symlink(*name, *target, SimpleFileOptions::default())
                .unwrap(),
        }
    }
    w.finish().unwrap().into_inner()
}

fn stored(entries: &[Z<'_>]) -> Vec<u8> {
    make_zip(entries, zip::CompressionMethod::Stored)
}

/// Overwrite the raw external attributes (and the "version made by" host byte) of the
/// central-directory records, in order.
fn patch_central(zip: &mut [u8], attrs: &[(u32, u8)]) {
    let eocd = zip.len() - 22; // no archive comment
    assert_eq!(&zip[eocd..eocd + 4], b"PK\x05\x06");
    let mut pos = u32::from_le_bytes(zip[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
    for (attr, host) in attrs {
        assert_eq!(&zip[pos..pos + 4], b"PK\x01\x02");
        zip[pos + 5] = *host; // high byte of "version made by": 0 = MS-DOS, 3 = Unix
        zip[pos + 38..pos + 42].copy_from_slice(&attr.to_le_bytes());
        let name = u16::from_le_bytes([zip[pos + 28], zip[pos + 29]]) as usize;
        let extra = u16::from_le_bytes([zip[pos + 30], zip[pos + 31]]) as usize;
        let comment = u16::from_le_bytes([zip[pos + 32], zip[pos + 33]]) as usize;
        pos += 46 + name + extra + comment;
    }
}

fn zip_into(name: &str, bytes: Vec<u8>) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tmp();
    let archive = dir.path().join(name);
    fs::write(&archive, bytes).unwrap();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    (dir, archive, out)
}

#[test]
fn zip_entries_keep_the_executable_bit_recorded_in_the_archive() {
    let bytes = stored(&[
        Z::File("bin/run", b"#!/bin/sh\n", 0o100_755),
        Z::File("data.txt", b"x", 0o100_644),
    ]);
    // Guard the fixture: if the writer ever stops recording the bits, fail here rather than
    // silently asserting nothing below.
    let mut guard = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone())).unwrap();
    assert_eq!(
        guard.by_index(0).unwrap().unix_mode().unwrap() & 0o7777,
        0o755
    );

    let (_dir, archive, out) = zip_into("app-linux.zip", bytes);
    let written = extract_archive(&archive, &out).unwrap();
    // Resolution is platform-independent and asserted on every host; applying is POSIX-only.
    assert_eq!(
        modes(&written),
        [
            ("bin/run".to_owned(), 0o755),
            ("data.txt".to_owned(), 0o644)
        ]
    );
    assert_eq!(read(out.join("bin/run")), "#!/bin/sh\n");
    #[cfg(unix)]
    {
        assert_eq!(mode_of(&out.join("bin/run")) & 0o111, 0o111);
        assert_eq!(mode_of(&out.join("data.txt")) & 0o111, 0);
    }
}

#[test]
fn zip_setuid_setgid_and_sticky_bits_are_dropped() {
    // D8-F16.
    // The writer masks permissions to rwx, so the special bits are put in the raw field.
    let mut bytes = stored(&[
        Z::File("tool", b"x", 0o100_644),
        Z::File("sticky", b"x", 0o100_644),
        Z::File("sgid", b"x", 0o100_644),
    ]);
    patch_central(
        &mut bytes,
        &[
            (0o104_755 << 16, 3),
            (0o101_644 << 16, 3),
            (0o102_750 << 16, 3),
        ],
    );
    let (_dir, archive, out) = zip_into("setuid.zip", bytes);
    let written = extract_archive(&archive, &out).unwrap();
    assert_eq!(
        modes(&written),
        [
            ("sgid".to_owned(), 0o750),
            ("sticky".to_owned(), 0o644),
            ("tool".to_owned(), 0o755)
        ]
    );
    #[cfg(unix)]
    {
        assert_eq!(mode_of(&out.join("tool")), 0o755);
        assert_eq!(mode_of(&out.join("sgid")), 0o750);
    }
}

#[test]
fn zip_deflated_entries_extract() {
    let body = "line of text\n".repeat(500);
    let bytes = make_zip(
        &[
            Z::File("big.txt", body.as_bytes(), 0o100_644),
            Z::Dir("empty/"),
        ],
        zip::CompressionMethod::Deflated,
    );
    assert!(
        bytes.len() < body.len() / 4,
        "the fixture really is compressed"
    );
    let (_dir, archive, out) = zip_into("deflated.zip", bytes);
    extract_archive(&archive, &out).unwrap();
    assert_eq!(read(out.join("big.txt")), body);
    assert!(out.join("empty").is_dir());
}

#[test]
fn zip_names_are_clamped_inside_the_destination_never_written_outside() {
    // adm-zip's behaviour, kept: such an entry lands inside the root instead of being dropped.
    let base = tmp();
    let archive = base.path().join("evil.zip");
    fs::write(
        &archive,
        stored(&[
            Z::File("../evil.txt", b"1", 0o100_755),
            Z::File("/abs.txt", b"2", 0o100_755),
            Z::File("a/../../up.txt", b"3", 0o100_755),
            Z::File("dir\\win.txt", b"4", 0o100_755),
            Z::File("ok.txt", b"5", 0o100_755),
        ]),
    )
    .unwrap();
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    let written = extract_archive(&archive, &out).unwrap();

    assert_eq!(
        files_in(base.path()),
        [
            "evil.zip",
            "out/abs.txt",
            "out/dir/win.txt",
            "out/evil.txt",
            "out/ok.txt",
            "out/up.txt"
        ]
    );
    assert_eq!(read(out.join("evil.txt")), "1");
    assert_eq!(read(out.join("dir/win.txt")), "4");
    assert_eq!(written.len(), 5);
    // The mode is re-applied only where the name resolves inside the root as written; a
    // name that had to be clamped keeps the mode it was created with.
    #[cfg(unix)]
    {
        assert_eq!(mode_of(&out.join("ok.txt")) & 0o111, 0o111);
        for clamped in ["evil.txt", "abs.txt", "up.txt", "dir/win.txt"] {
            assert_eq!(mode_of(&out.join(clamped)) & 0o111, 0, "{clamped}");
        }
    }
}

#[test]
fn zip_a_symlink_entry_becomes_a_regular_file_holding_the_link_text() {
    // Reproduced from adm-zip, which never creates a symlink; reported as suspicious.
    let (_dir, archive, out) = zip_into(
        "links.zip",
        stored(&[
            Z::File("bin/run", b"#!/bin/sh\n", 0o100_755),
            Z::Symlink("link", "bin/run"),
        ]),
    );
    let written = extract_archive(&archive, &out).unwrap();
    assert!(!is_symlink(&out.join("link")));
    assert_eq!(read(out.join("link")), "bin/run");
    assert!(written.iter().all(|w| w.kind == EntryKind::File));
    assert_eq!(
        modes(&written),
        [("bin/run".to_owned(), 0o755), ("link".to_owned(), 0o777)]
    );
}

#[test]
fn zip_made_on_windows_carries_no_modes_and_none_are_invented() {
    // The `zip` crate synthesises 0o664 for a DOS archive; git-updater reads the raw field
    // (0 here) and applies nothing.
    let mut bytes = stored(&[
        Z::File("tool.exe", b"MZ", 0o100_755),
        Z::File("b.txt", b"x", 0o100_644),
    ]);
    patch_central(&mut bytes, &[(0x20, 0), (0x21, 0)]); // DOS "archive" and "read-only" bits
    let (_dir, archive, out) = zip_into("win.zip", bytes);
    let written = extract_archive(&archive, &out).unwrap();
    assert_eq!(
        modes(&written),
        [("b.txt".to_owned(), 0), ("tool.exe".to_owned(), 0)]
    );
    #[cfg(unix)]
    {
        fs::write(out.join("reference"), "x").unwrap();
        let default = mode_of(&out.join("reference"));
        assert_eq!(mode_of(&out.join("tool.exe")), default);
        assert_eq!(mode_of(&out.join("b.txt")), default);
    }
}

#[test]
fn zip_modes_are_taken_from_the_raw_attribute_whatever_system_wrote_it() {
    let mut bytes = stored(&[Z::File("run", b"x", 0o100_644)]);
    patch_central(&mut bytes, &[(0o100_755 << 16, 0)]); // Unix mode inside a "DOS" record
    let (_dir, archive, out) = zip_into("odd.zip", bytes);
    let written = extract_archive(&archive, &out).unwrap();
    assert_eq!(modes(&written), [("run".to_owned(), 0o755)]);
    #[cfg(unix)]
    assert_eq!(mode_of(&out.join("run")), 0o755);
}

#[test]
fn zip_never_writes_through_a_preexisting_symlinked_component() {
    if !can_symlink() {
        return;
    }
    let base = tmp();
    let outside = base.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep.txt"), "ORIGINAL").unwrap();
    let archive = base.path().join("x.zip");
    fs::write(
        &archive,
        stored(&[Z::File("cfg/keep.txt", b"PWNED", 0o100_644)]),
    )
    .unwrap();
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    make_dir_symlink(&outside, &out.join("cfg"));
    // adm-zip throws FILE_IN_THE_WAY here, so the whole extraction fails.
    assert!(extract_archive(&archive, &out).is_err());
    assert_eq!(read(outside.join("keep.txt")), "ORIGINAL");
}

#[test]
fn zip_that_is_not_a_zip_or_is_cut_short_is_an_error_naming_the_file() {
    let dir = tmp();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let bad = dir.path().join("download.zip");
    fs::write(&bad, b"this is not a zip file at all").unwrap();
    match extract_archive(&bad, &out) {
        Err(MoltError::Extract {
            file, timed_out, ..
        }) => {
            assert_eq!(file, "download.zip");
            assert!(!timed_out);
        }
        other => panic!("{other:?}"),
    }
    let good = stored(&[Z::File("a", &[b'x'; 4000], 0o100_644)]);
    fs::write(&bad, &good[..good.len() / 2]).unwrap();
    assert!(extract_archive(&bad, &out).is_err());
}

#[test]
fn zip_a_corrupted_entry_fails_its_crc() {
    let mut bytes = stored(&[Z::File("a.txt", b"hello hello hello", 0o100_644)]);
    let at = bytes.windows(5).position(|w| w == b"hello").unwrap();
    bytes[at] = b'J'; // stored data no longer matches the recorded CRC
    let (_dir, archive, out) = zip_into("crc.zip", bytes);
    assert!(extract_archive(&archive, &out).is_err());
}

#[test]
fn zip_holding_one_app_installs_the_bundle_not_its_contents() {
    let (dir, archive, _out) = zip_into(
        "Foo-1.2.3-mac.zip",
        stored(&[
            Z::Dir("Foo.app/"),
            Z::Dir("Foo.app/Contents/"),
            Z::File("Foo.app/Contents/Info.plist", b"<plist/>", 0o100_644),
            Z::File("Foo.app/Contents/MacOS/Foo", b"bin", 0o100_755),
        ]),
    );
    let stage = dir.path().join("stage");
    let unpacked = unpack_plain(&archive, &stage).unwrap();
    assert!(
        unpacked.files.iter().all(|f| f.starts_with("Foo.app/")),
        "bundle was flattened away: {:?}",
        unpacked.files
    );
    assert_eq!(unpacked.root, stage);
    assert!(stage.join("Foo.app/Contents/Info.plist").exists());
}

// ---- 7z ------------------------------------------------------------------------------------

fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

#[test]
fn sevenz_extracts_with_modes_and_symlinks() {
    let dir = tmp();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let written = extract_archive(&data("sample.7z"), &out).unwrap();
    assert_eq!(
        files_in(&out),
        ["a.txt", "bin/run", "docs/readme.txt", "link"]
    );
    assert_eq!(read(out.join("bin/run")), "#!/bin/sh\n");
    assert_eq!(read(out.join("a.txt")), "hello\n");
    let by = |p: &str| {
        written
            .iter()
            .find(|w| w.path == p)
            .unwrap_or_else(|| panic!("{p}"))
    };
    assert_eq!(by("bin/run").mode, 0o755);
    assert_eq!(by("a.txt").mode, 0o644);
    if can_symlink() {
        assert!(is_symlink(&out.join("link")));
        assert_eq!(fs::read_link(out.join("link")).unwrap(), Path::new("a.txt"));
        assert_eq!(by("link").kind, EntryKind::Symlink);
    }
    #[cfg(unix)]
    assert_eq!(mode_of(&out.join("bin/run")), 0o755);
}

#[test]
fn sevenz_setuid_bit_is_dropped() {
    // D8-F16: `setuid.7z` holds one file stored as -rwsr-xr-x.
    let dir = tmp();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let written = extract_archive(&data("setuid.7z"), &out).unwrap();
    assert_eq!(modes(&written), [("tool".to_owned(), 0o755)]);
    #[cfg(unix)]
    assert_eq!(mode_of(&out.join("tool")), 0o755);
}

#[test]
fn sevenz_a_link_pointing_out_of_the_destination_fails_the_whole_extraction() {
    // 7-Zip refuses the link and exits non-zero, which git-updater turns into a failed install.
    if !can_symlink() {
        return;
    }
    let dir = tmp();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let err = extract_archive(&data("escaping-link.7z"), &out).unwrap_err();
    assert!(detail(&err).contains("outside"), "{err:?}");
    assert!(!exists_or_link(&out.join("esc")));
}

#[test]
fn sevenz_a_cut_off_or_bogus_archive_is_an_error() {
    let dir = tmp();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let sample = fs::read(data("sample.7z")).unwrap();
    let cut = dir.path().join("cut.7z");
    fs::write(&cut, &sample[..sample.len() - 40]).unwrap();
    assert!(extract_archive(&cut, &out).is_err());
    let bogus = dir.path().join("bogus.7z");
    fs::write(&bogus, b"Is not archive").unwrap();
    let err = extract_archive(&bogus, &out).unwrap_err();
    assert!(matches!(err, MoltError::Extract { .. }));
}

// ---- unpack: the platform, flattening, the file list --------------------------------------

#[test]
fn unpack_a_tarball_flattens_its_wrapper_folder_like_a_zip_does() {
    let dir = tmp();
    let tgz = dir.path().join("deskflow-1.26.0-linux.tar.gz");
    fs::write(
        &tgz,
        gzip(&make_tar(&[
            TarEntry::dir("deskflow-1.26.0/", 0o755),
            TarEntry::file("deskflow-1.26.0/deskflow", "bin", 0o755),
            TarEntry::file("deskflow-1.26.0/README", "doc", 0o644),
        ])),
    )
    .unwrap();
    let stage = dir.path().join("stage");
    let unpacked = unpack_plain(&tgz, &stage).unwrap();
    assert_eq!(unpacked.files, ["README", "deskflow"]);
    assert_eq!(unpacked.root, stage.join("deskflow-1.26.0"));
    assert_eq!(read(unpacked.root.join("deskflow")), "bin");
}

#[test]
fn unpack_a_bare_appimage_is_placed_and_made_executable() {
    let dir = tmp();
    let img = dir.path().join("app-1.0-x86_64.AppImage");
    fs::write(&img, "ELF-ish payload").unwrap();
    let stage = dir.path().join("stage");
    let unpacked = unpack_plain(&img, &stage).unwrap();
    assert_eq!(unpacked.files, ["app-1.0-x86_64.AppImage"]);
    assert_eq!(unpacked.root, stage);
    assert_eq!(
        read(stage.join("app-1.0-x86_64.AppImage")),
        "ELF-ish payload"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // even when the download arrived read-only-ish
        fs::set_permissions(&img, fs::Permissions::from_mode(0o644)).unwrap();
        let stage2 = dir.path().join("stage2");
        unpack_plain(&img, &stage2).unwrap();
        assert_eq!(mode_of(&stage2.join("app-1.0-x86_64.AppImage")), 0o755);
    }
}

#[test]
fn unpack_a_bare_exe_and_a_tar_zst_are_placed_as_is() {
    // `.exe`: a single-file portable app. `.tar.zst` is not supported (no zstd dependency), so
    // it lands in the stage untouched, as it does in git-updater.
    for name in ["tool.exe", "tool-1.0.tar.zst"] {
        let dir = tmp();
        let src = dir.path().join(name);
        fs::write(&src, "payload").unwrap();
        let unpacked = unpack_plain(&src, &dir.path().join("stage")).unwrap();
        assert_eq!(unpacked.files, [name]);
    }
}

#[test]
fn txz_tbz2_and_tbz_are_tarballs() {
    // D8-F16: git-updater only knows `.tar.xz` and `.tar.bz2`.
    let tar = make_tar(&tarball_entries());
    for (name, bytes) in [
        ("tool-2.0.txz", xz(&tar)),
        ("TOOL-2.0.TXZ", xz(&tar)),
        ("tool-2.0.tbz2", bzip(&tar)),
        ("tool-2.0.tbz", bzip(&tar)),
    ] {
        let dir = tmp();
        let archive = dir.path().join(name);
        fs::write(&archive, bytes).unwrap();
        let stage = dir.path().join("stage");
        let unpacked = unpack_plain(&archive, &stage).unwrap();
        assert_eq!(unpacked.files, ["README", "tool"], "{name}");
        assert_eq!(unpacked.root, stage.join("tool-2.0"), "{name}");
        #[cfg(unix)]
        assert_eq!(mode_of(&unpacked.root.join("tool")), 0o755, "{name}");
    }
}

#[test]
fn unpack_an_explicit_strip_removes_exactly_that_many_wrappers() {
    let dir = tmp();
    let tar = dir.path().join("deep.tar");
    fs::write(
        &tar,
        make_tar(&[
            TarEntry::file("a/b/c/x.txt", "x", 0o644),
            TarEntry::file("a/b/c/y.txt", "y", 0o644),
        ]),
    )
    .unwrap();
    let platform = FakePlatform::new(Os::Linux);
    for (strip, root, files) in [
        (Some(0), "", vec!["a/b/c/x.txt", "a/b/c/y.txt"]),
        (Some(1), "a", vec!["b/c/x.txt", "b/c/y.txt"]),
        (Some(2), "a/b", vec!["c/x.txt", "c/y.txt"]),
        (None, "a/b/c", vec!["x.txt", "y.txt"]),
        (Some(9), "a/b/c", vec!["x.txt", "y.txt"]),
    ] {
        let stage = dir.path().join(format!("stage-{strip:?}"));
        let unpacked = unpack_with(&platform, &tar, &stage, strip).unwrap();
        assert_eq!(unpacked.root, stage.join(root), "strip {strip:?}");
        assert_eq!(unpacked.files, files, "strip {strip:?}");
    }
}

#[test]
fn unpack_lists_files_sorted_with_forward_slashes_and_no_empty_directories() {
    let dir = tmp();
    let tar = dir.path().join("x.tar");
    fs::write(
        &tar,
        make_tar(&[
            TarEntry::file("z.txt", "z", 0o644),
            TarEntry::file("sub/deep/b.txt", "b", 0o644),
            TarEntry::dir("emptydir/", 0o755),
            TarEntry::file("a.txt", "a", 0o644),
        ]),
    )
    .unwrap();
    let unpacked = unpack_plain(&tar, &dir.path().join("stage")).unwrap();
    assert_eq!(unpacked.files, ["a.txt", "sub/deep/b.txt", "z.txt"]);
}

#[test]
fn unpack_an_archive_with_nothing_in_it_is_an_error() {
    // hardening.test.js: "a bad archive leaves the current install completely untouched", the
    // part that is extraction's: an archive that extracts to zero files is refused.
    let dir = tmp();
    for (name, bytes) in [
        ("empty.zip", stored(&[])),
        ("empty.tar", make_tar(&[])),
        (
            "only-dirs.tar",
            make_tar(&[TarEntry::dir("a/", 0o755), TarEntry::dir("a/b/", 0o755)]),
        ),
        (
            "only-traversal.tar",
            make_tar(&[
                TarEntry::file("../x", "x", 0o644),
                TarEntry::file("/y", "y", 0o644),
            ]),
        ),
    ] {
        let archive = dir.path().join(name);
        fs::write(&archive, bytes).unwrap();
        let err = unpack_plain(&archive, &dir.path().join(format!("stage-{name}"))).unwrap_err();
        assert_eq!(detail(&err), "archive contained no files", "{name}");
        assert!(matches!(&err, MoltError::Extract { file, .. } if file == name));
    }
}

#[test]
fn unpack_gives_the_platform_first_refusal_and_does_not_extract_what_it_handled() {
    let dir = tmp();
    let mut platform = FakePlatform::new(Os::Macos);
    // The archive does not even exist: if the generic extractor ran it would fail.
    let archive = dir.path().join("Foo-1.2.3.dmg");
    platform.bundle = Box::new(|_, stage| {
        let bundle = stage.join("Foo.app/Contents");
        fs::create_dir_all(&bundle).unwrap();
        fs::write(bundle.join("Info.plist"), "<plist/>").unwrap();
        Ok(Extracted::Handled)
    });
    let stage = dir.path().join("stage");
    let unpacked = unpack_with(&platform, &archive, &stage, None).unwrap();
    assert_eq!(unpacked.files, ["Foo.app/Contents/Info.plist"]);
    // One .app in the stage is the payload itself: flattening stops, the bundle is installed.
    assert_eq!(unpacked.root, stage);
}

#[test]
fn unpack_flattens_a_wrapper_around_a_bundle_the_platform_extracted() {
    let dir = tmp();
    let mut platform = FakePlatform::new(Os::Macos);
    platform.bundle = Box::new(|_, stage| {
        let bundle = stage.join("Foo-1.2.3-mac/Foo.app/Contents");
        fs::create_dir_all(&bundle).unwrap();
        fs::write(bundle.join("Info.plist"), "<plist/>").unwrap();
        Ok(Extracted::Handled)
    });
    let stage = dir.path().join("stage");
    let unpacked = unpack_with(&platform, &dir.path().join("x.zip"), &stage, None).unwrap();
    assert_eq!(unpacked.root, stage.join("Foo-1.2.3-mac"));
    assert_eq!(unpacked.files, ["Foo.app/Contents/Info.plist"]);
}

#[test]
fn unpack_passes_a_platform_error_through_unchanged() {
    let dir = tmp();
    let mut platform = FakePlatform::new(Os::Macos);
    platform.bundle = Box::new(|_, _| Err(MoltError::DmgContainsPkg));
    let err = unpack_with(
        &platform,
        &dir.path().join("x.dmg"),
        &dir.path().join("s"),
        None,
    )
    .unwrap_err();
    assert!(matches!(err, MoltError::DmgContainsPkg), "{err:?}");
}

#[test]
fn unpack_asks_the_platform_with_the_archive_and_stage_it_was_given() {
    let dir = tmp();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let mut platform = FakePlatform::new(Os::Windows);
    let hook = seen.clone();
    platform.bundle = Box::new(move |archive, stage| {
        *hook.lock().unwrap() = Some((archive.to_owned(), stage.to_owned()));
        Ok(Extracted::NotHandled)
    });
    let src = dir.path().join("tool.exe");
    fs::write(&src, "MZ").unwrap();
    let stage = dir.path().join("stage");
    unpack_with(&platform, &src, &stage, None).unwrap();
    assert_eq!(seen.lock().unwrap().clone(), Some((src, stage)));
}

// ---- R2 additions --------------------------------------------------------------------------

#[test]
fn tar_a_hardlink_to_a_symlink_is_refused_even_when_the_link_text_looks_inside() {
    // D8-F16: a hardlink's source must be a real file. macOS `link(2)` follows a symlink, so
    // linking to `s` (lexically inside, really outside) would hardlink the outside file.
    if !can_symlink() {
        return;
    }
    let base = tmp();
    let dest = base.path().join("stage");
    fs::create_dir(&dest).unwrap();
    fs::write(base.path().join("victim.txt"), "SECRET").unwrap();
    let mut entries = escape_via_planted_link_entries();
    entries.push(TarEntry::symlink("s", "c-link/victim.txt"));
    entries.push(TarEntry::hardlink("h", "s"));
    tar_into(&entries, &dest);
    assert!(is_symlink(&dest.join("s")), "the symlink itself is kept");
    assert!(!exists_or_link(&dest.join("h")), "the hardlink is skipped");
    assert_eq!(read(base.path().join("victim.txt")), "SECRET");
}

#[test]
fn tar_a_file_entry_replaces_a_link_to_a_directory_and_leaves_the_directory_alone() {
    // On Windows a directory link needs `remove_dir`, not `remove_file` (`remove_link`).
    if !can_symlink() {
        return;
    }
    let dest = tmp();
    let written = tar_into(
        &[
            TarEntry::dir("sub/", 0o755),
            TarEntry::file("sub/keep.txt", "kept", 0o644),
            TarEntry::symlink("d", "sub"),
            TarEntry::file("d", "now a file", 0o644),
        ],
        dest.path(),
    );
    assert!(
        written
            .iter()
            .any(|w| w.path == "d" && w.kind == EntryKind::Symlink),
        "{written:?}"
    );
    assert!(!is_symlink(&dest.path().join("d")));
    assert_eq!(read(dest.path().join("d")), "now a file");
    assert_eq!(read(dest.path().join("sub/keep.txt")), "kept");
}

#[test]
fn tar_a_link_through_a_nested_path_resolves_on_every_os() {
    // Windows cannot follow a link whose text uses `/`; the text is written with `\` there.
    if !can_symlink() {
        return;
    }
    let dest = tmp();
    tar_into(
        &[
            TarEntry::dir("a/b/", 0o755),
            TarEntry::file("a/b/lib.txt", "lib", 0o644),
            TarEntry::dir("c/", 0o755),
            TarEntry::symlink("c/lib.txt", "../a/b/lib.txt"),
            TarEntry::symlink("c/dir", "../a/b"),
        ],
        dest.path(),
    );
    assert!(is_symlink(&dest.path().join("c/lib.txt")));
    assert_eq!(read(dest.path().join("c/lib.txt")), "lib");
    assert_eq!(read(dest.path().join("c/dir/lib.txt")), "lib");
}

/// R2 F9: a runner that can't make symlinks fails the symlink tests on CI instead of
/// letting them skip, and anywhere else they still skip.
#[test]
fn the_symlink_probe_fails_on_ci_instead_of_skipping() {
    assert!(symlink_probe_verdict(true, true));
    assert!(symlink_probe_verdict(true, false));
    assert!(!symlink_probe_verdict(false, false));
    let caught = std::panic::catch_unwind(|| symlink_probe_verdict(false, true));
    assert!(caught.is_err(), "no symlinks on CI must fail");
}

/// R2: on Windows a drive-relative segment (`C:evil`) after the first makes `PathBuf::push`
/// replace the whole path, so any `:` in an entry name is refused there.
#[cfg(windows)]
#[test]
fn a_colon_inside_an_entry_name_is_refused_on_windows() {
    let dest = Path::new(r"C:\dest");
    assert_eq!(molt_install::archive::safe_join(dest, "a/C:evil"), None);
    assert_eq!(
        molt_install::archive::safe_join(dest, "file.txt:stream"),
        None
    );
    assert_eq!(
        molt_install::archive::safe_join(dest, "a/b.txt"),
        Some(PathBuf::from(r"C:\dest\a\b.txt"))
    );
}
