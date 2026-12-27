//! Disk images, zips and signatures, through Apple's own tools.
//!
//! A `.app` carries symlinks, mode bits and a signature that a generic unzipper destroys, so
//! `ditto` unpacks zips and copies out of images that `hdiutil` mounts. Nothing here touches
//! `com.apple.quarantine`: `ditto` copies it verbatim, and what Gatekeeper then decides is
//! macOS's business (git-updater INTERNALS).
//!
//! Measured on macOS 27.0.1:
//! - `ditto -x -k` keeps `../`, absolute and through-a-planted-symlink entries inside the
//!   destination, and drops the setuid bit.
//! - `ditto <symlink> <dest>` copies what the link points at (hence [`payload`]).
//! - `hdiutil` prints a deprecation WARNING on stderr before the real reason.
//! - An attach that fails half-way leaves the image attached with nothing mounted, and every
//!   later attach of it fails (hence [`ours`]).
//! - A detach while a file is open fails with "Resource busy" (exit 16); `-force` works.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use molt_core::MoltError;
use molt_core::error::{DiskImageStep, WindowReason};

use crate::parse::{MountFailure, ToolResult, macos_mount_failure, macos_stderr_reason};
use crate::unix_exec::{Captured, capture};
use crate::{BundleCheck, Extracted};

const HDIUTIL: &str = "/usr/bin/hdiutil";
const DITTO: &str = "/usr/bin/ditto";
const CODESIGN: &str = "/usr/bin/codesign";

/// What hdiutil says (EAGAIN) when the mounting step fails, which happens now and then while
/// other images are being created or attached. Trying again works once the device it left
/// behind is gone ([`ours`]).
const TRANSIENT: &str = "Resource temporarily unavailable";
const ATTACH_RETRIES: u32 = 5;
const ATTACH_WAIT: Duration = Duration::from_secs(1);

/// Asking an image whether it has a licence, and unmounting one.
const SHORT: Duration = Duration::from_secs(30);

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn has_extension(name: &OsStr, wanted: &[&str]) -> bool {
    Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| wanted.iter().any(|w| e.eq_ignore_ascii_case(w)))
}

/// Run a tool; one that can't be started reads as "no exit code", with the reason in `err`.
async fn tool(program: &str, args: &[&OsStr], limit: Duration) -> (ToolResult, Vec<u8>) {
    match capture(program, args, limit).await {
        Ok(Captured {
            code,
            stdout,
            stderr,
            timed_out,
        }) => {
            // The deprecation notice is about hdiutil, not about this file.
            let err: Vec<String> = String::from_utf8_lossy(&stderr)
                .lines()
                .filter(|l| !l.contains("WARNING:"))
                .map(str::to_owned)
                .collect();
            let result = ToolResult {
                code,
                timed_out,
                err: err.join("\n"),
            };
            (result, stdout)
        }
        Err(e) => {
            let result = ToolResult {
                code: None,
                timed_out: false,
                err: format!("couldn't start {program}: {e}"),
            };
            (result, Vec::new())
        }
    }
}

fn exit_text(tool: &str, code: Option<i32>) -> String {
    match code {
        Some(c) => format!("{tool} exit {c}"),
        None => format!("{tool} exit n/a"),
    }
}

pub(super) async fn extract(
    archive: &Path,
    dest: &Path,
    limit: Duration,
) -> Result<Extracted, MoltError> {
    if has_extension(archive.as_os_str(), &["dmg"]) {
        extract_dmg(archive, dest, limit).await?;
        Ok(Extracted::Handled)
    } else if has_extension(archive.as_os_str(), &["zip"]) {
        extract_zip(archive, dest, limit).await?;
        Ok(Extracted::Handled)
    } else {
        Ok(Extracted::NotHandled)
    }
}

async fn extract_zip(archive: &Path, dest: &Path, limit: Duration) -> Result<(), MoltError> {
    let args = [
        OsStr::new("-x"),
        OsStr::new("-k"),
        archive.as_os_str(),
        dest.as_os_str(),
    ];
    let (done, _) = tool(DITTO, &args, limit).await;
    if done.code == Some(0) {
        return Ok(());
    }
    Err(MoltError::Extract {
        file: file_name(archive),
        timed_out: done.timed_out,
        detail: if done.timed_out {
            "timed out".to_owned()
        } else {
            macos_stderr_reason(&done.err, "ditto").unwrap_or_else(|| exit_text("ditto", done.code))
        },
    })
}

