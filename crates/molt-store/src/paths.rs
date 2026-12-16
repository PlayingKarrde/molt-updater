//! Where Molt keeps its files, resolved from the environment (PLAN §12 "Identifiers").

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use molt_core::MoltError;
use molt_core::host::Os;

/// The environment variables Molt reads, passed in so path resolution is testable.
#[derive(Debug, Clone, Default)]
pub struct Env {
    pub vars: BTreeMap<String, String>,
}

impl Env {
    pub fn from_process() -> Self {
        Env {
            vars: std::env::vars().collect(),
        }
    }

    /// A set variable that is not empty. An empty value counts as unset, as it does in
    /// git-updater (`process.env.X || default`).
    fn get(&self, key: &str) -> Option<&str> {
        self.vars
            .get(key)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    /// Like [`Env::get`], but only a POSIX absolute path (the XDG spec says to ignore a
    /// relative `XDG_*_HOME`). Textual, so resolving for Linux gives the same answer on
    /// any host.
    fn get_absolute(&self, key: &str) -> Option<PathBuf> {
        self.get(key)
            .filter(|p| p.starts_with('/'))
            .map(PathBuf::from)
    }
}

/// Where Molt keeps its files (PLAN §12).
///
/// | | config, state, logs | data: downloads, staging, caches |
/// |---|---|---|
/// | Windows | `%APPDATA%\Molt Updater` | `%LOCALAPPDATA%\Molt Updater` |
/// | macOS | `~/Library/Application Support/Molt Updater` | same |
/// | Linux | `$XDG_CONFIG_HOME/molt-updater` | `$XDG_DATA_HOME/molt-updater` |
///
/// `MOLT_CONFIG` overrides the config file, `MOLT_CONFIG_DIR` / `MOLT_DATA_DIR` the folders.
///
/// Without `XDG_*` the Linux folders are `~/.config/molt-updater` and
/// `~/.local/share/molt-updater`; Windows falls back to `%USERPROFILE%\AppData\Roaming`
/// and `\Local` when `APPDATA` / `LOCALAPPDATA` are missing. With `MOLT_CONFIG` alone the
/// config file moves and everything else (state, window state, activity, lock, logs) stays
/// in the config folder, as git-updater did; config backups sit beside the config file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoltPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub config_file: PathBuf,
}

impl MoltPaths {
    /// Resolve from the environment and the conventions of the OS this build runs on.
    pub fn resolve(env: &Env) -> Result<Self, MoltError> {
        Self::resolve_for(env, current_os())
    }

    /// [`MoltPaths::resolve`] for an explicit OS (tests pin it, PLAN §8.2 rule 3).
    pub fn resolve_for(env: &Env, os: Os) -> Result<Self, MoltError> {
        let config_dir = match env.get("MOLT_CONFIG_DIR") {
            Some(dir) => PathBuf::from(dir),
            None => default_config_dir(env, os)?,
        };
        let data_dir = match env.get("MOLT_DATA_DIR") {
            Some(dir) => PathBuf::from(dir),
            None => default_data_dir(env, os)?,
        };
        let config_file = match env.get("MOLT_CONFIG") {
            Some(file) => PathBuf::from(file),
            None => config_dir.join("config.json"),
        };
        Ok(MoltPaths {
            config_dir,
            data_dir,
            config_file,
        })
    }

    /// Explicit folders (tests, portable setups).
    pub fn at(config_dir: impl Into<PathBuf>, data_dir: impl Into<PathBuf>) -> Self {
        let config_dir = config_dir.into();
        MoltPaths {
            config_file: config_dir.join("config.json"),
            config_dir,
            data_dir: data_dir.into(),
        }
    }

