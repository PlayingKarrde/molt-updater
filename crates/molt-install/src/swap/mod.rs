//! The transactional portable swap and relocations, journaled so that a crash at any point
//! is recovered on the next start to the old version or the new one, never neither.
//!
//! The design (states, journal format, recovery rules and why each crash point recovers)
//! is in `docs/decisions/D9-portable-swap.md`.
//!
//! - [`portable`]: [`begin`] → fill [`Staged::stage`] → [`Staged::swap_in`] →
//!   [`Swapped::commit`] or [`Swapped::rollback`]; [`recover`] / [`recover_all`].
//! - [`relocate`](mod@relocate): all-or-nothing folder moves; [`recover_relocation`].
//! - [`retry`]: [`rename_with_retry`] (git-updater `renameWithRetry`).
//! - [`cleanup`]: bounded removal of leftovers ([`prune`], [`cleanup_leftovers`]).
//! - [`journal`]: the on-disk records.

pub mod cleanup;
pub mod journal;
pub mod portable;
pub mod relocate;
pub mod retry;

pub use cleanup::{CleanupPolicy, PruneReport, cleanup_leftovers, prune};
pub use portable::{
    Staged, SwapOptions, Swapped, begin, carry_over, parked_path, recover, recover_all,
};
pub use relocate::{RelocationRecovery, recover_relocation};
pub use retry::{is_locked, is_transient, rename_with_retry, retry_rename};
