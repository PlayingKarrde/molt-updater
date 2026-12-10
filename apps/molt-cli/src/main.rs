//! `molt`, Molt Updater's command-line interface.
//!
//! Placeholder until WP-S11. Planned verbs: `check`, `update`, `list-assets`, each with
//! `--json` for a stream of JSON-lines events (`docs/PLAN.md` §5.6; the protocol is
//! `molt_engine::protocol`, documented in `docs/ARCHITECTURE.md`).
#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => {
            println!(
                "molt {} (event protocol {})",
                env!("CARGO_PKG_VERSION"),
                molt_engine::protocol::PROTOCOL_VERSION
            );
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("molt: no commands are implemented yet");
            ExitCode::from(2)
        }
    }
}
