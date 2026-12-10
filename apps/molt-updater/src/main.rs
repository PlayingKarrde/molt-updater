//! Molt Updater GUI.
//!
//! Placeholder until the toolkit decision (`docs/PLAN.md` D1, WP-O2) and the GUI
//! shell (WP-O7).
#![forbid(unsafe_code)]

// The GUI drives the engine through `molt_engine::EngineHandle` and `EventStream` (WP-O7).
// Linked now so the dependency edge is real from the start.
use molt_engine as _;

fn main() {
    println!(
        "Molt Updater {}: the interface is not built yet.",
        env!("CARGO_PKG_VERSION")
    );
}
