//! The JSON-lines event protocol of `molt --json` (PLAN §5.6).
//!
//! One [`Event`] per line, UTF-8, `\n`-terminated, wrapped in an envelope:
//!
//! ```json
//! {"v":1,"seq":0,"at":1765360000000,"event":"hello","protocol":1,"moltVersion":"0.1.0"}
//! {"v":1,"seq":7,"at":1765360000420,"event":"appState","app":{"key":"ShareX/ShareX#portable","state":{"state":"checking"}}}
//! ```
//!
//! - `v` is [`PROTOCOL_VERSION`]; `seq` counts from 0 with no gaps; `at` is Unix ms.
//! - `event` names the variant (camelCase); the variant's fields sit beside it, camelCase.
//! - Nested enums are tagged the same way: errors by `code`, row states by `state`,
//!   outcomes by `outcome`, toasts and banners by `kind`.
//!
//! Compatibility: adding an event, a field, an error code or an enum variant is NOT a
//! version change; consumers must ignore what they don't know. Removing or renaming
//! anything, or changing a field's meaning, bumps `v`. See ARCHITECTURE.md § Event protocol.

use molt_core::Timestamp;
use serde::{Deserialize, Serialize};

use crate::event::Event;

pub const PROTOCOL_VERSION: u32 = 1;

/// One line of the protocol.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub v: u32,
    pub seq: u64,
    pub at: Timestamp,
    #[serde(flatten)]
    pub event: Event,
}

impl Line {
    pub fn new(seq: u64, at: Timestamp, event: Event) -> Self {
        Line {
            v: PROTOCOL_VERSION,
            seq,
            at,
            event,
        }
    }
}

/// The line's JSON text, without the trailing newline. Compact JSON never contains a raw
/// newline, so one line is always one event.
pub fn encode(line: &Line) -> String {
    // Every type in `Event` serializes to JSON infallibly (string map keys, no non-finite
    // floats), so a failure here is a bug.
    serde_json::to_string(line).expect("events always serialize")
}

/// Parse one line (for consumers and tests).
pub fn decode(text: &str) -> Result<Line, serde_json::Error> {
    serde_json::from_str(text)
}
