//! Starting the engine, and finding Molt's folders.
//!
//! [`start_engine`] is the one place the CLI needs the real engine. Everything else works
//! on an [`EngineHandle`] and an [`EventStream`], so the tests hand it a stand-in built
//! from `molt_engine::channel()` and `event_channel()`.

use std::collections::BTreeMap;

use molt_core::{MoltError, RepoRef};
use molt_engine::{
    EngineDeps, EngineHandle, EngineSettings, EventStream, Limits, SystemClock, spawn,
};
use molt_github::{ClientConfig, GithubClient};
use molt_install::fs::StdFs;
use molt_platform::Native;
use molt_store::{Env, Keyring, MoltPaths, Store};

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

/// Start the real engine on the current tokio runtime, with the production dependencies.
///
/// WIRING POINT (S11 / O5). This is the only function in the CLI that calls
/// `molt_engine::spawn`. It compiles against the signature on main, where `spawn` is
/// `todo!()`, so `molt check` panics here until O5 lands. When it does, check that the
/// dependencies below are what O5 wants (in particular the GitHub client's disk ETag cache,
/// `ClientBuilder::cache`, and the saved token, `ReleaseSource::set_token`, which the
/// engine may do itself) and nothing else in the CLI should need to change.
pub fn start_engine(opts: &EngineOptions) -> Result<(EngineHandle, EventStream), MoltError> {
    let version = env!("CARGO_PKG_VERSION");
    let releases = GithubClient::new(ClientConfig {
        user_agent: format!("molt-updater/{version}"),
        token: None,
        cache_dir: opts.paths.release_cache_dir(),
        api_base: "https://api.github.com".to_owned(),
    })?;
    let deps = EngineDeps {
        platform: Native::new()?,
        releases,
        fs: StdFs,
        secrets: Keyring,
        clock: SystemClock,
        store: Store::new(opts.paths.clone()),
    };
    let settings = EngineSettings {
        limits: Limits::default(),
        molt_version: version.to_owned(),
        self_repo: RepoRef::new("PlayingKarrde", "molt-updater"),
    };
    Ok(spawn(deps, settings))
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
