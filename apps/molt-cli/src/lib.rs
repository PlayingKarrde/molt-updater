//! `molt`, Molt Updater's command-line interface (PLAN §5.6, WP-S11).
//!
//! `check`, `update` and `list-assets` are git-updater's `bin/watch.js` verbs. They drive
//! the same engine as the window through [`molt_engine::EngineHandle`] and
//! [`molt_engine::EventStream`]; with `--json` every engine event goes to stdout as one
//! `molt_engine::protocol::Line`. See the README for the exit codes and the JSON stream.
#![forbid(unsafe_code)]

pub mod args;
pub mod engine;
pub mod exit;
pub mod output;
mod run;

use std::ffi::OsString;
use std::io::Write;

use molt_engine::{Clock, EngineHandle, EventStream};
use molt_store::Env;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::args::{Parsed, Verb, parse};
use crate::engine::{EngineOptions, resolve_paths};
use crate::exit::Exit;
use crate::output::Output;

/// Everything a run touches besides the engine, so tests can supply their own.
pub struct Io<'a> {
    pub stdout: &'a mut dyn Write,
    pub stderr: &'a mut dyn Write,
    pub clock: &'a dyn Clock,
    pub env: &'a Env,
    /// One message per Ctrl-C.
    pub interrupts: UnboundedReceiver<()>,
}

impl std::fmt::Debug for Io<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Io").finish_non_exhaustive()
    }
}

/// Parse `args` (with the program name first) and run the verb. `start` builds the engine;
/// the binary passes [`engine::start_engine`].
pub async fn run<S, A, T>(args: A, io: Io<'_>, start: S) -> Exit
where
    A: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
    S: FnOnce(&EngineOptions) -> Result<(EngineHandle, EventStream), molt_core::MoltError>,
{
    let Io {
        stdout,
        stderr,
        clock,
        env,
        mut interrupts,
    } = io;
    let cli = match parse(args) {
        Parsed::Run(cli) => cli,
        Parsed::Info(text) => {
            let _ = write!(stdout, "{text}");
            return Exit::Ok;
        }
        Parsed::Usage(text) => {
            let _ = write!(stderr, "{text}");
            return Exit::Usage;
        }
    };
    let mut out = Output::new(stdout, stderr, clock, cli.json);

    if cli.state.is_some() {
        out.note(
            "Molt keeps state.json in its config folder, so there is no --state. Use --config-dir to choose the folder.",
        );
        return Exit::Usage;
    }
    // Checked before any engine starts: a usage error never touches the network or disk.
    if let Verb::ListAssets(list) = &cli.verb
        && run::split_repo(&list.repo).is_none()
    {
        out.note(run::USAGE_REPO);
        return Exit::Usage;
    }

    let paths = match resolve_paths(&cli, env) {
        Ok(paths) => paths,
        Err(error) => {
            out.note(&format!("Molt can't find its folders: {error}."));
            return Exit::Error;
        }
    };
    let (handle, events) = match start(&EngineOptions { paths }) {
        Ok(engine) => engine,
        Err(error) => {
            out.note(&format!("Molt couldn't start: {error}."));
            return Exit::Error;
        }
    };
    run::execute(&cli.verb, handle, events, &mut interrupts, &mut out).await
}
