//! A point in time as data. molt-core never reads the clock; the engine's `Clock` does.

use serde::{Deserialize, Serialize};

/// Milliseconds since the Unix epoch, UTC. Serialized as a plain integer so the config,
/// the state files and the JSON-lines protocol need no date library to read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Timestamp(pub i64);

impl Timestamp {
    pub const fn from_unix_secs(secs: i64) -> Self {
        Timestamp(secs * 1000)
    }

    pub const fn unix_millis(self) -> i64 {
        self.0
    }
}
