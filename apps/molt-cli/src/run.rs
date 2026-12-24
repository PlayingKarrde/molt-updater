//! Running one verb against the engine.
//!
//! The same loop serves `check` and `update`: wait for the engine's `Ready`, send one
//! command, watch events until the batch finishes, print the result, shut the engine down.
//! Ctrl-C sends `Cancel` once and lets the engine finish what it can't stop; a second Ctrl-C
//! stops waiting.

use std::collections::HashSet;

use molt_core::config::ConfigError;
use molt_core::outcome::{AppResult, Outcome, Summary, build_summary};
use molt_core::release::ReleaseQuery;
use molt_core::{AppKey, MoltError, RepoRef, Timestamp};
use molt_engine::command::{CancelTarget, Command, Query, Reply, Selection, UpdateScope};
use molt_engine::event::{Banner, Event};
use molt_engine::job::{BatchId, JobId};
use molt_engine::{Ack, EngineHandle, EventStream, Pending};
use serde::Serialize;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::args::{ListAssetsArgs, Verb};
use crate::exit::Exit;
use crate::output::Output;

/// The two ways a run asks to stop waiting.
#[derive(Debug, PartialEq, Eq)]
enum Interrupt {
    /// First Ctrl-C: cancelled; keep waiting for the engine to wind down.
    Cancelled,
    /// A later Ctrl-C: stop waiting.
    Abandon,
}

enum Next {
    Event(Box<Event>),
    Closed,
    Interrupt,
}

enum Waited<T> {
    Done(Result<T, MoltError>),
    Abandoned,
}

/// What the run found out, for the exit code.
#[derive(Debug, Default)]
struct Findings {
    config_error: Option<ConfigError>,
    /// The update lock is held by another Molt (its pid, when known). The engine reports it
    /// as banner B6 while its jobs wait in the queue; the two other forms (the command
    /// refused, a job failed with it) are not how the engine says it today.
    locked: Option<Option<u32>>,
    /// The engine failed the command, or went away.
    engine_error: Option<String>,
    interrupted: bool,
    /// GitHub's rate limit ended the run early.
    rate_limited: bool,
}

struct Session<'a, 'o> {
    handle: EngineHandle,
    events: EventStream,
    interrupts: &'a mut UnboundedReceiver<()>,
    out: &'a mut Output<'o>,
    results: Vec<AppResult>,
    finished_jobs: HashSet<JobId>,
    finished_batches: Vec<(BatchId, Summary)>,
    started: Option<(Option<BatchId>, Vec<JobId>)>,
    findings: Findings,
    cancel_sent: bool,
    presses: u32,
    stopped: bool,
    events_closed: bool,
}

