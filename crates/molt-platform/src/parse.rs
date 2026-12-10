//! Pure parsers: OS tool output (or file contents) in, records out.
//!
//! No IO, so every platform's parsing is tested on every host against F1's fixtures. The
//! `impl Platform` for each OS only produces the input string. Bodies land in WP-S4.
//!
//! Windows reads the uninstall hives with `winreg` (PLAN §5.2), so its parser takes the
//! key's values; the `reg query` text parser is kept for git-updater's fixtures.

// Signatures are the O1 contract; bodies are `todo!()` until WP-S4.
// Remove this allow with the last `todo!()` in this module.
#![allow(unused_variables)]

use molt_core::host::OsRelease;
use molt_core::inventory::{InventoryRecord, ProcessRecord};

/// One uninstall-registry key's values (`DisplayName`, `DisplayVersion`,
/// `UninstallString`, `DisplayIcon`, `InstallLocation`, …), as read by `winreg`.
pub type RegistryValues = std::collections::BTreeMap<String, String>;

/// One uninstall key to a record, or `None` when it has no name/version (Windows).
/// Flavour is `msi` when MsiExec owns `UninstallString`, else `exe`.
pub fn windows_uninstall_entry(values: &RegistryValues) -> Option<InventoryRecord> {
    todo!("WP-S4: port platform/win.js record mapping")
}

/// `reg query <hive> /s` text (git-updater's input; kept for fixture parity).
pub fn windows_reg_query(stdout: &str) -> Vec<InventoryRecord> {
    todo!("WP-S4: port platform/win.js parseReg")
}

/// `tasklist /fo csv /nh`.
pub fn windows_tasklist(stdout: &str) -> Vec<ProcessRecord> {
    todo!("WP-S4: port platform/win.js")
}

/// `system_profiler SPApplicationsDataType -json`, limited to `dirs` (macOS Scan).
pub fn macos_system_profiler(stdout: &str, dirs: &[&str]) -> Vec<InventoryRecord> {
    todo!("WP-S4: port platform/mac.js parseSystemProfiler")
}

/// An `Info.plist` (XML form) to its short version string.
pub fn macos_info_plist_version(xml: &str) -> Option<String> {
    todo!("WP-S4: port platform/mac.js parseInfoPlistXml")
}

/// `ps -axo pid=,comm=` (macOS and Linux).
pub fn unix_ps(stdout: &str) -> Vec<ProcessRecord> {
    todo!("WP-S4: port platform/mac.js + linux.js parsePs")
}

/// `/var/lib/dpkg/status` contents (installed packages only).
pub fn linux_dpkg_status(text: &str) -> Vec<InventoryRecord> {
    todo!("WP-S4: dpkg status file (git-updater used dpkg-query output)")
}

/// `rpm -qa --qf '%{NAME}\t%{VERSION}\n'`.
pub fn linux_rpm(stdout: &str) -> Vec<InventoryRecord> {
    todo!("WP-S4: port platform/linux.js")
}

/// `flatpak list --app --columns=…`.
pub fn linux_flatpak(stdout: &str) -> Vec<InventoryRecord> {
    todo!("WP-S4: port platform/linux.js")
}

/// `snap list`.
pub fn linux_snap(stdout: &str) -> Vec<InventoryRecord> {
    todo!("WP-S4: port platform/linux.js")
}

/// `/etc/os-release` to `ID` + `VERSION_ID`; `None` if either is missing.
pub fn os_release(text: &str) -> Option<OsRelease> {
    todo!("WP-S4: port detect.osRelease parsing")
}