/// A mount point, and the promise to detach what was attached for it. Dropped without
/// [`Mount::detach`] (the future was cancelled, or a panic), it does so on a thread.
#[derive(Debug)]
struct Mount {
    /// An empty private folder. Only an image is ever mounted here, read-only: nothing is
    /// written to it and nothing in it is started. `None` once detached.
    dir: Option<PathBuf>,
    image: PathBuf,
}

impl Mount {
    fn new(image: &Path) -> std::io::Result<Self> {
        let dir = tempfile::Builder::new().prefix("molt-dmg-").tempdir()?;
        Ok(Mount {
            // Resolved, as hdiutil reports it. Kept by hand: deleting recursively must never
            // reach into a mounted image.
            dir: Some(dir.keep().canonicalize()?),
            image: image.canonicalize()?,
        })
    }

    fn path(&self) -> &Path {
        self.dir
            .as_deref()
            .expect("mounted until detach consumes it")
    }

    /// Detach the image, mounted or not, leaving the folder.
    async fn release(&self) {
        let (_, info) = tool(HDIUTIL, &INFO.map(OsStr::new), SHORT).await;
        for device in ours(&info, &self.image, self.path()) {
            let args = ["detach", device.as_str(), "-force"].map(OsStr::new);
            tool(HDIUTIL, &args, SHORT).await;
        }
    }

    async fn detach(mut self) {
        self.release().await;
        if let Some(dir) = self.dir.take() {
            // Only ever removes an empty folder. If the image is still there this fails and
            // leaves it alone.
            let _ = std::fs::remove_dir(dir);
        }
    }
}

impl Drop for Mount {
    fn drop(&mut self) {
        let Some(dir) = self.dir.take() else { return };
        let image = std::mem::take(&mut self.image);
        std::thread::spawn(move || {
            let hdiutil = |args: &[&str]| {
                std::process::Command::new(HDIUTIL)
                    .args(args)
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
            };
            if let Ok(info) = hdiutil(&INFO) {
                for device in ours(&info.stdout, &image, &dir) {
                    let _ = hdiutil(&["detach", &device, "-force"]);
                }
            }
            let _ = std::fs::remove_dir(dir);
        });
    }
}

const INFO: [&str; 2] = ["info", "-plist"];