/// Run `verb` to the end and say how it went.
pub async fn execute(
    verb: &Verb,
    handle: EngineHandle,
    events: EventStream,
    interrupts: &mut UnboundedReceiver<()>,
    out: &mut Output<'_>,
) -> Exit {
    let mut session = Session {
        handle,
        events,
        interrupts,
        out,
        results: Vec::new(),
        finished_jobs: HashSet::new(),
        finished_batches: Vec::new(),
        started: None,
        findings: Findings::default(),
        cancel_sent: false,
        presses: 0,
        stopped: false,
        events_closed: false,
    };
    match verb {
        Verb::Check(args) => {
            let command = |apps| Command::Check { apps };
            session
                .batch(Kind::Check, args.only.as_deref(), command)
                .await
        }
        Verb::Update(args) => {
            // git-updater's `update` updated what was installed and installed what wasn't.
            let scope = if args.force {
                UpdateScope::Force
            } else if args.updates_only {
                UpdateScope::UpdatesOnly
            } else {
                UpdateScope::UpdatesAndInstalls
            };
            let (dry_run, command_scope) = (args.dry_run, scope);
            let command = move |apps| Command::Update {
                apps,
                scope: command_scope,
                include_held: false,
                dry_run,
            };
            session
                .batch(Kind::Update, args.only.as_deref(), command)
                .await
        }
        Verb::ListAssets(args) => session.list_assets(args).await,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Check,
    Update,
}

impl Session<'_, '_> {
    // ---- check and update ---------------------------------------------------------------

    async fn batch(
        &mut self,
        kind: Kind,
        only: Option<&str>,
        command: impl FnOnce(Selection) -> Command,
    ) -> Exit {
        if !self.until_ready().await {
            return self.leave(kind).await;
        }
        // A Ctrl-C that came in while the engine was starting waits in the channel behind
        // the startup events: count it before deciding to send anything.
        self.take_pending_interrupts();
        if self.findings.interrupted || self.findings.config_error.is_some() {
            return self.wind_down(kind).await;
        }

        let selection = match only {
            None => Selection::All,
            Some(only) => match self.resolve_only(only).await {
                Some(Some(keys)) => Selection::Apps(keys),
                Some(None) => {
                    // watch.js printed an empty summary and exited 0.
                    self.out
                        .note(&format!("No tracked app matches \"{only}\"."));
                    self.print_summary(&build_summary(&[]));
                    return self.wind_down(kind).await;
                }
                None => return self.wind_down(kind).await,
            },
        };

        let pending = self.handle.submit(command(selection));
        match self.wait(pending).await {
            Waited::Abandoned => return self.abandon(),
            Waited::Done(Err(MoltError::UpdateLocked { pid })) => {
                self.findings.locked = Some(pid);
            }
            Waited::Done(Err(error)) => {
                self.findings.engine_error = Some(error.to_string());
            }
            Waited::Done(Ok(ack)) => {
                self.started = Some(match ack {
                    Ack::Started { batch, jobs } => (batch, jobs),
                    // Accepted, with nothing to run.
                    _ => (None, Vec::new()),
                });
                if !self.run_to_the_end().await {
                    return self.abandon();
                }
            }
        }
        self.wind_down(kind).await
    }

    /// Watch events until the batch is done. `false`: the user gave up waiting.
    async fn run_to_the_end(&mut self) -> bool {
        while !self.run_is_over() {
            match self.next().await {
                Next::Event(event) => self.observe(*event),
                Next::Closed => {
                    self.findings.engine_error =
                        Some("Molt's engine stopped before the run finished.".to_owned());
                    break;
                }
                Next::Interrupt => {
                    if self.interrupt() == Interrupt::Abandon {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn run_is_over(&self) -> bool {
        let Some((batch, jobs)) = &self.started else {
            return false;
        };
        match batch {
            Some(id) => self.finished_batches.iter().any(|(b, _)| b == id),
            None => jobs.iter().all(|j| self.finished_jobs.contains(j)),
        }
    }

    /// The summary the engine made for this run, or one built from the results seen.
    fn summary(&self) -> Summary {
        match (&self.started, self.finished_batches.as_slice()) {
            (Some((Some(id), _)), batches) => batches
                .iter()
                .find(|(b, _)| b == id)
                .map(|(_, s)| s.clone()),
            (_, [(_, summary), ..]) => Some(summary.clone()),
            _ => None,
        }
        .unwrap_or_else(|| build_summary(&self.results))
    }

    fn print_summary(&mut self, summary: &Summary) {
        self.out.line(&summary.text);
    }

    /// Shut the engine down, then work out the exit code.
    async fn wind_down(&mut self, kind: Kind) -> Exit {
        let finished = self.started.is_some() && self.findings.engine_error.is_none();
        let summary = finished.then(|| self.summary());
        // Jobs that never got the lock aren't worth a summary, but an app installed before
        // the lock went to someone else is.
        if let Some(summary) = &summary
            && (self.findings.locked.is_none() || self.installed_something())
        {
            self.print_summary(summary);
        }
        self.shutdown().await;
        self.report_findings();
        self.exit_for(kind, summary.as_ref())
    }

    fn report_findings(&mut self) {
        if let Some(error) = self.findings.config_error.clone() {
            self.out.note(&format!(
                "Molt can't read config.json: {error}. Nothing was checked. Fix the file, or restore a backup from the Molt window, then run molt again."
            ));
        }
        if let Some(pid) = self.findings.locked {
            let who = match pid {
                Some(pid) => format!("Another Molt is already updating (process {pid})."),
                None => "Another Molt is already updating.".to_owned(),
            };
            let changed = if self.installed_something() {
                "Apps finished before that are listed above; the rest weren't changed."
            } else {
                "Nothing was changed."
            };
            self.out
                .note(&format!("{who} {changed} Try again when it finishes."));
        }
        if let Some(text) = self.findings.engine_error.clone() {
            self.out.note(&text);
        }
        if self.findings.interrupted {
            self.out.note("Cancelled.");
        }
    }

    /// Did an install finish in this run?
    fn installed_something(&self) -> bool {
        self.results
            .iter()
            .any(|r| matches!(r.outcome, Outcome::Updated | Outcome::Installed))
    }

    fn exit_for(&self, kind: Kind, summary: Option<&Summary>) -> Exit {
        let f = &self.findings;
        if f.config_error.is_some() || f.engine_error.is_some() {
            Exit::Error
        } else if f.locked.is_some() {
            Exit::Locked
        } else if f.interrupted {
            Exit::Interrupted
        } else if kind == Kind::Update
            && summary.is_some_and(|s| {
                // The engine cancels what a rate limit left waiting. watch.js counted the
                // run as failed, and a script must not read it as "all up to date".
                s.counts.failed > 0 || (f.rate_limited && s.counts.cancelled > 0)
            })
        {
            Exit::Failed
        } else {
            Exit::Ok
        }
    }

    // ---- list-assets --------------------------------------------------------------------

    async fn list_assets(&mut self, args: &ListAssetsArgs) -> Exit {
        let Some(repo_ref) = split_repo(&args.repo) else {
            self.out.note(USAGE_REPO);
            return Exit::Usage;
        };

        // A config that can't be read doesn't matter here: the repo then counts as untracked.
        if !self.until_ready().await {
            return self.leave(Kind::Check).await;
        }
        self.take_pending_interrupts();
        if self.findings.interrupted {
            return self.wind_down(Kind::Check).await;
        }
        // D8-F24: the release `check` would look at. watch.js always read the latest stable
        // one, which for an app tracked with pre-releases can be older than the installed
        // version. An app tracked as both types uses its first entry in config order.
        let mut release = match self.wait(self.handle.ask(Query::Snapshot)).await {
            Waited::Abandoned => return self.abandon(),
            Waited::Done(Ok(Reply::Snapshot(snapshot))) => snapshot
                .config
                .apps
                .iter()
                .find(|app| app.repo_ref() == repo_ref)
                .map(|app| ReleaseQuery {
                    prerelease: app.prerelease,
                    tag_prefix: app.tag_prefix.clone(),
                })
                .unwrap_or_default(),
            // Not worth failing for: read the repo as an untracked one.
            Waited::Done(_) => ReleaseQuery::default(),
        };
        release.prerelease |= args.beta;
        if self.findings.interrupted {
            return self.wind_down(Kind::Check).await;
        }
        let query = Query::Validate {
            repo: repo_ref.clone(),
            query: release,
        };
        match self.wait(self.handle.ask(query)).await {
            Waited::Abandoned => return self.abandon(),
            Waited::Done(Ok(Reply::Validate(preview))) => {
                self.out
                    .line(&format!("{repo_ref} @ {}", preview.latest.tag));
                if preview.assets.is_empty() {
                    self.out.line("  (no assets)");
                }
                for asset in &preview.assets {
                    self.out.line(&format!("  {}", asset.name));
                }
                #[derive(Serialize)]
                struct Assets<'b> {
                    repo: String,
                    tag: &'b str,
                    assets: &'b [molt_engine::command::AssetSummary],
                }
                self.out.extra(
                    "assets",
                    &Assets {
                        repo: repo_ref.to_string(),
                        tag: &preview.latest.tag,
                        assets: &preview.assets,
                    },
                );
            }
            Waited::Done(Ok(_)) => {
                self.findings.engine_error =
                    Some("Molt's engine answered a different question.".to_owned());
            }
            Waited::Done(Err(error)) => {
                self.findings.engine_error =
                    Some(format!("Couldn't list the files for {repo_ref}: {error}."));
            }
        }
        // The files are listed; a Ctrl-C that came in meanwhile only means "don't wait".
        let interrupted = std::mem::take(&mut self.findings.interrupted);
        self.shutdown().await;
        self.report_findings();
        if self.findings.engine_error.is_some() {
            Exit::Error
        } else if interrupted {
            Exit::Interrupted
        } else {
            Exit::Ok
        }
    }

    // ---- startup, shutdown ----------------------------------------------------------------

    /// Read events up to `Ready`. `false`: the engine went away first.
    async fn until_ready(&mut self) -> bool {
        loop {
            match self.next().await {
                Next::Event(event) => {
                    let ready = matches!(*event, Event::Ready);
                    self.observe(*event);
                    if ready {
                        return true;
                    }
                }
                Next::Closed => {
                    self.findings.engine_error =
                        Some("Molt's engine stopped before it was ready.".to_owned());
                    return false;
                }
                Next::Interrupt => {
                    if self.interrupt() == Interrupt::Abandon {
                        return false;
                    }
                }
            }
        }
    }

    /// Presses of Ctrl-C that are already waiting.
    fn take_pending_interrupts(&mut self) {
        while self.interrupts.try_recv().is_ok() {
            if self.interrupt() == Interrupt::Abandon {
                break;
            }
        }
    }

    /// Ask the engine to stop and read its events to `Stopped`.
    async fn shutdown(&mut self) {
        if self.stopped || self.events_closed {
            return;
        }
        // The reply is not needed; `Stopped` says it is done.
        let _ = self.handle.submit(Command::Shutdown);
        while !self.stopped {
            match self.next().await {
                Next::Event(event) => self.observe(*event),
                Next::Closed => break,
                // Installs already under way are finishing; a Ctrl-C now means "don't wait".
                Next::Interrupt => break,
            }
        }
    }

    /// The engine never became ready: the user gave up, or it stopped.
    async fn leave(&mut self, kind: Kind) -> Exit {
        if self.presses > 1 {
            self.abandon()
        } else {
            self.wind_down(kind).await
        }
    }

    /// Leave without waiting for the engine (second Ctrl-C).
    fn abandon(&mut self) -> Exit {
        let _ = self.handle.submit(Command::Shutdown);
        self.out
            .note("Stopped waiting. An install that was under way is recovered the next time Molt starts.");
        Exit::Interrupted
    }

    // ---- events ---------------------------------------------------------------------------

    async fn next(&mut self) -> Next {
        if self.events_closed {
            return self.interrupt_only().await;
        }
        tokio::select! {
            biased;
            event = self.events.recv() => match event {
                Some(event) => Next::Event(Box::new(event)),
                None => {
                    self.events_closed = true;
                    Next::Closed
                }
            },
            () = recv_interrupt(self.interrupts) => Next::Interrupt,
        }
    }

    async fn interrupt_only(&mut self) -> Next {
        recv_interrupt(self.interrupts).await;
        Next::Interrupt
    }

    /// Wait for a reply, still reading events and still answering Ctrl-C.
    async fn wait<T>(&mut self, pending: Pending<T>) -> Waited<T> {
        let reply = pending.wait();
        tokio::pin!(reply);
        loop {
            tokio::select! {
                biased;
                result = &mut reply => return Waited::Done(result),
                next = self.next() => match next {
                    Next::Event(event) => self.observe(*event),
                    Next::Closed => return Waited::Done(reply.await),
                    Next::Interrupt => {
                        if self.interrupt() == Interrupt::Abandon {
                            return Waited::Abandoned;
                        }
                    }
                },
            }
        }
    }

    /// Ctrl-C. The first cancels everything; the second gives up waiting.
    fn interrupt(&mut self) -> Interrupt {
        self.presses += 1;
        self.findings.interrupted = true;
        if self.presses > 1 {
            return Interrupt::Abandon;
        }
        self.out
            .note("Cancelling. Installs already under way finish first; press Ctrl-C again to stop waiting.");
        self.cancel_all();
        Interrupt::Cancelled
    }

    fn cancel_all(&mut self) {
        if !self.cancel_sent {
            self.cancel_sent = true;
            let _ = self.handle.submit(Command::Cancel {
                target: CancelTarget::All,
            });
        }
    }

    fn observe(&mut self, event: Event) {
        self.out.event(&event);
        match event {
            Event::ConfigUnreadable {
                error,
                at_launch: true,
            } => self.findings.config_error = Some(error),
            Event::Banner {
                banner: Banner::UpdateLocked { pid },
            } => {
                self.findings.locked.get_or_insert(pid);
                self.cancel_all();
            }
            Event::RateLimitPaused { reset, throttled } => {
                // watch.js stopped the run at a rate limit (`stopRun`); waiting here could
                // mean an hour at a terminal. Say so, and stop what is waiting.
                let text = rate_limit_text(reset, throttled, self.out.now());
                self.out.note(&text);
                self.findings.rate_limited = true;
                self.cancel_all();
            }
            Event::JobFinished { job, result } => {
                self.finished_jobs.insert(job);
                if let Outcome::Failed {
                    error: MoltError::UpdateLocked { pid },
                } = &result.outcome
                {
                    self.findings.locked.get_or_insert(*pid);
                }
                self.results.push(result);
            }
            Event::BatchFinished { batch, summary } => {
                self.finished_batches.push((batch, summary));
            }
            Event::ShuttingDown { installs } if installs > 0 => {
                let (n, s) = (installs, if installs == 1 { "" } else { "s" });
                self.out
                    .note(&format!("Finishing {n} install{s} before Molt stops."));
            }
            Event::Stopped => self.stopped = true,
            _ => {}
        }
    }

    // ---- --only -----------------------------------------------------------------------------

    /// The tracked apps `--only` names. `Some(None)`: none match. `None`: stopped.
    async fn resolve_only(&mut self, only: &str) -> Option<Option<Vec<AppKey>>> {
        match self.wait(self.handle.ask(Query::Snapshot)).await {
            Waited::Abandoned => None,
            Waited::Done(Ok(Reply::Snapshot(snapshot))) => {
                let wanted = only.to_lowercase();
                // watch.js: the id (`owner/repo`) or the key (`owner/repo#type`), any case.
                let keys: Vec<AppKey> = snapshot
                    .apps
                    .iter()
                    .map(|app| &app.key)
                    .filter(|key| {
                        key.repo.to_string().to_lowercase() == wanted
                            || key.to_string().to_lowercase() == wanted
                    })
                    .cloned()
                    .collect();
                Some((!keys.is_empty()).then_some(keys))
            }
            Waited::Done(Ok(_)) => {
                self.findings.engine_error =
                    Some("Molt's engine answered a different question.".to_owned());
                None
            }
            Waited::Done(Err(error)) => {
                self.findings.engine_error = Some(error.to_string());
                None
            }
        }
    }
}

pub(crate) const USAGE_REPO: &str =
    "Give the project as owner/repo, for example: molt list-assets owner/repo";

/// `owner/repo` as `watch.js list-assets` read it: `const [owner, repo] = arg.split('/')`,
/// both non-empty. A third segment was ignored, and is here too.
pub(crate) fn split_repo(arg: &str) -> Option<RepoRef> {
    let mut parts = arg.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    (!owner.is_empty() && !repo.is_empty()).then(|| RepoRef::new(owner, repo))
}

async fn recv_interrupt(interrupts: &mut UnboundedReceiver<()>) {
    if interrupts.recv().await.is_none() {
        // Nobody can press Ctrl-C any more.
        std::future::pending::<()>().await;
    }
}

/// "GitHub's rate limit is used up. ..." in copy.md's voice, for a person at a terminal.
fn rate_limit_text(reset: Option<Timestamp>, throttled: bool, now: Timestamp) -> String {
    if throttled {
        return "GitHub asked Molt to slow down, so Molt stopped here. Run it again in a few minutes."
            .to_owned();
    }
    match reset {
        Some(reset) => format!(
            "GitHub's rate limit is used up, so Molt stopped here. It resets in {}; run molt again then. A token raises the limit from 60 to 5,000 an hour.",
            duration_text((reset.unix_millis() - now.unix_millis()).max(0) / 1000)
        ),
        None => {
            "GitHub's rate limit is used up, so Molt stopped here. Run it again later.".to_owned()
        }
    }
}

/// copy.md: durations "4 s", "2 min".
fn duration_text(secs: i64) -> String {
    match secs {
        0..=59 => format!("{secs} s"),
        60..=7199 => format!("{} min", (secs + 59) / 60),
        _ => format!("{} h", (secs + 3599) / 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_follow_copy_md() {
        assert_eq!(duration_text(0), "0 s");
        assert_eq!(duration_text(4), "4 s");
        assert_eq!(duration_text(59), "59 s");
        assert_eq!(duration_text(60), "1 min");
        assert_eq!(duration_text(61), "2 min");
        assert_eq!(duration_text(3600), "60 min");
        assert_eq!(duration_text(7200), "2 h");
        assert_eq!(duration_text(7201), "3 h");
    }
}
