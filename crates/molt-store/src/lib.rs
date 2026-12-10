//! Molt Updater's own persistent data.
//!
//! Config (schema v1) and state with atomic writes and backup rotation, window state,
//! the activity log, the last-check cache, the cross-process lock shared by the GUI
//! and CLI, folder resolution with `MOLT_*` overrides, and the GitHub token in the OS
//! keyring. Never reads or writes git-updater's folders; that is `molt-import`'s job.
//!
//! See `docs/PLAN.md` §5.4 and WP-S6.
