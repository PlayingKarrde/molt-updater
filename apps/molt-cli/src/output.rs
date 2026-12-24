//! Where the CLI writes.
//!
//! stdout is the result: the summary text, or with `--json` one protocol line per event.
//! stderr is for what a person needs to know while it runs and for errors.

use std::io::Write;

use molt_core::Timestamp;
use molt_engine::Clock;
use molt_engine::event::Event;
use molt_engine::protocol::{Line, PROTOCOL_VERSION, encode};
use serde::Serialize;

pub struct Output<'a> {
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
    clock: &'a dyn Clock,
    json: bool,
    seq: u64,
}

impl std::fmt::Debug for Output<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Output")
            .field("json", &self.json)
            .field("seq", &self.seq)
            .finish_non_exhaustive()
    }
}

impl<'a> Output<'a> {
    pub fn new(
        out: &'a mut dyn Write,
        err: &'a mut dyn Write,
        clock: &'a dyn Clock,
        json: bool,
    ) -> Self {
        Output {
            out,
            err,
            clock,
            json,
            seq: 0,
        }
    }

    pub fn json(&self) -> bool {
        self.json
    }

    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }

    /// One engine event as a protocol line (only with `--json`). Rows go out without their
    /// release notes: a row is sent whole on every change, and one project's notes can be
    /// 100 KB. `latest.htmlUrl` links to them.
    pub fn event(&mut self, event: &Event) {
        if !self.json {
            return;
        }
        let mut event = event.clone();
        if let Event::AppState { app } = &mut event
            && let Some(latest) = &mut app.latest
        {
            latest.notes = None;
        }
        let line = Line::new(self.next_seq(), self.clock.now(), event);
        self.write_out(&encode(&line));
    }

    /// A line the CLI adds to the stream itself (`--json` only), for what has no engine
    /// event: the result of `list-assets`. It uses the same envelope and sequence.
    pub fn extra<T: Serialize>(&mut self, name: &'static str, body: &T) {
        if !self.json {
            return;
        }
        #[derive(Serialize)]
        struct Envelope<'b, T> {
            v: u32,
            seq: u64,
            at: Timestamp,
            event: &'static str,
            #[serde(flatten)]
            body: &'b T,
        }
        let line = Envelope {
            v: PROTOCOL_VERSION,
            seq: self.next_seq(),
            at: self.clock.now(),
            event: name,
            body,
        };
        // Plain structs of strings and numbers: serializing can't fail.
        let text = serde_json::to_string(&line).expect("extra lines always serialize");
        self.write_out(&text);
    }

    /// A line of the result (human mode).
    pub fn line(&mut self, text: &str) {
        if !self.json {
            self.write_out(text);
        }
    }

    /// A line for the person running the command, on stderr.
    pub fn note(&mut self, text: &str) {
        // A closed stderr is not a reason to stop updating.
        let _ = writeln!(self.err, "{text}");
        let _ = self.err.flush();
    }

    fn next_seq(&mut self) -> u64 {
        let seq = self.seq;
        self.seq += 1;
        seq
    }

    fn write_out(&mut self, text: &str) {
        // A reader that went away (`| head`) doesn't stop an update that is under way.
        let _ = writeln!(self.out, "{text}");
        let _ = self.out.flush();
    }
}
