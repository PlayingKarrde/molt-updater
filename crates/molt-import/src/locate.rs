//! Where git-updater keeps its files (`src/paths.js`, `electron/main.js`), read-only.
//!
//! | | config folder |
//! |---|---|
//! | Windows | `%APPDATA%\git-updater` |
//! | macOS | `~/Library/Application Support/git-updater` |
//! | Linux | `$XDG_CONFIG_HOME/git-updater`, else `~/.config/git-updater` |
//!
//! `GITUPDATER_CONFIG_DIR` replaces that folder, and `GITUPDATER_CONFIG` replaces just
//! the config file. `state.json` is always in the config folder, never beside a
//! `GITUPDATER_CONFIG` file (`state.js` uses `paths.configDir()`). The pre-0.2 fallback of
//! a `config.json` next to the app or in the working directory is not searched: Molt can't
//! know where the old app was, and a user with one can pick the file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use molt_core::host::Os;

use crate::ImportSource;

const APP: &str = "git-updater";

/// The OS this build runs on. Only [`crate::find_sources`] reads it, so tests can pin any
/// OS through [`find_sources_for`].
pub(crate) const fn current_os() -> Os {
    if cfg!(target_os = "windows") {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::Macos
    } else {
        Os::Linux
    }
}

/// A variable that is set and not empty (JavaScript's `process.env.X || fallback`).
fn var<'a>(env: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    env.get(name).map(String::as_str).filter(|v| !v.is_empty())
}

fn home(os: Os, env: &BTreeMap<String, String>) -> Option<PathBuf> {
    let found = match os {
        Os::Windows => var(env, "USERPROFILE").or_else(|| var(env, "HOME")),
        Os::Macos | Os::Linux => var(env, "HOME"),
    };
    found.map(PathBuf::from)
}

/// git-updater's own folder for `os`, ignoring the `GITUPDATER_*` overrides. `None` when
/// the variables that locate it aren't in `env`.
pub fn default_config_dir(os: Os, env: &BTreeMap<String, String>) -> Option<PathBuf> {
    let root = match os {
        Os::Windows => var(env, "APPDATA")
            .map(PathBuf::from)
            .or_else(|| home(os, env).map(|h| h.join("AppData").join("Roaming"))),
        Os::Macos => home(os, env).map(|h| h.join("Library").join("Application Support")),
        Os::Linux => var(env, "XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home(os, env).map(|h| h.join(".config"))),
    };
    root.map(|r| r.join(APP))
}

/// The folder git-updater itself would use: `GITUPDATER_CONFIG_DIR`, else the default.
fn config_dir(os: Os, env: &BTreeMap<String, String>) -> Option<PathBuf> {
    var(env, "GITUPDATER_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| default_config_dir(os, env))
}

fn state_in(dir: &Path) -> Option<PathBuf> {
    let p = dir.join("state.json");
    p.is_file().then_some(p)
}

/// An [`ImportSource`] for a config file the user picked: `state.json` is taken from the
/// same folder when it is there.
pub fn source_from_file(config_file: impl Into<PathBuf>) -> ImportSource {
    let config_file = config_file.into();
    let state_file = config_file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .and_then(state_in);
    ImportSource {
        config_file,
        state_file,
    }
}

/// [`crate::find_sources`] for an explicit OS.
pub fn find_sources_for(os: Os, env: &BTreeMap<String, String>) -> Vec<ImportSource> {
    let git_updater_dir = config_dir(os, env);
    let mut found: Vec<ImportSource> = Vec::new();
    let mut add = |source: ImportSource| {
        if source.config_file.is_file()
            && !found.iter().any(|s| s.config_file == source.config_file)
        {
            found.push(source);
        }
    };

    if let Some(file) = var(env, "GITUPDATER_CONFIG").map(PathBuf::from) {
        // git-updater reads state.json from its config folder, not from beside this
        // file; a state beside the file is the best guess when that folder has none.
        let state_file = git_updater_dir
            .as_deref()
            .and_then(state_in)
            .or_else(|| source_from_file(&file).state_file);
        add(ImportSource {
            config_file: file,
            state_file,
        });
    }
    if let Some(dir) = var(env, "GITUPDATER_CONFIG_DIR").map(PathBuf::from) {
        add(source_from_file(dir.join("config.json")));
    }
    if let Some(dir) = default_config_dir(os, env) {
        add(source_from_file(dir.join("config.json")));
    }
    found
}
