//! The per-platform release-asset tables (git-updater `src/platform/assets.js`).
//!
//! Pure data and pure functions, one [`Table`] per OS, so asset selection for every
//! platform can run from any host. The tables' regular expressions are written
//! ASCII-case-insensitively: JavaScript's `i` flag without `u` never folds a non-ASCII
//! character to ASCII, which is exactly `(?i-u)`.
//!
//! Scores are `f64` because the distro-release preference is fractional
//! ([`linux_release_score`]); the other components are small integers, summed in the
//! same order as git-updater so ties are exactly the same ties.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::host::{Arch, Flavor, Os, OsRelease};
use crate::ids::AppType;

fn ci(pattern: &str) -> Regex {
    Regex::new(&format!("(?i-u){pattern}")).expect("table regex")
}

/// "setup", "install(er)", "_inst", "-inst": a system installer, not a standalone build.
/// Shared by every platform (`SETUP_TOKEN`).
pub fn is_setup_token(name: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| ci(r"(setup|install(er)?|_inst|-inst)"));
    RE.is_match(name)
}

/// Which architecture words a file name carries (`archTokens`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArchTokens {
    pub is_x64: bool,
    pub is_arm: bool,
    pub is_x86: bool,
    pub is_universal: bool,
}

/// One platform's table.
#[derive(Debug)]
pub struct Table {
    os: Os,
    label: &'static str,
    reject: Regex,
}

fn ends_with_ci(name: &str, suffix: &str) -> bool {
    let (n, s) = (name.as_bytes(), suffix.as_bytes());
    n.len() >= s.len() && n[n.len() - s.len()..].eq_ignore_ascii_case(s)
}

fn contains_ci(name: &str, word: &str) -> bool {
    let (n, w) = (name.as_bytes(), word.as_bytes());
    n.windows(w.len()).any(|win| win.eq_ignore_ascii_case(w))
}

/// The table for an OS. (git-updater also falls back to the Linux table for an unknown
/// platform such as FreeBSD or AIX; Molt's [`Os`] has only the three it supports.)
pub fn table(os: Os) -> &'static Table {
    static WIN: LazyLock<Table> = LazyLock::new(|| Table {
        os: Os::Windows,
        label: "Windows",
        reject: ci(
            r"\.(deb|rpm|dmg|pkg|appimage|apk|snap|flatpak|tar\.gz|tgz|tar\.xz|tar\.bz2)$|(?:^|[-_.])(linux|darwin|mac(?:os)?|osx|x11|android|freebsd|source)(?:[-_.0-9]|$)",
        ),
    });
    static MAC: LazyLock<Table> = LazyLock::new(|| Table {
        os: Os::Macos,
        label: "macOS",
        reject: ci(
            r"\.(exe|msi|deb|rpm|appimage|apk|snap|flatpak)$|(?:^|[-_.])(win(?:dows|32|64)?|linux|x11|android|freebsd|source)(?:[-_.0-9]|$)",
        ),
    });
    static LINUX: LazyLock<Table> = LazyLock::new(|| Table {
        os: Os::Linux,
        label: "Linux",
        // `sources?` is plural in the wild (OBS ships "...-Sources.tar.gz"); the debug-symbol
        // artifacts (.ddeb, -dbsym, -dSYMs, -PDBs, -debuginfo) are never the build.
        reject: ci(
            r"\.(exe|msi|dmg|pkg|apk|ddeb)$|(?:^|[-_.])(win(?:dows|32|64)?|darwin|mac(?:os)?|osx|android|freebsd|sources?|dbsym|dsyms|pdbs|debuginfo)(?:[-_.0-9]|$)",
        ),
    });
    match os {
        Os::Windows => &WIN,
        Os::Macos => &MAC,
        Os::Linux => &LINUX,
    }
}

impl Table {
    pub fn os(&self) -> Os {
        self.os
    }

