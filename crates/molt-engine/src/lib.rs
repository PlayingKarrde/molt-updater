//! The orchestrator between the UI (or CLI) and everything else.
//!
//! Receives commands, runs per-app jobs concurrently under a scheduler, keeps the
//! inventory and release caches, and emits events. No UI types live here.
//!
//! See `docs/PLAN.md` §5.3 and WP-O5.
#![forbid(unsafe_code)]
