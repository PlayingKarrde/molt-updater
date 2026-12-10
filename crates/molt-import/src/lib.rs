//! One-time, read-only import of a git-updater config and state.
//!
//! Finds git-updater's `config.json` and `state.json`, maps them to Molt's schema,
//! previews what will and won't be imported, and merges by `owner/repo#type` on a
//! re-run. Never writes to the source and never moves installed files.
//!
//! See `docs/PLAN.md` §5.4 and WP-S21.
#![forbid(unsafe_code)]