    /// The name used in messages ("no Windows portable asset in release").
    pub fn label(&self) -> &'static str {
        self.label
    }

    /// `table.reject`: built for another platform, or source/debug.
    pub fn rejects(&self, name: &str) -> bool {
        self.reject.is_match(name)
    }

    /// `table.ext.portable`.
    pub fn portable_ext(&self, name: &str) -> bool {
        match self.os {
            Os::Windows => {
                static RE: LazyLock<Regex> = LazyLock::new(|| ci(r"\.(zip|7z|exe)$"));
                RE.is_match(name)
            }
            Os::Macos => {
                static RE: LazyLock<Regex> = LazyLock::new(|| ci(r"\.(dmg|zip)$"));
                RE.is_match(name)
            }
            Os::Linux => {
                // `/(?:\.appimage|\.tgz|\.tar\.(?:gz|xz|bz2))$|^(?=.*(?:linux|gnu|x11)).*\.zip$/i`.
                // A .zip counts only when something in the name says Linux. The second
                // alternative's `.` never crosses a line terminator, so a name containing
                // one cannot match it.
                static RE: LazyLock<Regex> =
                    LazyLock::new(|| ci(r"(?:\.appimage|\.tgz|\.tar\.(?:gz|xz|bz2))$"));
                RE.is_match(name)
                    || (ends_with_ci(name, ".zip")
                        && !name.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
                        && ["linux", "gnu", "x11"].iter().any(|w| contains_ci(name, w)))
            }
        }
    }

    /// `table.ext.installer`.
    pub fn installer_ext(&self, name: &str) -> bool {
        match self.os {
            Os::Windows => {
                static RE: LazyLock<Regex> = LazyLock::new(|| ci(r"\.(exe|msi)$"));
                RE.is_match(name)
            }
            Os::Macos => ends_with_ci(name, ".pkg"),
            Os::Linux => {
                static RE: LazyLock<Regex> = LazyLock::new(|| ci(r"\.(deb|rpm)$"));
                RE.is_match(name)
            }
        }
    }

    /// `table.osBonus`: reward for naming this platform explicitly.
    pub fn os_bonus(&self, name: &str) -> i32 {
        let hit = match self.os {
            Os::Windows => {
                static RE: LazyLock<Regex> = LazyLock::new(|| ci(r"win(dows|64|32)?"));
                RE.is_match(name)
            }
            // A .dmg or .pkg is itself a macOS marker, like the word "macos".
            Os::Macos => {
                static RE: LazyLock<Regex> =
                    LazyLock::new(|| ci(r"(mac(os)?|darwin|osx|apple|universal)|\.(dmg|pkg)$"));
                RE.is_match(name)
            }
            // x11 is a Linux marker in the wild; .AppImage/.deb/.rpm are markers too.
            Os::Linux => {
                static RE: LazyLock<Regex> =
                    LazyLock::new(|| ci(r"(linux|gnu|x11)|\.(appimage|deb|rpm)$"));
                RE.is_match(name)
            }
        };
        if hit { 4 } else { 0 }
    }

    /// `table.archTokens`.
    pub fn arch_tokens(&self, name: &str) -> ArchTokens {
        match self.os {
            Os::Windows => {
                static X64: LazyLock<Regex> = LazyLock::new(|| ci(r"(x64|amd64|x86[_-]?64|win64)"));
                static ARM: LazyLock<Regex> = LazyLock::new(|| ci(r"(arm64|aarch64|arm)"));
                static X86: LazyLock<Regex> = LazyLock::new(|| ci(r"(x86|ia32|win32|32-?bit)"));
                let is_x64 = X64.is_match(name);
                ArchTokens {
                    is_x64,
                    is_arm: ARM.is_match(name),
                    is_x86: X86.is_match(name) && !is_x64,
                    is_universal: false,
                }
            }
            Os::Macos => {
                static X64: LazyLock<Regex> = LazyLock::new(|| ci(r"(x64|amd64|x86[_-]?64|intel)"));
                static ARM: LazyLock<Regex> =
                    LazyLock::new(|| ci(r"(arm64|aarch64|apple[-_]?silicon|m1|m2|m3)"));
                static UNI: LazyLock<Regex> = LazyLock::new(|| ci(r"universal"));
                ArchTokens {
                    is_x64: X64.is_match(name),
                    is_arm: ARM.is_match(name),
                    // 32-bit macOS has not existed since 10.15.
                    is_x86: false,
                    is_universal: UNI.is_match(name),
                }
            }
            Os::Linux => {
                static X64: LazyLock<Regex> = LazyLock::new(|| ci(r"(x86[_-]?64|amd64|x64)"));
                static ARM: LazyLock<Regex> = LazyLock::new(|| ci(r"(arm64|aarch64|armv7|armhf)"));
                static X86: LazyLock<Regex> = LazyLock::new(|| ci(r"(i[3-6]86|ia32|32-?bit)"));
                let is_x64 = X64.is_match(name);
                ArchTokens {
                    is_x64,
                    is_arm: ARM.is_match(name),
                    is_x86: X86.is_match(name) && !is_x64,
                    is_universal: false,
                }
            }
        }
    }

    /// `table.archScore`: how well the tokens match the running machine.
    pub fn arch_score(&self, t: ArchTokens, arch: Arch) -> i32 {
        let ArchTokens {
            is_x64,
            is_arm,
            is_x86,
            is_universal,
        } = t;
        match self.os {
            Os::Windows => match arch {
                Arch::Arm64 => {
                    if is_arm {
                        3
                    } else if is_x64 || is_x86 {
                        // x64 (and x86) run on arm64 Windows via emulation: mild penalty.
                        -1
                    } else {
                        0
                    }
                }
                Arch::X86 => {
                    if is_x86 {
                        3
                    } else if is_x64 || is_arm {
                        -6
                    } else {
                        0
                    }
                }
                Arch::X64 => {
                    if is_x64 {
                        3
                    } else if is_arm {
                        -6
                    } else if is_x86 {
                        1
                    } else {
                        0
                    }
                }
            },
            Os::Macos => {
                // A universal binary runs natively everywhere, but a build for THIS
                // architecture still wins when one exists.
                if is_universal {
                    return 2;
                }
                if arch == Arch::Arm64 {
                    if is_arm {
                        3
                    } else if is_x64 {
                        -1 // Rosetta 2
                    } else {
                        0
                    }
                } else if is_x64 {
                    // Anything else is treated as x64 (JS: "x64 (default)").
                    3
                } else if is_arm {
                    -6 // x64 Macs cannot run arm64 code
                } else {
                    0
                }
            }
            Os::Linux => match arch {
                Arch::Arm64 => {
                    if is_arm {
                        3
                    } else if is_x64 || is_x86 {
                        -6 // no transparent emulation on Linux
                    } else {
                        0
                    }
                }
                Arch::X86 => {
                    if is_x86 {
                        3
                    } else if is_x64 || is_arm {
                        -6
                    } else {
                        0
                    }
                }
                Arch::X64 => {
                    if is_x64 {
                        3
                    } else if is_arm || is_x86 {
                        -6
                    } else {
                        0
                    }
                }
            },
        }
    }

    /// `table.typeScore`: portable-vs-installer disambiguation and format preference.
    pub fn type_score(&self, name: &str, app_type: AppType, flavor: Option<Flavor>) -> i32 {
        match self.os {
            Os::Windows => windows_type_score(name, app_type, flavor),
            Os::Macos => mac_type_score(name, app_type),
            Os::Linux => linux_type_score(name, app_type, flavor),
        }
    }

    /// `table.releaseScore` when the table has one: the distro-release preference, Linux
    /// only. Zero everywhere else.
    pub fn release_score(&self, name: &str, host: Option<&OsRelease>) -> f64 {
        match self.os {
            Os::Linux => linux_release_score(name, host),
            _ => 0.0,
        }
    }
}

