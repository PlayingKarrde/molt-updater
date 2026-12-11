//! Starting the engine, and finding Molt's folders.
//!
//! [`start_engine`] is the one place the CLI needs the real engine. Everything else works
//! on an [`EngineHandle`] and an [`EventStream`], so the tests hand it a stand-in built
//! from `molt_engine::channel()` and `event_channel()`.

use std::collections::BTreeMap;

use molt_core::MoltError;
use molt_engine::{
    EngineHandle, EngineSettings, EventStream, production_deps, production_settings, spawn,
};
use molt_store::{Env, MoltPaths, Store};

use crate::args::Cli;

/// What the engine needs from the command line.
#[derive(Debug, Clone)]
pub struct EngineOptions {
    pub paths: MoltPaths,
}

/// Molt's folders: the `MOLT_*` variables, then the flags over them. A flag beats the
/// variable it stands for.
pub fn resolve_paths(cli: &Cli, env: &Env) -> Result<MoltPaths, MoltError> {
    let mut vars: BTreeMap<String, String> = env.vars.clone();
    for (name, value) in [
        ("MOLT_CONFIG", &cli.config),
        ("MOLT_CONFIG_DIR", &cli.config_dir),
        ("MOLT_DATA_DIR", &cli.data_dir),
    ] {
        if let Some(path) = value {
            vars.insert(name.to_owned(), path.to_string_lossy().into_owned());
        }
    }
    MoltPaths::resolve(&Env { vars })
}

/// Start the real engine on the current tokio runtime, with the production dependencies
/// (`molt_engine::production_deps`): the real platform, a GitHub client with its ETag
/// cache on disk under `release-cache/`, the OS keyring and the system clock.
///
/// This is the only function in the CLI that calls `molt_engine::spawn`. The engine reads
/// the saved token itself at startup (and the client falls back to `GITHUB_TOKEN`), so
/// nothing else is wired here.
pub fn start_engine(opts: &EngineOptions) -> Result<(EngineHandle, EventStream), MoltError> {
    let version = env!("CARGO_PKG_VERSION");
    let deps = production_deps(Store::new(opts.paths.clone()), version)?;
    Ok(spawn(deps, cli_settings(version)))
}

/// The production settings, except that the config's "check on open" is for the window: a
/// CLI run does what its verb says, and `molt update` must not find its apps busy with a
/// check it never asked for (nor `list-assets` spend a whole library's API quota).
pub fn cli_settings(version: &str) -> EngineSettings {
    EngineSettings {
        check_on_open: false,
        ..production_settings(version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{Parsed, parse};

    fn cli(args: &[&str]) -> Box<Cli> {
        let mut full = vec!["molt"];
        full.extend_from_slice(args);
        match parse(full) {
            Parsed::Run(cli) => cli,
            other => panic!("{other:?}"),
        }
    }

    fn env(pairs: &[(&str, &str)]) -> Env {
        Env {
            vars: pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn a_cli_run_never_checks_on_open() {
        let settings = cli_settings("1.2.3");
        assert!(!settings.check_on_open);
        // Everything else is the production setting.
        assert!(production_settings("1.2.3").check_on_open);
        assert_eq!(settings.molt_version, "1.2.3");
        assert_eq!(settings.self_repo.to_string(), "PlayingKarrde/molt-updater");
    }

    #[test]
    fn flags_become_the_molt_variables() {
        let paths = resolve_paths(
            &cli(&[
                "check",
                "--config",
                "/x/c.json",
                "--config-dir",
                "/x/cfg",
                "--data-dir",
                "/x/data",
            ]),
            &env(&[]),
        )
        .unwrap();
        assert_eq!(paths.config_file, std::path::PathBuf::from("/x/c.json"));
        assert_eq!(paths.config_dir, std::path::PathBuf::from("/x/cfg"));
        assert_eq!(paths.data_dir, std::path::PathBuf::from("/x/data"));
        assert_eq!(
            paths.state_file(),
            std::path::PathBuf::from("/x/cfg/state.json")
        );
    }

    #[test]
    fn a_flag_beats_the_variable_it_stands_for() {
        let e = env(&[
            ("MOLT_CONFIG_DIR", "/env/cfg"),
            ("MOLT_DATA_DIR", "/env/data"),
            ("MOLT_CONFIG", "/env/c.json"),
        ]);
        let paths = resolve_paths(&cli(&["check", "--config", "/flag/c.json"]), &e).unwrap();
        assert_eq!(paths.config_file, std::path::PathBuf::from("/flag/c.json"));
        assert_eq!(paths.config_dir, std::path::PathBuf::from("/env/cfg"));
        assert_eq!(paths.data_dir, std::path::PathBuf::from("/env/data"));
    }

    #[test]
    fn the_config_file_alone_moves_only_the_config() {
        let e = env(&[
            ("MOLT_CONFIG_DIR", "/env/cfg"),
            ("MOLT_DATA_DIR", "/env/data"),
        ]);
        let paths = resolve_paths(&cli(&["check", "--config", "/elsewhere/c.json"]), &e).unwrap();
        assert_eq!(
            paths.config_file,
            std::path::PathBuf::from("/elsewhere/c.json")
        );
        assert_eq!(
            paths.state_file(),
            std::path::PathBuf::from("/env/cfg/state.json")
        );
    }
}