/// The whole-disk devices in `hdiutil info -plist` that were attached for `mount`: those of
/// `image` mounted there, or mounted nowhere.
///
/// Measured: an attach that fails at the mounting step leaves its device behind, with no
/// mount point to detach by, and every later attach of that image then fails as well. A copy
/// of the image the user has open is mounted somewhere else, and is never touched.
pub(super) fn ours(info: &[u8], image: &Path, mount: &Path) -> Vec<String> {
    let Ok(info) = plist::Value::from_reader(std::io::Cursor::new(info)) else {
        return Vec::new();
    };
    let text = |v: &plist::Value, key: &str| {
        v.as_dictionary()
            .and_then(|d| d.get(key))
            .and_then(plist::Value::as_string)
            .map(str::to_owned)
    };
    let list = |v: &plist::Value, key: &str| {
        v.as_dictionary()
            .and_then(|d| d.get(key))
            .and_then(plist::Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let same = |path: &str| {
        let path = Path::new(path);
        path == image || path.canonicalize().is_ok_and(|p| p == image)
    };
    list(&info, "images")
        .iter()
        .filter(|i| text(i, "image-path").is_some_and(|p| same(&p)))
        .filter_map(|i| {
            let entities = list(i, "system-entities");
            let elsewhere = entities
                .iter()
                .filter_map(|e| text(e, "mount-point"))
                .any(|at| Path::new(&at) != mount);
            if elsewhere {
                return None;
            }
            // `/dev/disk4` before its slices, `/dev/disk4s1`.
            entities
                .iter()
                .filter_map(|e| text(e, "dev-entry"))
                .min_by_key(String::len)
        })
        .collect()
}

async fn extract_dmg(image: &Path, dest: &Path, limit: Duration) -> Result<(), MoltError> {
    let (mount, attached) = attach(image, limit)
        .await
        .map_err(|e| MoltError::DiskImage {
            step: DiskImageStep::Mount,
            file: file_name(image),
            timed_out: false,
            reason: e.to_string(),
        })?;
    let result = copy_out(image, &attached, mount.path(), dest, limit).await;
    // Also after a failed attach: one that timed out may have mounted the image anyway.
    mount.detach().await;
    result
}

/// `hdiutil attach`, on a task of its own.
///
/// Measured: killing hdiutil part-way leaves the image attached with nothing mounted, where
/// no detach by mount point can find it. So a caller that goes away doesn't stop the attach;
/// the task finishes it, and the [`Mount`] nobody took is dropped, which detaches it.
async fn attach(image: &Path, limit: Duration) -> std::io::Result<(Mount, ToolResult)> {
    let mount = Mount::new(image)?;
    let image = image.to_path_buf();
    tokio::spawn(async move {
        // stdin is closed, so a licence prompt reads end-of-file and hdiutil declines. Molt
        // never agrees to a licence for the user.
        let args = [
            OsStr::new("attach"),
            image.as_os_str(),
            OsStr::new("-nobrowse"),
            OsStr::new("-noautoopen"),
            OsStr::new("-readonly"),
            OsStr::new("-mountpoint"),
            mount.path().as_os_str(),
        ];
        let (mut done, _) = tool(HDIUTIL, &args, limit).await;
        for _ in 0..ATTACH_RETRIES {
            if done.code == Some(0) || !done.err.contains(TRANSIENT) {
                break;
            }
            mount.release().await;
            tokio::time::sleep(ATTACH_WAIT).await;
            (done, _) = tool(HDIUTIL, &args, limit).await;
        }
        (mount, done)
    })
    .await
    .map_err(std::io::Error::other)
}

async fn copy_out(
    image: &Path,
    attach: &ToolResult,
    mount: &Path,
    dest: &Path,
    limit: Duration,
) -> Result<(), MoltError> {
    let failed = |step, timed_out, reason: String| MoltError::DiskImage {
        step,
        file: file_name(image),
        timed_out,
        reason,
    };
    if attach.code != Some(0) {
        let licence = !attach.timed_out && has_licence(image).await;
        return Err(match macos_mount_failure(attach, licence) {
            MountFailure::TimedOut => failed(DiskImageStep::Mount, true, "timed out".to_owned()),
            MountFailure::LicenceAgreement => MoltError::InstallerNeedsWindow {
                why: WindowReason::LicenceAgreement,
                file: image.to_string_lossy().into_owned(),
            },
            MountFailure::Hdiutil(reason) => failed(DiskImageStep::Mount, false, reason),
            MountFailure::ExitCode(code) => {
                failed(DiskImageStep::Mount, false, exit_text("hdiutil", code))
            }
        });
    }
    let items = payload(mount)
        .map_err(|e| failed(DiskImageStep::Copy, false, format!("couldn't read it: {e}")))?;
    if items.is_empty() {
        return Err(failed(
            DiskImageStep::Copy,
            false,
            "it holds nothing to install".to_owned(),
        ));
    }
    if items.iter().all(|i| {
        i.file_name()
            .is_some_and(|n| has_extension(n, &["pkg", "mpkg"]))
    }) {
        return Err(MoltError::DmgContainsPkg);
    }
    for item in &items {
        let target = dest.join(item.file_name().expect("a directory entry has a name"));
        // ditto says nothing when it works; only the exit code tells.
        let (copy, _) = tool(DITTO, &[item.as_os_str(), target.as_os_str()], limit).await;
        if copy.code != Some(0) {
            let reason = if copy.timed_out {
                "timed out".to_owned()
            } else {
                macos_stderr_reason(&copy.err, "ditto")
                    .unwrap_or_else(|| exit_text("ditto", copy.code))
            };
            return Err(failed(DiskImageStep::Copy, copy.timed_out, reason));
        }
    }
    Ok(())
}

/// What an image holds besides decoration: not dotfiles, not `Applications`, and no symlink
/// (D8-F25). The drag-and-drop shortcut is a symlink under whatever name the vendor gave it,
/// and `ditto` would copy the folder it points at: all of `/Applications`.
fn payload(mount: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut items = Vec::new();
    for entry in std::fs::read_dir(mount)? {
        let entry = entry?;
        let name = entry.file_name();
        if name.as_encoded_bytes().starts_with(b".")
            || name == "Applications"
            || entry.file_type()?.is_symlink()
        {
            continue;
        }
        items.push(entry.path());
    }
    items.sort();
    Ok(items)
}

/// Does the image carry a licence agreement? Read from its own resources, only after a mount
/// failed. "Can't tell" is `false`: hdiutil's own words are then shown instead.
async fn has_licence(image: &Path) -> bool {
    let args = [
        OsStr::new("udifderez"),
        OsStr::new("-xml"),
        image.as_os_str(),
    ];
    let (done, out) = tool(HDIUTIL, &args, SHORT).await;
    done.code == Some(0) && names_a_licence(&String::from_utf8_lossy(&out))
}

/// `LPic` names the languages, `STR#` the buttons, `TEXT` the agreement.
fn names_a_licence(resources: &str) -> bool {
    ["LPic", "STR#", "TEXT"]
        .iter()
        .any(|kind| resources.contains(&format!("<key>{kind}</key>")))
}

/// `codesign --verify --strict` on each `.app` directly in `dir`.
///
/// Only codesign's own verdict (exit 1 or 3) is `Invalid`. When there is none (it timed out,
/// was killed or couldn't start) the answer is `NoBundle`, "nothing was checked": before a
/// swap that skips the comparison, and after one it leaves the new version in place. An
/// `Err`, or a guess of `Invalid`, would roll back a good update every time.
pub(super) async fn verify(dir: &Path, limit: Duration) -> BundleCheck {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return BundleCheck::NoBundle;
    };
    let mut apps: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| has_extension(&e.file_name(), &["app"]))
        .map(|e| e.path())
        .collect();
    apps.sort();
    if apps.is_empty() {
        return BundleCheck::NoBundle;
    }
    for app in &apps {
        let args = [
            OsStr::new("--verify"),
            OsStr::new("--strict"),
            app.as_os_str(),
        ];
        let (done, _) = tool(CODESIGN, &args, limit).await;
        match done.code {
            Some(0) => {}
            Some(1 | 3) => {
                return BundleCheck::Invalid {
                    app: file_name(app),
                    reason: codesign_reason(&done.err, app)
                        .unwrap_or_else(|| exit_text("codesign", done.code)),
                };
            }
            _ => return BundleCheck::NoBundle,
        }
    }
    BundleCheck::Valid
}