fn windows_type_score(name: &str, app_type: AppType, flavor: Option<Flavor>) -> i32 {
    static PORTABLE: LazyLock<Regex> = LazyLock::new(|| ci("portable"));
    static NSIS: LazyLock<Regex> = LazyLock::new(|| ci("nsis"));
    static ZIP: LazyLock<Regex> = LazyLock::new(|| ci(r"\.zip$"));
    static SEVEN: LazyLock<Regex> = LazyLock::new(|| ci(r"\.7z$"));
    static MSI: LazyLock<Regex> = LazyLock::new(|| ci(r"\.msi$"));
    static EXE: LazyLock<Regex> = LazyLock::new(|| ci(r"\.exe$"));
    let mut s = 0;
    if app_type == AppType::Portable {
        // Portable vs installer both can be .exe, so disambiguate by name tokens.
        if PORTABLE.is_match(name) {
            s += 3;
        }
        if is_setup_token(name) {
            s -= 5; // a setup.exe is NOT the portable build
        }
        // electron-builder's "*.nsis.7z" is the installer's own update payload.
        if NSIS.is_match(name) {
            s -= 5;
        }
        if ZIP.is_match(name) {
            s += 2; // archives extract cleanly; a bare .exe is placed as-is
        } else if SEVEN.is_match(name) {
            s += 1;
        }
        return s;
    }
    if is_setup_token(name) {
        s += 2;
    }
    if PORTABLE.is_match(name) {
        s -= 5; // a portable.exe is NOT the installer
    }
    if flavor == Some(Flavor::Exe) {
        // Already EXE-installed: an MSI would install side-by-side, not upgrade.
        if MSI.is_match(name) {
            s -= 6;
        } else if EXE.is_match(name) {
            s += 2;
        }
    } else if MSI.is_match(name) {
        // MSI-installed or fresh install: prefer .msi (silent via msiexec, upgrades in place).
        s += 2;
    } else if EXE.is_match(name) {
        s += 1;
    }
    s
}

