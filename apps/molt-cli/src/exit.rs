//! Exit codes. Documented in `--help` and the README.
//!
//! git-updater's `bin/watch.js` had three meanings: 0, 1 (an update with a failed app, or
//! any thrown error) and 2 (usage). Molt keeps 0, 1 for failed apps, and 2, and gives the
//! other kinds of trouble their own codes so a script can tell them apart.

/// How a `molt` run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// Done. A `check` that found failures is still `Ok`: `watch.js check` always exited 0.
    Ok,
    /// `update` ran and at least one app failed, or a rate limit cut it short
    /// (`watch.js`: 1).
    Failed,
    /// Unknown flag or missing argument (`watch.js`: 2).
    Usage,
    /// Molt couldn't run: config.json unreadable, the engine stopped, or GitHub refused a
    /// `list-assets`. (`watch.js` used 1 for every thrown error.)
    Error,
    /// Another Molt (the window or another `molt` command) holds the update lock
    /// (`watch.js` threw "another update is already in progress": 1).
    Locked,
    /// Stopped with Ctrl-C (128 + SIGINT, the shell convention).
    Interrupted,
}

impl Exit {
    pub const fn code(self) -> u8 {
        match self {
            Exit::Ok => 0,
            Exit::Failed => 1,
            Exit::Usage => 2,
            Exit::Error => 3,
            Exit::Locked => 4,
            Exit::Interrupted => 130,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_codes_are_the_documented_ones() {
        let all = [
            (Exit::Ok, 0),
            (Exit::Failed, 1),
            (Exit::Usage, 2),
            (Exit::Error, 3),
            (Exit::Locked, 4),
            (Exit::Interrupted, 130),
        ];
        for (exit, code) in all {
            assert_eq!(exit.code(), code, "{exit:?}");
        }
    }
}
