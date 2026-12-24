//! A stand-in engine for the CLI's tests.
//!
//! `molt_engine::channel()` gives the CLI an `EngineHandle`; a task here plays the engine
//! behind it: it answers commands and queries from the script and feeds scripted events to
//! the `EventStream`. Nothing here is the real engine (WP-O5).
#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use molt_cli::exit::Exit;
use molt_cli::{Io, run};
use molt_core::config::Config;
use molt_core::outcome::{AppResult, Outcome, build_summary};
use molt_core::status::{AppSnapshot, Operation, RowFlags, RowState};
use molt_core::{AppKey, MoltError, Timestamp};
use molt_engine::command::{Command, EngineSnapshot, Query, Reply};
use molt_engine::event::{Event, TokenStatus};
use molt_engine::job::{BatchId, JobId};
use molt_engine::protocol::PROTOCOL_VERSION;
use molt_engine::{Ack, Clock, Envelope, EventSender, EventStream, channel, event_channel};
use molt_store::Env;
use tokio::sync::mpsc;

pub const NOW: Timestamp = Timestamp(1_765_360_000_000);

pub struct FixedClock;
impl Clock for FixedClock {
    fn now(&self) -> Timestamp {
        NOW
    }
}

/// What reached the stand-in engine, in order.
#[derive(Debug, Clone)]
pub enum Seen {
    Command(Command),
    Query(Query),
}

impl Seen {
    pub fn is_shutdown(&self) -> bool {
        matches!(self, Seen::Command(Command::Shutdown))
    }
}

