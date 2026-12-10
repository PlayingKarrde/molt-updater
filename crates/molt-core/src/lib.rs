//! Pure, IO-free domain logic for Molt Updater.
//!
//! Models, the config schema and its validation, version comparison and alignment,
//! per-platform asset tables and selection, asset patterns, the retype decision and
//! relocation planning. Nothing here touches the filesystem, network, processes or
//! clock, so every rule is testable for every platform from any host.
//!
//! Reference implementation: git-updater `src/core.js`, `src/platform/assets.js` and
//! `src/platform/appfilter.js` at commit `e91c02d`. See `docs/PLAN.md` §2 and WP-S1–S3.
#![forbid(unsafe_code)]