    pub fn state_file(&self) -> PathBuf {
        self.config_dir.join("state.json")
    }
    pub fn window_state_file(&self) -> PathBuf {
        self.config_dir.join("window-state.json")
    }
    pub fn activity_file(&self) -> PathBuf {
        self.config_dir.join("activity.jsonl")
    }
    pub fn check_cache_file(&self) -> PathBuf {
        self.data_dir.join("check-cache.json")
    }
    pub fn release_cache_dir(&self) -> PathBuf {
        self.data_dir.join("release-cache")
    }
    pub fn staging_dir(&self) -> PathBuf {
        self.data_dir.join("staging")
    }
    /// The swap and relocation journals (D9), shared by the GUI and the CLI.
    pub fn journal_dir(&self) -> PathBuf {
        self.data_dir.join("journal")
    }
    pub fn self_update_dir(&self) -> PathBuf {
        self.data_dir.join("self-update")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.config_dir.join("logs")
    }
    pub fn lock_file(&self) -> PathBuf {
        self.config_dir.join("update.lock")
    }

    /// The folder holding the config file, where its backups go.
    pub(crate) fn config_file_dir(&self) -> &Path {
        match self.config_file.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        }
    }
}

fn current_os() -> Os {
    if cfg!(windows) {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::Macos
    } else {
        Os::Linux
    }
}

fn no_home(what: &str) -> MoltError {
    MoltError::Io {
        op: "find the home folder".into(),
        path: what.into(),
        detail: "the home folder is not set; set MOLT_CONFIG_DIR and MOLT_DATA_DIR".into(),
    }
}

fn home(env: &Env, os: Os) -> Result<PathBuf, MoltError> {
    let var = if os == Os::Windows {
        "USERPROFILE"
    } else {
        "HOME"
    };
    env.get(var).map(PathBuf::from).ok_or_else(|| no_home(var))
}

fn default_config_dir(env: &Env, os: Os) -> Result<PathBuf, MoltError> {
    Ok(match os {
        Os::Windows => match env.get("APPDATA") {
            Some(d) => PathBuf::from(d),
            None => home(env, os)?.join("AppData").join("Roaming"),
        }
        .join("Molt Updater"),
        Os::Macos => home(env, os)?
            .join("Library")
            .join("Application Support")
            .join("Molt Updater"),
        Os::Linux => match env.get_absolute("XDG_CONFIG_HOME") {
            Some(d) => d,
            None => home(env, os)?.join(".config"),
        }
        .join("molt-updater"),
    })
}

