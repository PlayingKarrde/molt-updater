//! GitHub release client.
//!
//! Latest, prerelease and tag-prefix release lookup, telling a missing repository
//! from one with no releases, ETag caching, rate-limit tracking, streaming downloads
//! with progress and cancellation, and digest or checksums-file verification. Uses
//! the OS certificate store and HTTP/1.1 (see `docs/PLAN.md` §5.2).
//!
//! Reference: git-updater `src/github.js` at `e91c02d`. See WP-S7.
#![forbid(unsafe_code)]
