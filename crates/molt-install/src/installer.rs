//! Installer technology from a file's bytes, and what a silent install's result means.
//!
//! git-updater `detectInstallerKind` and `installInstaller`. The argv for each kind is
//! `molt_core::assets::installer_command`; nothing here builds a shell string.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;

use molt_core::MoltError;
use molt_core::assets::installer_command;
use molt_core::config::InstallerKind;
use molt_core::error::{InstallerExit, WindowReason};
use molt_core::host::Os;
use molt_platform::{Platform, ProcessExit};

const OLE_HEADER: [u8; 4] = [0xd0, 0xcf, 0x11, 0xe0];
const RPM_LEAD: [u8; 4] = [0xed, 0xab, 0xee, 0xdb];
const INNO: &[u8] = b"Inno Setup";
const NULLSOFT: &[u8] = b"Nullsoft";

fn has_extension(name: &str, ext: &str) -> bool {
    let (name, ext) = (name.as_bytes(), ext.as_bytes());
    name.len() >= ext.len() && name[name.len() - ext.len()..].eq_ignore_ascii_case(ext)
}

/// The kind a header alone settles, in git-updater's order: OLE compound (MSI), `xar!`
/// (pkg), `!<arch>` (deb), the RPM lead. The length conditions are git-updater's: the OLE
/// header needs more than 8 bytes and the RPM lead more than 4.
fn from_header(head: &[u8], total_len: u64) -> Option<InstallerKind> {
    if total_len > 8 && head.starts_with(&OLE_HEADER) {
        Some(InstallerKind::Msi)
    } else if head.starts_with(b"xar!") {
        Some(InstallerKind::Pkg)
    } else if head.starts_with(b"!<arch>") {
        Some(InstallerKind::Deb)
    } else if total_len > 4 && head.starts_with(&RPM_LEAD) {
        Some(InstallerKind::Rpm)
    } else {
        None
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    let Some((&first, rest)) = needle.split_first() else {
        return true;
    };
    let mut from = 0;
    while let Some(i) = haystack[from..].iter().position(|&b| b == first) {
        let start = from + i + 1;
        if haystack[start..].starts_with(rest) {
            return true;
        }
        from = start;
    }
    false
}

/// An installer's technology from its name and bytes. `None` means unidentifiable: the
/// caller opens the installer's own window and never guesses silent switches.
///
/// An `.msi` name wins without reading anything. Then the header magic; then a search of
/// the whole file for `Inno Setup` (inno), then `Nullsoft` (nsis), both case-sensitive, so
/// a file naming both is inno.
pub fn sniff(file_name: &str, bytes: &[u8]) -> Option<InstallerKind> {
    if has_extension(file_name, ".msi") {
        return Some(InstallerKind::Msi);
    }
    if let Some(kind) = from_header(bytes, bytes.len() as u64) {
        return Some(kind);
    }
    if contains(bytes, INNO) {
        Some(InstallerKind::Inno)
    } else if contains(bytes, NULLSOFT) {
        Some(InstallerKind::Nsis)
    } else {
        None
    }
}

/// [`sniff`] for a file on disk, reading it in chunks instead of holding a few hundred
/// megabytes in memory. A file that can't be read is `None` (after the `.msi` name check),
/// as in git-updater.
pub fn sniff_file(path: &Path) -> Option<InstallerKind> {
    let name = path.file_name()?.to_string_lossy();
    if has_extension(&name, ".msi") {
        return Some(InstallerKind::Msi);
    }
    scan(File::open(path).ok()?).ok().flatten()
}

fn scan(mut file: File) -> io::Result<Option<InstallerKind>> {
    let total = file.metadata()?.len();
    let mut chunk = vec![0u8; 1 << 20];
    let mut carry = 0; // bytes kept from the previous chunk, so a marker can span two reads
    let mut first = true;
    let mut nullsoft = false;
    loop {
        let n = fill(&mut file, &mut chunk[carry..])?;
        if n == 0 {
            break;
        }
        let window = &chunk[..carry + n];
        if first {
            first = false;
            if let Some(kind) = from_header(window, total) {
                return Ok(Some(kind));
            }
        }
        if contains(window, INNO) {
            return Ok(Some(InstallerKind::Inno));
        }
        nullsoft |= contains(window, NULLSOFT);
        carry = (INNO.len() - 1).min(window.len());
        let keep = window.len() - carry;
        chunk.copy_within(keep..keep + carry, 0);
    }
    Ok(nullsoft.then_some(InstallerKind::Nsis))
}

/// Read until `buf` is full or the file ends.
fn fill(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    Ok(filled)
}

/// Run a silent install and map the result (git-updater `installInstaller`).
pub async fn install_silent<P: Platform>(
    platform: &P,
    file: &Path,
    kind: InstallerKind,
    override_args: &[String],
    timeout: Duration,
) -> Result<(), MoltError> {
    let command = installer_command(kind, &file.to_string_lossy(), override_args);
    let exit = platform.run(&command, timeout).await?;
    silent_install_result(platform.host().os, file, timeout, &exit)
}

/// What a finished silent install means on `os`.
///
/// Windows: 0 and 3010 (reboot required) are success; 1603 is a silent machine-install
/// without administrator rights, so it needs the installer's own window; 1602, 1618, 1619
/// and 1620 have their own message; any other code is a plain failure. Elsewhere (macOS
/// `installer`, Linux `dpkg`/`rpm`) an unelevated run fails with a plain non-zero exit and no
/// distinguishing code, so every non-zero exit asks for the installer's window. A refused
/// spawn (`requireAdministrator` from a non-elevated parent) asks for it on every OS.
pub fn silent_install_result(
    os: Os,
    file: &Path,
    timeout: Duration,
    exit: &ProcessExit,
) -> Result<(), MoltError> {
    let needs_window = || MoltError::InstallerNeedsWindow {
        why: WindowReason::NeedsElevation,
        file: file.display().to_string(),
    };
    if exit.needs_elevation {
        return Err(needs_window());
    }
    if exit.timed_out {
        // git-updater lets the spawn error through raw; this names it.
        return Err(MoltError::InstallerFailed {
            exit_code: None,
            exit: InstallerExit::Other,
            message: format!(
                "the installer didn't finish within {} seconds",
                timeout.as_secs()
            ),
        });
    }
    if exit.code == Some(0) {
        return Ok(());
    }
    if os != Os::Windows {
        return Err(needs_window());
    }
    let (kind, message) = match exit.code {
        Some(3010) => return Ok(()),
        Some(1603) => return Err(needs_window()),
        Some(1602) => (InstallerExit::Cancelled, "installer was cancelled"),
        Some(1618) => (
            InstallerExit::AnotherRunning,
            "another installer is already running; wait for it to finish, then Retry",
        ),
        Some(1619) => (
            InstallerExit::CantOpen,
            "installer package could not be opened",
        ),
        Some(1620) => (InstallerExit::Invalid, "installer package is invalid"),
        Some(_) => (
            InstallerExit::Other,
            "if the app is open, close it and Retry",
        ),
        None => (
            InstallerExit::Other,
            "the installer ended without an exit code",
        ),
    };
    Err(MoltError::InstallerFailed {
        exit_code: exit.code,
        exit: kind,
        message: message.to_owned(),
    })
}
