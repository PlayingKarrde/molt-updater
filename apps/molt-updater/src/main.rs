//! Molt Updater's window. The engine runs on its own threads; `app` holds the window's
//! state on the UI thread, and events cross over in batches.
#![deny(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod markdown;
mod model;
mod shell;
mod text;
#[allow(unsafe_code, missing_debug_implementations, clippy::all)]
mod ui {
    slint::include_modules!();
}

use std::process::ExitCode;

use molt_engine::{production_deps, production_settings, spawn};
use molt_store::{Env, MoltPaths, Store};

fn main() -> ExitCode {
    let version = env!("CARGO_PKG_VERSION");
    let result = shell::run(|| {
        let store = Store::new(MoltPaths::resolve(&Env::from_process())?);
        let paths = store.paths().clone();
        let (engine, events) = spawn(
            production_deps(store, version)?,
            production_settings(version),
        );
        Ok((engine, events, paths))
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Molt couldn't start: {e}");
            ExitCode::FAILURE
        }
    }
}
