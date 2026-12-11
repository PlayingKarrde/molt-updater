//! Archive extraction (git-updater `install.extractArchive`, `tar.js`, `restoreZipModes`).
//!
//! Zip (modes re-applied), tar and tar.gz/xz/bz2 (modes and symlinks), 7z, and a bare
//! file (an `.exe`, an `.AppImage` made 755). Every format shares the same containment
//! rules ([`path`]): a name that would leave the destination is refused, and so is a write
//! through a symlinked directory.
//!
//! Extraction is synchronous and can take a while on a large archive; the engine runs it on
//! a blocking thread. [`unpack`] is the async entry point only because the platform gets
//! first refusal (macOS `.dmg`/`.zip`).

mod path;
mod sevenz;
mod tar;
mod zip;

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use molt_core::MoltError;
use molt_platform::{Extracted, Platform};

use crate::Unpacked;
use crate::fs::{FsOps, StdFs};
use crate::is_bundle_dir;

pub use path::{Containment, safe_join, safe_link_target};
pub use tar::{extract_tar, extract_tar_file};

/// The permission bits Molt applies from an archive: `rwx` for user, group and other.
/// setuid, setgid and sticky are dropped (D8-F16): git-updater applies `mode & 0o7777`, which
/// would make Molt create setuid files if it ever ran elevated.
pub(crate) const MODE_MASK: u32 = 0o777;

/// What an extractor wrote: the path relative to the destination, `/`-separated, and the
/// Unix mode the archive recorded (`0` when it recorded none). The mode is reported on every
/// OS, even where applying it is a no-op, so the permission logic can be asserted anywhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub path: String,
    pub mode: u32,
    pub kind: EntryKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Symlink,
    Hardlink,
}

/// `chmod` where the OS has one; nothing elsewhere. Failures are ignored (git-updater's
/// `try { chmodSync } catch {}`).
#[cfg(unix)]
pub(crate) fn apply_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
pub(crate) fn apply_mode(_path: &Path, _mode: u32) {}

/// Create the file (replacing it) and copy `data` in. A symlink already at `path` is
/// removed first, never written through: it could point anywhere (D8-F16).
pub(crate) fn write_file(path: &Path, data: &mut (impl Read + ?Sized)) -> io::Result<u64> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        remove_link(path)?;
    }
    let mut file = File::create(path)?;
    io::copy(data, &mut file)
}

/// Remove whatever is at `path` when it is a symlink (never what it points at). Windows
/// removes a link to a directory with `remove_dir`, not `remove_file`.
pub(crate) fn remove_link(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        #[cfg(windows)]
        Err(_) if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) => {
            fs::remove_dir(path)
        }
        other => other,
    }
}

