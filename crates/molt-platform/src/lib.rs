//! Everything OS-specific, behind one trait.
//!
//! Installed-app inventory, running-process checks, closing and launching apps,
//! opening installers with the platform's own authorization prompt, and macOS bundle
//! extraction and verification. Each parser is a pure `&str -> records` function, so
//! the whole platform matrix is testable from any host; only the call that produces
//! the input needs the real OS.
//!
//! Reference: git-updater `src/detect.js` and `src/platform/*` at `e91c02d`.
//! See `docs/PLAN.md` WP-S4, S9, S10 and O4.
