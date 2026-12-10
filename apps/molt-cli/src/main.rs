//! `molt`, Molt Updater's command-line interface.
//!
//! Placeholder until WP-S11. Planned verbs: `check`, `update`, `list-assets`, each with
//! `--json` for a stream of JSON-lines events (`docs/PLAN.md` §5.6).
#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => {
            println!("molt {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("molt: no commands are implemented yet");
            ExitCode::from(2)
        }
    }
}