/// Folders are pinned, never read from the host.
pub fn test_env() -> Env {
    Env {
        vars: [
            ("MOLT_CONFIG_DIR", "/scratch/config"),
            ("MOLT_DATA_DIR", "/scratch/data"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect(),
    }
}

pub fn key(s: &str) -> AppKey {
    s.parse().unwrap()
}

pub fn hello() -> Event {
    Event::Hello {
        protocol: PROTOCOL_VERSION,
        molt_version: "0.1.0".into(),
    }
}

pub fn row(k: &str, state: RowState) -> Event {
    Event::AppState {
        app: snapshot(k, state),
    }
}

pub fn snapshot(k: &str, state: RowState) -> AppSnapshot {
    AppSnapshot {
        key: key(k),
        state,
        flags: RowFlags::default(),
        installed: None,
        latest: None,
        releases_behind: None,
        asset: None,
        skip_version: None,
        checked_at: None,
        notice: None,
    }
}

pub fn result(k: &str, outcome: Outcome, from: Option<&str>, to: Option<&str>) -> AppResult {
    AppResult {
        key: key(k),
        outcome,
        from: from.map(Into::into),
        to: to.map(Into::into),
        asset: None,
        verification: None,
        retyped: None,
    }
}

/// The events of a batch of `results`: `BatchStarted`, per job `JobStarted` and
/// `JobFinished`, then `BatchFinished` with the summary molt-core builds.
pub fn batch_events(batch: u64, op: Operation, results: &[AppResult]) -> Vec<Event> {
    let mut events = vec![Event::BatchStarted {
        batch: BatchId(batch),
        op,
        apps: results.len() as u32,
    }];
    for (i, r) in results.iter().enumerate() {
        let job = JobId(batch * 100 + i as u64 + 1);
        events.push(Event::JobStarted {
            job,
            batch: Some(BatchId(batch)),
            app: Some(r.key.clone()),
            op,
        });
        events.push(Event::JobFinished {
            job,
            result: r.clone(),
        });
    }
    events.push(Event::BatchFinished {
        batch: BatchId(batch),
        summary: build_summary(results),
    });
    events
}

pub fn jobs_of(batch: u64, n: usize) -> Vec<JobId> {
    (0..n).map(|i| JobId(batch * 100 + i as u64 + 1)).collect()
}

type OnCommand = Box<dyn FnMut(&Command, &EventSender) -> Result<Ack, MoltError> + Send>;
type OnQuery = Box<dyn FnMut(&Query) -> Result<Reply, MoltError> + Send>;

/// The script the stand-in follows.
pub struct Script {
    /// Emitted as soon as the engine "starts".
    pub start: Vec<Event>,
    /// The tracked apps, for `Query::Snapshot`.
    pub apps: Vec<&'static str>,
    /// The config, for `Query::Snapshot`.
    pub config: Config,
    pub on_command: OnCommand,
    pub on_query: OnQuery,
    /// Emitted when `Shutdown` arrives, before `Stopped`.
    pub on_shutdown: Vec<Event>,
    /// Never answer `Shutdown` (a hung engine, for the second Ctrl-C).
    pub hang_on_shutdown: bool,
    /// Stop answering after `Ready`: events end without `Stopped` (an engine that died).
    pub die_after_start: bool,
    /// Go away right after answering a command, without finishing its work.
    pub die_after_command: bool,
}

impl Script {
    /// An engine that starts normally (`Hello`, one row per app, `Ready`) and answers
    /// nothing else.
    pub fn new(apps: &[&'static str]) -> Self {
        let mut start = vec![hello()];
        start.extend(apps.iter().map(|a| row(a, RowState::NotChecked)));
        start.push(Event::Ready);
        Script {
            start,
            apps: apps.to_vec(),
            config: Config::default(),
            on_command: Box::new(|command, _| match command {
                Command::Cancel { .. } => Ok(Ack::Done),
                other => panic!("unexpected command {other:?}"),
            }),
            on_query: Box::new(|query| panic!("unexpected query {query:?}")),
            on_shutdown: Vec::new(),
            hang_on_shutdown: false,
            die_after_start: false,
            die_after_command: false,
        }
    }

    pub fn command(
        mut self,
        f: impl FnMut(&Command, &EventSender) -> Result<Ack, MoltError> + Send + 'static,
    ) -> Self {
        self.on_command = Box::new(f);
        self
    }

    pub fn query(
        mut self,
        f: impl FnMut(&Query) -> Result<Reply, MoltError> + Send + 'static,
    ) -> Self {
        self.on_query = Box::new(f);
        self
    }

    /// Answers `Check` and `Update` by starting one batch that finishes at once with `results`.
    pub fn finishing(self, op: Operation, results: Vec<AppResult>) -> Self {
        self.command(move |command, events| match command {
            Command::Check { .. } | Command::Update { .. } => {
                for event in batch_events(1, op, &results) {
                    events.emit(event);
                }
                Ok(Ack::Started {
                    batch: Some(BatchId(1)),
                    jobs: jobs_of(1, results.len()),
                })
            }
            // Cancel after the batch is already over.
            Command::Cancel { .. } => Ok(Ack::Done),
            other => panic!("unexpected command {other:?}"),
        })
    }
}

pub struct Ran {
    pub exit: Exit,
    pub stdout: String,
    pub stderr: String,
    pub seen: Vec<Seen>,
    /// Whether the CLI asked for an engine at all.
    pub engine_started: bool,
    /// The folders the CLI asked the engine to use.
    pub paths: Option<molt_store::MoltPaths>,
}

impl Ran {
    pub fn commands(&self) -> Vec<&Command> {
        self.seen
            .iter()
            .filter_map(|s| match s {
                Seen::Command(c) => Some(c),
                Seen::Query(_) => None,
            })
            .collect()
    }

    /// The engine was asked to shut down, and it was the last thing it was asked.
    pub fn shut_down_last(&self) -> bool {
        self.seen.last().is_some_and(Seen::is_shutdown)
    }

    /// stdout as protocol lines, decoded; checks the envelope on the way.
    pub fn lines(&self) -> Vec<molt_engine::protocol::Line> {
        self.stdout
            .lines()
            .enumerate()
            .map(|(i, text)| {
                let line = molt_engine::protocol::decode(text)
                    .unwrap_or_else(|e| panic!("line {i} is not a protocol line: {e}\n{text}"));
                assert_eq!(line.seq, i as u64, "seq has no gaps");
                assert_eq!(line.v, PROTOCOL_VERSION);
                assert_eq!(line.at, NOW);
                line
            })
            .collect()
    }
}

/// What a test can do while the CLI runs.
pub struct Presses(pub mpsc::UnboundedSender<()>);

pub fn run_cli(args: &[&str], script: Script) -> Ran {
    run_cli_with(args, |_| script)
}

/// `script` gets the sender Ctrl-C presses go through.
pub fn run_cli_with(args: &[&str], script: impl FnOnce(Presses) -> Script) -> Ran {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async move {
        let (press, interrupts) = mpsc::unbounded_channel();
        let mut script = script(Presses(press));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let started = Arc::new(Mutex::new(None));
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let env = test_env();
        let argv: Vec<&str> = std::iter::once("molt")
            .chain(args.iter().copied())
            .collect();

        let seen_by_engine = seen.clone();
        let started_by_cli = started.clone();
        let mut engine_task = None;
        let exit = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            run(
                argv,
                Io {
                    stdout: &mut stdout,
                    stderr: &mut stderr,
                    clock: &FixedClock,
                    env: &env,
                    interrupts,
                },
                |opts| {
                    *started_by_cli.lock().unwrap() = Some(opts.paths.clone());
                    let (handle, mut inbox) = channel();
                    let (events, stream): (EventSender, EventStream) = event_channel();
                    let apps = script.apps.clone();
                    // The startup events are on the stream before the CLI reads it, as a
                    // real engine's usually are by the time a slow terminal gets there.
                    for event in std::mem::take(&mut script.start) {
                        events.emit(event);
                    }
                    engine_task = Some(tokio::spawn(async move {
                        if script.die_after_start {
                            return;
                        }
                        while let Some(envelope) = inbox.recv().await {
                            match envelope {
                                Envelope::Command { command, reply } => {
                                    seen_by_engine
                                        .lock()
                                        .unwrap()
                                        .push(Seen::Command(command.clone()));
                                    if matches!(command, Command::Shutdown) {
                                        if script.hang_on_shutdown {
                                            std::future::pending::<()>().await;
                                        }
                                        for event in std::mem::take(&mut script.on_shutdown) {
                                            events.emit(event);
                                        }
                                        events.emit(Event::Stopped);
                                        let _ = reply.send(Ok(Ack::Done));
                                        return;
                                    }
                                    let answer = (script.on_command)(&command, &events);
                                    let _ = reply.send(answer);
                                    if script.die_after_command {
                                        return;
                                    }
                                }
                                Envelope::Query { query, reply } => {
                                    seen_by_engine
                                        .lock()
                                        .unwrap()
                                        .push(Seen::Query(query.clone()));
                                    let answer = match &query {
                                        Query::Snapshot => {
                                            Ok(Reply::Snapshot(Box::new(EngineSnapshot {
                                                config: script.config.clone(),
                                                config_error: None,
                                                apps: apps
                                                    .iter()
                                                    .map(|a| snapshot(a, RowState::NotChecked))
                                                    .collect(),
                                                jobs: Vec::new(),
                                                quota: None,
                                                banners: Vec::new(),
                                                token: TokenStatus::None,
                                                undo: None,
                                            })))
                                        }
                                        other => (script.on_query)(other),
                                    };
                                    let _ = reply.send(answer);
                                }
                            }
                        }
                    }));
                    Ok((handle, stream))
                },
            ),
        )
        .await
        .expect("the CLI hung: it never finished with this script");
        // Let the stand-in take what the CLI sent last (it may have left without waiting),
        // then stop it (it may be hung on purpose).
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        if let Some(task) = engine_task {
            task.abort();
        }
        let seen = seen.lock().unwrap().clone();
        let paths = started.lock().unwrap().clone();
        Ran {
            exit,
            stdout: String::from_utf8(stdout).unwrap(),
            stderr: String::from_utf8(stderr).unwrap(),
            seen,
            engine_started: paths.is_some(),
            paths,
        }
    })
}

/// Compare `actual` with `tests/golden/<name>`. With `MOLT_BLESS=1` the file is rewritten
/// first; review the diff before committing it.
pub fn golden(name: &str, actual: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(name);
    if std::env::var_os("MOLT_BLESS").is_some() {
        std::fs::write(&path, actual).unwrap();
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("missing golden {}: {e}", path.display()));
    assert_eq!(actual, expected, "golden {name}");
}