fn mac_type_score(name: &str, app_type: AppType) -> i32 {
    let mut s = 0;
    if app_type == AppType::Portable {
        // A .dmg is the canonical macOS delivery; a .zip is usually the auto-update payload.
        if ends_with_ci(name, ".dmg") {
            s += 2;
        } else if ends_with_ci(name, ".zip") {
            s += 1;
        }
        if is_setup_token(name) {
            s -= 5;
        }
        return s;
    }
    if is_setup_token(name) {
        s += 2;
    }
    s
}

fn linux_type_score(name: &str, app_type: AppType, flavor: Option<Flavor>) -> i32 {
    static TAR: LazyLock<Regex> = LazyLock::new(|| ci(r"\.tar\.(gz|xz|bz2)$|\.tgz$"));
    let mut s = 0;
    if app_type == AppType::Portable {
        // A tarball is preferred over an AppImage: the AppImage runtime needs libfuse2,
        // which Ubuntu no longer ships by default. An AppImage still wins when it is the
        // ONLY portable asset.
        if TAR.is_match(name) {
            s += 3;
        } else if ends_with_ci(name, ".appimage") {
            s += 2;
        } else if ends_with_ci(name, ".zip") {
            s += 1;
        }
        if is_setup_token(name) {
            s -= 5;
        }
        return s;
    }
    // Never cross package formats: a .deb beside an .rpm install is a duplicate.
    match flavor {
        Some(Flavor::Deb) => s += if ends_with_ci(name, ".deb") { 2 } else { -6 },
        Some(Flavor::Rpm) => s += if ends_with_ci(name, ".rpm") { 2 } else { -6 },
        _ if ends_with_ci(name, ".deb") => s += 1, // fresh install: .deb is the more common ship
        _ => {}
    }
    s
}

// ---------------------------------------------------------------------------------------
// Distro-release preference (Linux only)
// ---------------------------------------------------------------------------------------

/// `[major, minor]` from a release token in the file name, or `None` when the name says
/// nothing about this distro ("Ubuntu-24.04", "ubuntu_24.04", "ubuntu2404", "ubuntu-24",
/// "opensuse-15.6"). The minor is one or two digits and kept as its own integer: 15.6 and
/// 15.06 are the same release.
///
/// Case is folded like JavaScript's `/i` without the `u` flag: ASCII letters fold with each
/// other and a non-ASCII letter never folds to an ASCII one, so `(?i-u)`, not `(?i)`
/// (D8-K3). Otherwise the Kelvin sign (U+212A) would read as the `k` of `kali`.
fn release_tokens(name: &str, id: &str) -> Option<[f64; 2]> {
    let re = Regex::new(&format!(
        "(?i-u)(?:^|[-_.]){}[-_.]?([0-9]{{2}})(?:\\.?([0-9]{{1,2}}))?(?:[-_.]|$)",
        regex::escape(id)
    ))
    .ok()?;
    let m = re.captures(name)?;
    let major = m[1].parse::<f64>().ok()?;
    let minor = m.get(2).map_or(0.0, |g| g.as_str().parse().unwrap_or(0.0));
    Some([major, minor])
}

