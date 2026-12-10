//! The machine an asset is chosen for, as explicit data.
//!
//! git-updater passes `platform` ('win32' | 'darwin' | 'linux'), `arch` ('x64' | 'arm64' |
//! 'ia32'), `flavor` and `host` (`/etc/os-release`'s ID and VERSION_ID) into its pure
//! functions. Molt does the same with these types; the JS spellings are accepted as serde
//! aliases so F1's golden fixtures load unchanged.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    #[serde(alias = "win32")]
    Windows,
    #[serde(alias = "darwin")]
    Macos,
    Linux,
}

impl Os {
    /// The name git-updater shows in messages ("no Windows portable asset in release").
    pub const fn label(self) -> &'static str {
        match self {
            Os::Windows => "Windows",
            Os::Macos => "macOS",
            Os::Linux => "Linux",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arch {
    X64,
    Arm64,
    /// 32-bit x86. git-updater calls it `ia32` (Node's `process.arch`).
    #[serde(alias = "ia32")]
    X86,
}

/// The running Linux distro release, from `/etc/os-release`. Used to prefer a package
/// built for this release (OBS ships an Ubuntu 24.04 and a 26.04 .deb side by side).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OsRelease {
    pub id: String,
    pub version_id: String,
}

/// Everything about the host that asset selection depends on. Built once by
/// `molt-platform`, then passed by value into pure functions and fixtures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostInfo {
    pub os: Os,
    pub arch: Arch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_release: Option<OsRelease>,
}

/// How an app is ALREADY installed, from the inventory. Installer updates prefer the same
/// flavour so an MSI install never gets an EXE beside it, or a deb an rpm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Flavor {
    Msi,
    Exe,
    Deb,
    Rpm,
    Flatpak,
    Snap,
    /// A macOS `.app` bundle.
    App,
}
