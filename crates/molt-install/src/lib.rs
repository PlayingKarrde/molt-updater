//! Installing what was downloaded.
//!
//! Archive extraction that preserves Unix modes and symlinks, installer-kind detection
//! from file bytes, silent-install arguments, and the transactional portable swap:
//! stage, park, swap, restore on any failure including a crash.
//!
//! Reference: git-updater `src/install.js` and `src/tar.js` at `e91c02d`.
//! See `docs/PLAN.md` WP-S8 and O3.
