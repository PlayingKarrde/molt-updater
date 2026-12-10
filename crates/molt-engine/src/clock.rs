//! Time as a seam, so tests control it.
//!
//! The engine reads "now" for checked-at stamps, Activity and rate-limit countdowns through
//! [`Clock`]. Waiting (backoff, quota pauses, installer polling) uses `tokio::time`, which
//! tests drive with `tokio::time::pause()`/`advance()`.

use molt_core::Timestamp;

pub trait Clock: Send + Sync + 'static {
    fn now(&self) -> Timestamp;
}

/// The system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        Timestamp(ms)
    }
}
