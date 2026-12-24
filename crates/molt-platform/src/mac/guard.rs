//! What Molt is willing to start on macOS, as pure rules plus one path check (D8-F22).

use std::path::{Path, PathBuf};

use molt_core::assets::InstallerCommand;

/// The program for an [`InstallerCommand`]. Apple's `installer` is the only thing Molt runs
/// silently on macOS (`pkg` is the only installer kind), always the one in `/usr/sbin`,
/// never found through `PATH`. Anything else is a config that names another OS's kind.
pub(super) fn is_apple_installer(program: &str) -> bool {
    matches!(program, "installer" | "/usr/sbin/installer")
}

/// The package named by `-pkg`, which is the file whose scripts would run.
pub(super) fn package_of(command: &InstallerCommand) -> Option<&Path> {
    let at = command.args.iter().position(|a| a == "-pkg")?;
    command.args.get(at + 1).map(Path::new)
}

/// Files `open` may hand to Installer.app or to the disk image mounter. `open` starts
/// whatever the file is (an app, a `.command` script), so the list is what is allowed.
pub(super) fn is_installer_file(file: &Path) -> bool {
    file.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["pkg", "mpkg", "dmg"]
            .iter()
            .any(|k| e.eq_ignore_ascii_case(k))
    })
}

/// The folders nothing is started from: `$TMPDIR` (`/var/folders/...`) and `/tmp`, resolved,
/// because both are reached through symlinks into `/private`.
pub(super) fn temp_dirs() -> Vec<PathBuf> {
    [
        std::env::temp_dir(),
        PathBuf::from("/tmp"),
        PathBuf::from("/var/tmp"),
        PathBuf::from("/var/folders"),
    ]
    .iter()
    .filter_map(|d| d.canonicalize().ok())
    .collect()
}

/// `path` resolved, if it may be started: absolute, existing, and not in a temp folder even
/// through a symlink.
pub(super) fn startable(path: &Path, temp_dirs: &[PathBuf]) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("not an absolute path".to_owned());
    }
    let real = path.canonicalize().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "no such file or folder".to_owned(),
        _ => e.to_string(),
    })?;
    if temp_dirs.iter().any(|t| real.starts_with(t)) {
        return Err("Molt never starts anything from a temporary folder".to_owned());
    }
    Ok(real)
}
