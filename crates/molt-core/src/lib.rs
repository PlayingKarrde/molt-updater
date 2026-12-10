//! Pure, IO-free domain logic for Molt Updater.
//!
//! Models, the config schema and its validation, version comparison and alignment,
//! per-platform asset tables and selection, asset patterns, the retype decision and
//! relocation planning. Nothing here touches the filesystem, network, processes or
//! clock, so every rule is testable for every platform from any host.
//!
//! Everything that depends on the machine (OS, architecture, distro release, installed
//! flavour) is an explicit parameter, usually a [`host::HostInfo`]. Nothing here reads
//! it from the running process; that is `molt-platform`'s job (PLAN §8.2 rule 3).
//!
//! Reference implementation: git-updater `src/core.js`, `src/platform/assets.js` and
//! `src/platform/appfilter.js` at commit `e91c02d`. See `docs/PLAN.md` §2 and WP-S1–S3,
//! and `docs/ARCHITECTURE.md` for the contracts.
#![forbid(unsafe_code)]

pub mod activity;
pub mod assets;
pub mod config;
pub mod error;
pub mod host;
pub mod ids;
pub mod inventory;
pub mod outcome;
pub mod release;
pub mod state;
pub mod status;
pub mod time;
pub mod version;

pub use error::{MoltError, UserAction};
pub use ids::{AppKey, AppType, RepoRef};
pub use time::Timestamp;

/// Unknown JSON fields kept verbatim so a hand-edit or a newer Molt's additions survive a
/// load/save round trip. Every persisted struct carries one under `#[serde(flatten)]`.
pub type Extra = serde_json::Map<String, serde_json::Value>;

pub(crate) fn is_false(b: &bool) -> bool {
    !*b
}