/// `linuxReleaseScore(name, host)`. `host` is the running distro from `/etc/os-release`, or
/// `None` when unknown or not Linux; it, or an empty id or version, always scores 0.
///
/// A package for the host's own release scores 6; an older one scores up to 3, the closest
/// highest (glibc is backward compatible); a newer one scores -4. A name that does not
/// mention the host distro scores 0, so projects that ship one package for all of Linux
/// are unaffected.
pub fn linux_release_score(name: &str, host: Option<&OsRelease>) -> f64 {
    let Some(host) = host else { return 0.0 };
    if host.id.is_empty() || host.version_id.is_empty() {
        return 0.0;
    }
    // `/^(\d+)(?:\.(\d+))?/` on the version id.
    let v = host.version_id.as_str();
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let major_len = digits(v);
    let Some(got) = release_tokens(name, &host.id) else {
        return 0.0;
    };
    if major_len == 0 {
        return 0.0;
    }
    let mut want = [v[..major_len].parse::<f64>().unwrap_or(f64::NAN), 0.0];
    let rest = &v[major_len..];
    if let Some(after) = rest.strip_prefix('.') {
        let n = digits(after);
        if n > 0 {
            want[1] = after[..n].parse().unwrap_or(f64::NAN);
        }
    }
    // Distance in releases, a minor bump counting as a fraction of a major one.
    let delta = got[0] - want[0] + (got[1] - want[1]) / 100.0;
    if got[0] == want[0] && got[1] == want[1] {
        return 6.0; // exact release match wins outright
    }
    if delta < 0.0 {
        return 3.0 - f64::min(2.0, -delta / 2.0); // older: usable, closest wins
    }
    -4.0 // newer than the host: built against libraries this machine does not have
}

// ---------------------------------------------------------------------------------------
// macOS companion zips
// ---------------------------------------------------------------------------------------

/// A `.zip` sitting beside a `.dmg` of the SAME name (case-insensitively) is the macOS
/// build: electron-builder emits `Foo-arm64.dmg` and `Foo-arm64.zip`, and the zip names no
/// platform. The file name alone cannot settle it; the release can, which is why this is a
/// rule about the pair and not a reject pattern. Applied off macOS only.
pub fn mac_companion_zips<'a>(names: &[&'a str]) -> HashSet<&'a str> {
    let stem = |n: &str, ext: &str| n[..n.len() - ext.len()].to_lowercase();
    let stems: HashSet<String> = names
        .iter()
        .filter(|n| ends_with_ci(n, ".dmg"))
        .map(|n| stem(n, ".dmg"))
        .collect();
    names
        .iter()
        .copied()
        .filter(|n| ends_with_ci(n, ".zip") && stems.contains(&stem(n, ".zip")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R1 gate (D8-K3): the distro id folds case the JavaScript way. `Kali` matches
    /// `kali`, but the Kelvin sign (U+212A) is not a `k` and the long s (U+017F) is not an
    /// `s`, which Unicode `(?i)` would have accepted.
    #[test]
    fn release_tokens_fold_ascii_case_only() {
        assert_eq!(
            release_tokens("Kali-2024.1.zip", "kali"),
            Some([20.0, 24.0])
        );
        assert_eq!(release_tokens("KALI-24.04.deb", "kali"), Some([24.0, 4.0]));
        assert_eq!(release_tokens("\u{212a}ali-24.04.deb", "kali"), None);
        assert_eq!(release_tokens("kali-24.04.deb", "\u{212a}ali"), None);
        assert_eq!(release_tokens("\u{17f}use-15.6.rpm", "suse"), None);
        assert_eq!(
            release_tokens("opensuse-15.6.rpm", "opensuse"),
            Some([15.0, 6.0])
        );
    }

    #[test]
    fn table_regexes_compile() {
        for os in [Os::Windows, Os::Macos, Os::Linux] {
            let t = table(os);
            // Touch every lazily built regex.
            let _ = (
                t.rejects("a"),
                t.portable_ext("a"),
                t.installer_ext("a"),
                t.os_bonus("a"),
                t.arch_tokens("a"),
            );
            let _ = t.type_score("a", AppType::Portable, None);
            let _ = t.type_score("a", AppType::Installer, None);
        }
        assert!(is_setup_token("x-Setup.exe"));
    }
}