/// `<path>: a sealed resource is missing or invalid`, without the path. The first line is
/// the verdict; what follows is detail ("In architecture: arm64").
fn codesign_reason(err: &str, app: &Path) -> Option<String> {
    let first = err.lines().map(str::trim).find(|l| !l.is_empty())?;
    let prefix = format!("{}: ", app.display());
    Some(first.strip_prefix(&prefix).unwrap_or(first).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_is_codesigns_verdict_without_the_path() {
        let app = Path::new("/apps/Uns.app");
        assert_eq!(
            codesign_reason(
                "/apps/Uns.app: code object is not signed at all\nIn architecture: arm64\n",
                app
            )
            .as_deref(),
            Some("code object is not signed at all")
        );
        assert_eq!(codesign_reason("\n", app), None);
    }

    #[test]
    fn only_devices_attached_for_this_mount_are_ours() {
        let image = |path: &str, disk: &str, at: Option<&str>| {
            let at = at.map_or(String::new(), |a| {
                format!("<key>mount-point</key><string>{a}</string>")
            });
            format!(
                "<dict><key>image-path</key><string>{path}</string>\
                 <key>system-entities</key><array>\
                 <dict><key>dev-entry</key><string>{disk}s1</string>{at}</dict>\
                 <dict><key>dev-entry</key><string>{disk}</string></dict></array></dict>"
            )
        };
        let info = format!(
            "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>images</key><array>\
             {}{}{}{}</array></dict></plist>",
            image("/x/a.dmg", "/dev/disk4", Some("/mnt/ours")),
            image("/x/a.dmg", "/dev/disk5", None),
            image("/x/a.dmg", "/dev/disk6", Some("/Volumes/A")),
            image("/x/b.dmg", "/dev/disk7", None),
        );
        assert_eq!(
            ours(
                info.as_bytes(),
                Path::new("/x/a.dmg"),
                Path::new("/mnt/ours")
            ),
            ["/dev/disk4", "/dev/disk5"]
        );
        assert!(ours(b"", Path::new("/x/a.dmg"), Path::new("/mnt")).is_empty());
    }

    #[test]
    fn a_licence_is_read_from_the_image_resources() {
        assert!(names_a_licence("<dict><key>LPic</key><array/></dict>"));
        assert!(names_a_licence("<key>STR#</key>"));
        assert!(!names_a_licence("<key>plst</key><key>blkx</key>"));
        assert!(!names_a_licence(""));
    }
}