fn default_data_dir(env: &Env, os: Os) -> Result<PathBuf, MoltError> {
    Ok(match os {
        Os::Windows => match env.get("LOCALAPPDATA") {
            Some(d) => PathBuf::from(d),
            None => home(env, os)?.join("AppData").join("Local"),
        }
        .join("Molt Updater"),
        // One folder for both on macOS (PLAN §12).
        Os::Macos => default_config_dir(env, os)?,
        Os::Linux => match env.get_absolute("XDG_DATA_HOME") {
            Some(d) => d,
            None => home(env, os)?.join(".local").join("share"),
        }
        .join("molt-updater"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        Env {
            vars: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    fn p(parts: &[&str]) -> PathBuf {
        parts.iter().collect()
    }

    #[test]
    fn linux_defaults_and_xdg() {
        let r = MoltPaths::resolve_for(&env(&[("HOME", "/home/u")]), Os::Linux).unwrap();
        assert_eq!(r.config_dir, p(&["/home/u", ".config", "molt-updater"]));
        assert_eq!(
            r.data_dir,
            p(&["/home/u", ".local", "share", "molt-updater"])
        );
        assert_eq!(r.config_file, r.config_dir.join("config.json"));

        let r = MoltPaths::resolve_for(
            &env(&[
                ("HOME", "/home/u"),
                ("XDG_CONFIG_HOME", "/x/c"),
                ("XDG_DATA_HOME", "/x/d"),
            ]),
            Os::Linux,
        )
        .unwrap();
        assert_eq!(r.config_dir, p(&["/x/c", "molt-updater"]));
        assert_eq!(r.data_dir, p(&["/x/d", "molt-updater"]));

        // Relative or empty XDG values are ignored (XDG spec).
        let r = MoltPaths::resolve_for(
            &env(&[
                ("HOME", "/home/u"),
                ("XDG_CONFIG_HOME", "rel"),
                ("XDG_DATA_HOME", ""),
            ]),
            Os::Linux,
        )
        .unwrap();
        assert_eq!(r.config_dir, p(&["/home/u", ".config", "molt-updater"]));
        assert_eq!(
            r.data_dir,
            p(&["/home/u", ".local", "share", "molt-updater"])
        );
    }

    #[test]
    fn windows_uses_appdata_and_localappdata() {
        let r = MoltPaths::resolve_for(
            &env(&[
                ("APPDATA", "C:/U/AppData/Roaming"),
                ("LOCALAPPDATA", "C:/U/AppData/Local"),
            ]),
            Os::Windows,
        )
        .unwrap();
        assert_eq!(r.config_dir, p(&["C:/U/AppData/Roaming", "Molt Updater"]));
        assert_eq!(r.data_dir, p(&["C:/U/AppData/Local", "Molt Updater"]));

        let r = MoltPaths::resolve_for(&env(&[("USERPROFILE", "C:/U")]), Os::Windows).unwrap();
        assert_eq!(
            r.config_dir,
            p(&["C:/U", "AppData", "Roaming", "Molt Updater"])
        );
        assert_eq!(r.data_dir, p(&["C:/U", "AppData", "Local", "Molt Updater"]));
    }

    #[test]
    fn macos_keeps_both_in_application_support() {
        let r = MoltPaths::resolve_for(&env(&[("HOME", "/Users/u")]), Os::Macos).unwrap();
        let want = p(&["/Users/u", "Library", "Application Support", "Molt Updater"]);
        assert_eq!(r.config_dir, want);
        assert_eq!(r.data_dir, want);
    }

    #[test]
    fn overrides_win_and_are_independent() {
        let base = [("HOME", "/home/u")];
        let r = MoltPaths::resolve_for(
            &env(&[base[0], ("MOLT_CONFIG_DIR", "/c"), ("MOLT_DATA_DIR", "/d")]),
            Os::Linux,
        )
        .unwrap();
        assert_eq!(r, MoltPaths::at("/c", "/d"));

        // MOLT_CONFIG moves only the config file.
        let r = MoltPaths::resolve_for(&env(&[base[0], ("MOLT_CONFIG", "/p/my.json")]), Os::Linux)
            .unwrap();
        assert_eq!(r.config_file, p(&["/p", "my.json"]));
        assert_eq!(r.config_dir, p(&["/home/u", ".config", "molt-updater"]));
        assert_eq!(r.state_file(), r.config_dir.join("state.json"));

        // Folder overrides alone still leave the other folder default.
        let r =
            MoltPaths::resolve_for(&env(&[base[0], ("MOLT_DATA_DIR", "/d")]), Os::Linux).unwrap();
        assert_eq!(r.data_dir, p(&["/d"]));
        assert_eq!(r.config_dir, p(&["/home/u", ".config", "molt-updater"]));

        // Empty override is unset.
        let r =
            MoltPaths::resolve_for(&env(&[base[0], ("MOLT_CONFIG_DIR", "")]), Os::Linux).unwrap();
        assert_eq!(r.config_dir, p(&["/home/u", ".config", "molt-updater"]));
    }

    #[test]
    fn overrides_need_no_home() {
        let r = MoltPaths::resolve_for(
            &env(&[("MOLT_CONFIG_DIR", "/c"), ("MOLT_DATA_DIR", "/d")]),
            Os::Linux,
        );
        assert!(r.is_ok());
        assert!(matches!(
            MoltPaths::resolve_for(&env(&[]), Os::Linux),
            Err(MoltError::Io { .. })
        ));
    }

    #[test]
    fn derived_files_live_where_the_docs_say() {
        let paths = MoltPaths::at("/c", "/d");
        assert_eq!(paths.state_file(), p(&["/c", "state.json"]));
        assert_eq!(paths.check_cache_file(), p(&["/d", "check-cache.json"]));
        assert_eq!(paths.lock_file(), p(&["/c", "update.lock"]));
        assert_eq!(paths.release_cache_dir(), p(&["/d", "release-cache"]));
    }
}