/// Create a symlink holding `target` verbatim.
#[cfg(unix)]
pub(crate) fn make_symlink(target: &str, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
pub(crate) fn make_symlink(target: &str, link: &Path) -> io::Result<()> {
    // Windows wants to know whether the target is a directory; decide the way Node does,
    // by looking at what the target is right now.
    let resolved = link.parent().unwrap_or(Path::new("")).join(target);
    // Windows does not follow a link whose text has `/` in it (the lookup fails with
    // "filename syntax is incorrect"), so the text uses `\`.
    let text = target.replace('/', "\\");
    if resolved.is_dir() {
        std::os::windows::fs::symlink_dir(text, link)
    } else {
        std::os::windows::fs::symlink_file(text, link)
    }
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn make_symlink(_target: &str, _link: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// If the archive wraps everything in `n` leading single-folder levels, descend past them.
///
/// Never into a bundle (`Foo.app`, `.framework`, ...): on macOS an application is a
/// directory, and flattening into it installs a `Contents` folder with no app around it. Never
/// into a file. A link to a folder counts as a folder (git-updater `statSync` follows it).
pub fn strip_dirs(root: &Path, n: u32) -> PathBuf {
    let mut cur = root.to_owned();
    for _ in 0..n {
        let Ok(read) = fs::read_dir(&cur) else {
            break;
        };
        let names: Vec<_> = read.filter_map(Result::ok).map(|e| e.file_name()).collect();
        let [only] = names.as_slice() else {
            break;
        };
        if is_bundle_dir(&only.to_string_lossy()) {
            break; // the payload itself: never descend into it
        }
        let next = cur.join(only);
        if !fs::metadata(&next).is_ok_and(|m| m.is_dir()) {
            break;
        }
        cur = next;
    }
    cur
}

fn extract_error(archive: &Path, detail: impl std::fmt::Display) -> MoltError {
    MoltError::Extract {
        file: archive.file_name().map_or_else(
            || archive.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        ),
        timed_out: false,
        detail: detail.to_string(),
    }
}

/// Extract (or place) `archive` into the existing folder `stage`, picking the format from the
/// name: `.7z`, `.zip`, `.tar.gz`/`.tgz`/`.tar`, `.tar.xz`/`.txz`, `.tar.bz2`/`.tbz2`/`.tbz`; anything else is a bare
/// portable file (an `.exe`, an `.AppImage`), copied in and made executable.
pub fn extract_archive(archive: &Path, stage: &Path) -> Result<Vec<Written>, MoltError> {
    let lower = archive.to_string_lossy().to_ascii_lowercase();
    let ends = |exts: &[&str]| exts.iter().any(|e| lower.ends_with(e));
    let fail = |e: io::Error| extract_error(archive, e);
    if ends(&[".7z"]) {
        sevenz::extract_7z(archive, stage).map_err(fail)
    } else if ends(&[".zip"]) {
        zip::extract_zip(archive, stage).map_err(fail)
    } else if ends(&[".tar.gz", ".tgz", ".tar"]) {
        tar::extract_tar_file(archive, stage).map_err(fail)
    } else if ends(&[".tar.xz", ".txz"]) {
        // 7-Zip unwraps the outer compressor in git-updater and the tar reader takes it from
        // there (7-Zip itself would drop the mode bits); here the stream is chained.
        let input = io::BufReader::new(File::open(archive).map_err(fail)?);
        let xz = lzma_rust2::XzReader::new(input, true);
        tar::extract_tar(xz, stage).map_err(fail)
    } else if ends(&[".tar.bz2", ".tbz2", ".tbz"]) {
        let input = io::BufReader::new(File::open(archive).map_err(fail)?);
        tar::extract_tar(bzip2::read::MultiBzDecoder::new(input), stage).map_err(fail)
    } else {
        // A bare portable file. An AppImage arrives as plain bytes with no permission bits
        // anywhere, so it has to be made executable here or it simply will not run.
        let name = archive
            .file_name()
            .ok_or_else(|| extract_error(archive, "not a file"))?;
        let placed = stage.join(name);
        fs::copy(archive, &placed).map_err(fail)?;
        apply_mode(&placed, 0o755);
        Ok(vec![Written {
            path: name.to_string_lossy().into_owned(),
            mode: 0o755,
            kind: EntryKind::File,
        }])
    }
}

/// `unpack` (see the crate root): the platform first, then the generic extractors, then the
/// wrapper folders flattened and the payload listed.
pub(crate) async fn unpack<P: Platform>(
    platform: &P,
    archive: &Path,
    stage: &Path,
    strip: Option<u32>,
) -> Result<Unpacked, MoltError> {
    fs::create_dir_all(stage).map_err(|e| extract_error(archive, e))?;
    // macOS handles .dmg and .zip itself (ditto / hdiutil), because a .app bundle's
    // symlinks, modes and code signature do not survive a generic unzipper.
    if platform.extract_bundle(archive, stage).await? == Extracted::NotHandled {
        extract_archive(archive, stage)?;
    }
    // Auto-flatten version-named wrapper folders (deskflow-1.26.0-.../). An explicit strip wins.
    let root = strip_dirs(stage, strip.unwrap_or(u32::MAX));
    let mut files = StdFs.walk(&root).map_err(|e| extract_error(archive, e))?;
    files.sort();
    if files.is_empty() {
        return Err(extract_error(archive, "archive contained no files"));
    }
    Ok(Unpacked { files, root })
}
