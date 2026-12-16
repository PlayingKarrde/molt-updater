//! The orchestrator between the UI (or CLI) and everything else.
//!
//! Receives commands, runs per-app jobs concurrently under a scheduler, keeps the
//! inventory and release caches, and emits events. No UI types live here.
//!
//! ```text
//! GUI / CLI ──Command/Query──▶ EngineHandle ──▶ engine task (tokio) ──Event──▶ EventStream
//! ```
//!
//! The GUI and the CLI use the same [`EngineHandle`] and [`EventStream`]. The handle is
//! cheap to clone and usable from any thread; replies come back on a oneshot, so a GUI
//! thread without a runtime can `blocking_recv`/`try_recv` them.
//!
//! See `docs/PLAN.md` §5.3 and WP-O5, and `docs/ARCHITECTURE.md` § Engine API.
#![forbid(unsafe_code)]

mod actions;
pub mod clock;
pub mod command;
mod config_ops;
mod engine;
pub mod event;
mod inventory;
pub mod job;
mod jobs;
pub mod production;
pub mod protocol;
mod queries;
mod rows;
mod sched;
mod startup;

use molt_core::MoltError;
use molt_core::RepoRef;
use molt_github::ReleaseSource;
use molt_install::fs::FsOps;
use molt_platform::Platform;
use molt_store::{SecretStore, Store};
use tokio::sync::{mpsc, oneshot};

pub use crate::clock::{Clock, SystemClock};
pub use crate::command::{Ack, Command, Query, Reply};
pub use crate::event::Event;
pub use crate::job::{BatchId, JobId, Limits, UndoId};
pub use crate::production::{ProductionDeps, production_deps, production_settings};

/// What the engine runs on. Generic so tests substitute fakes for the OS, GitHub, the
/// filesystem used by swaps, the keyring and the clock, while production uses
/// `molt_platform::Native`, `molt_github::GithubClient`, `molt_install::fs::StdFs`,
/// `molt_store::Keyring` and [`SystemClock`].
#[derive(Debug)]
pub struct EngineDeps<P, R, F, S, C> {
    pub platform: P,
    pub releases: R,
    pub fs: F,
    pub secrets: S,
    pub clock: C,
    pub store: Store,
}

/// Fixed settings for one engine.
#[derive(Debug, Clone)]
pub struct EngineSettings {
    pub limits: Limits,
    /// The running Molt version (self-update compares against it).
    pub molt_version: String,
    /// Where Molt's own releases come from (`PlayingKarrde/molt-updater`).
    pub self_repo: RepoRef,
    /// Run the config's "check on open" batch at startup. The window does; the CLI doesn't:
    /// a `molt update` must not find its apps already busy with a check it never asked for.
    pub check_on_open: bool,
    /// `GITHUB_TOKEN` is set. The release source reads it itself (a saved token wins, as
    /// in git-updater's `currentToken()`); this only lets the engine report
    /// [`TokenStatus::Env`](crate::event::TokenStatus::Env) when no saved token is in use.
    pub env_token: bool,
}

/// Start the engine on the current tokio runtime. Loads config, state and the check cache,
/// recovers interrupted swaps, emits `Hello`, the cached `AppState`s (flagged `stale`; rows
/// without a cached result are `loading`) and `Ready`, then starts the background inventory
/// scan and the free `/rate_limit` quota fetch (Q5), and serves commands until `Shutdown`
/// or until every handle is dropped. If config.json can't be read it emits
/// `ConfigUnreadable { at_launch: true }` instead of rows, and still serves commands
/// (`RestoreConfigBackup`, `ReloadConfig`, settings, activity).
pub fn spawn<P, R, F, S, C>(
    deps: EngineDeps<P, R, F, S, C>,
    settings: EngineSettings,
) -> (EngineHandle, EventStream)
where
    P: Platform,
    R: ReleaseSource,
    F: FsOps + 'static,
    S: SecretStore,
    C: Clock,
{
    let (handle, inbox) = channel();
    let (events, stream) = event_channel();
    engine::start(deps, settings, inbox, events);
    (handle, stream)
}

/// A request plus the slot its answer goes in. What the engine task receives.
#[derive(Debug)]
pub enum Envelope {
    Command {
        command: Command,
        reply: oneshot::Sender<Result<Ack, MoltError>>,
    },
    Query {
        query: Query,
        reply: oneshot::Sender<Result<Reply, MoltError>>,
    },
}

/// The engine end of the request channel.
pub type Inbox = mpsc::UnboundedReceiver<Envelope>;

/// The sending side of the API. Clone freely.
#[derive(Debug, Clone)]
pub struct EngineHandle {
    tx: mpsc::UnboundedSender<Envelope>,
}

/// A connected handle and inbox. `spawn` uses this; tests of the GUI and CLI use it to
/// stand in for the engine.
pub fn channel() -> (EngineHandle, Inbox) {
    let (tx, rx) = mpsc::unbounded_channel();
    (EngineHandle { tx }, rx)
}

fn stopped() -> MoltError {
    MoltError::Internal {
        detail: "the engine has stopped".into(),
    }
}

/// An answer not yet received. Await it, or poll it from a thread without a runtime.
#[derive(Debug)]
pub struct Pending<T> {
    rx: oneshot::Receiver<Result<T, MoltError>>,
}

impl<T> Pending<T> {
    pub async fn wait(self) -> Result<T, MoltError> {
        self.rx.await.unwrap_or_else(|_| Err(stopped()))
    }

    /// For a GUI thread: `None` while the answer isn't in yet.
    pub fn try_take(&mut self) -> Option<Result<T, MoltError>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(oneshot::error::TryRecvError::Empty) => None,
            Err(oneshot::error::TryRecvError::Closed) => Some(Err(stopped())),
        }
    }

    /// Blocks the calling thread. Never call from inside the runtime.
    pub fn wait_blocking(self) -> Result<T, MoltError> {
        self.rx.blocking_recv().unwrap_or_else(|_| Err(stopped()))
    }
}

impl EngineHandle {
    /// Submit a command without waiting.
    pub fn submit(&self, command: Command) -> Pending<Ack> {
        let (reply, rx) = oneshot::channel();
        // If the engine is gone the reply sender is dropped with the envelope, and the
        // Pending resolves to "the engine has stopped".
        let _ = self.tx.send(Envelope::Command { command, reply });
        Pending { rx }
    }

    /// Submit a query without waiting. Dropping the `Pending` abandons the query.
    pub fn ask(&self, query: Query) -> Pending<Reply> {
        let (reply, rx) = oneshot::channel();
        let _ = self.tx.send(Envelope::Query { query, reply });
        Pending { rx }
    }

    pub async fn send(&self, command: Command) -> Result<Ack, MoltError> {
        self.submit(command).wait().await
    }

    pub async fn query(&self, query: Query) -> Result<Reply, MoltError> {
        self.ask(query).wait().await
    }
}

/// The engine's event output, in order.
#[derive(Debug)]
pub struct EventStream {
    rx: mpsc::UnboundedReceiver<Event>,
}

/// The engine end of the event stream.
#[derive(Debug, Clone)]
pub struct EventSender {
    tx: mpsc::UnboundedSender<Event>,
}

impl EventSender {
    /// `false` once the consumer is gone.
    pub fn emit(&self, event: Event) -> bool {
        self.tx.send(event).is_ok()
    }
}

/// A connected event pair. Unbounded on purpose: progress is coalesced at the source
/// (~10 Hz per row), so volume is bounded, and the engine must never block on a slow UI.
pub fn event_channel() -> (EventSender, EventStream) {
    let (tx, rx) = mpsc::unbounded_channel();
    (EventSender { tx }, EventStream { rx })
}

impl EventStream {
    /// `None` after `Stopped` once the engine is gone.
    pub async fn recv(&mut self) -> Option<Event> {
        self.rx.recv().await
    }

    /// For a GUI frame loop: drain what has arrived.
    pub fn try_recv(&mut self) -> Option<Event> {
        self.rx.try_recv().ok()
    }

    pub fn blocking_recv(&mut self) -> Option<Event> {
        self.rx.blocking_recv()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Selection;
    use crate::job::{JobId, Phase};
    use crate::protocol::{Line, decode, encode};
    use molt_core::error::{ChooseAssetReason, RateLimitKind};
    use molt_core::outcome::{AppResult, Outcome};
    use molt_core::status::{AppSnapshot, RowFlags, RowState};
    use molt_core::{AppKey, AppType, Timestamp};

    #[tokio::test]
    async fn handle_round_trips_through_a_stand_in_engine() {
        let (handle, mut inbox) = channel();
        let fake = tokio::spawn(async move {
            while let Some(env) = inbox.recv().await {
                if let Envelope::Command { command, reply } = env {
                    let ack = match command {
                        Command::Check { .. } => Ack::Started {
                            batch: Some(BatchId(1)),
                            jobs: vec![JobId(1), JobId(2)],
                        },
                        _ => Ack::Done,
                    };
                    let _ = reply.send(Ok(ack));
                }
            }
        });
        let ack = handle
            .send(Command::Check {
                apps: Selection::All,
            })
            .await
            .unwrap();
        assert_eq!(
            ack,
            Ack::Started {
                batch: Some(BatchId(1)),
                jobs: vec![JobId(1), JobId(2)]
            }
        );
        drop(handle);
        fake.await.unwrap();
    }

    #[tokio::test]
    async fn a_stopped_engine_is_an_error_not_a_hang() {
        let (handle, inbox) = channel();
        drop(inbox);
        let err = handle.send(Command::OpenLog).await.unwrap_err();
        assert!(matches!(err, MoltError::Internal { .. }));
    }

    #[test]
    fn quit_asks_only_when_more_than_checks_run() {
        use crate::command::QuitImpact;
        let checks_only = QuitImpact {
            checks: 4,
            ..QuitImpact::default()
        };
        assert!(!checks_only.needs_confirmation());
        let installing = QuitImpact {
            installs: 1,
            ..QuitImpact::default()
        };
        assert!(installing.needs_confirmation());
    }

    #[test]
    fn banners_use_u1_kinds() {
        use crate::event::{Banner, SelfUpdatePhase};
        let b = Banner::SelfUpdate {
            version: "1.2.0".into(),
            phase: SelfUpdatePhase::Downloading { percent: 40 },
        };
        let v = serde_json::to_value(&b).unwrap();
        assert_eq!(v["kind"], "selfUpdate");
        assert_eq!(v["phase"]["phase"], "downloading");
        assert_eq!(serde_json::from_value::<Banner>(v).unwrap(), b);
    }

    #[test]
    fn protocol_lines_round_trip() {
        let key: AppKey = "ShareX/ShareX#portable".parse().unwrap();
        let events = vec![
            Event::Hello {
                protocol: protocol::PROTOCOL_VERSION,
                molt_version: "0.1.0".into(),
            },
            Event::AppState {
                app: AppSnapshot {
                    key: key.clone(),
                    state: RowState::ChooseDownload {
                        reason: ChooseAssetReason::PatternMatchesNothing {
                            pattern: "ShareX-*-portable.zip".into(),
                        },
                    },
                    flags: RowFlags {
                        stale: true,
                        ..RowFlags::default()
                    },
                    installed: None,
                    latest: None,
                    releases_behind: None,
                    asset: None,
                    skip_version: None,
                    checked_at: Some(Timestamp(1_765_360_000_000)),
                    notice: None,
                },
            },
            Event::Progress {
                job: JobId(3),
                app: Some(key.clone()),
                phase: Phase::Downloading,
                bytes: 1024,
                total: Some(4096),
            },
            Event::JobFinished {
                job: JobId(3),
                result: AppResult {
                    key: key.clone(),
                    outcome: Outcome::Failed {
                        error: MoltError::RateLimited {
                            limit: RateLimitKind::Primary {
                                reset: Some(Timestamp::from_unix_secs(1_765_363_600)),
                            },
                            authenticated: false,
                        },
                    },
                    from: Some("16.1.0".into()),
                    to: Some("17.0.0".into()),
                    asset: None,
                    verification: None,
                    retyped: None,
                },
            },
            Event::Stopped,
        ];
        for (seq, event) in events.into_iter().enumerate() {
            let line = Line::new(seq as u64, Timestamp(1_765_360_000_000 + seq as i64), event);
            let text = encode(&line);
            assert!(!text.contains('\n'));
            let value: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(value["v"], protocol::PROTOCOL_VERSION);
            assert!(value["event"].is_string());
            assert_eq!(decode(&text).unwrap(), line, "{text}");
        }
    }

    #[test]
    fn protocol_shape_is_stable() {
        let key: AppKey = "a/b#installer".parse().unwrap();
        let line = Line::new(
            7,
            Timestamp(5),
            Event::AppRemoved {
                key: AppKey::new(key.repo.clone(), AppType::Installer),
            },
        );
        assert_eq!(
            encode(&line),
            r#"{"v":1,"seq":7,"at":5,"event":"appRemoved","key":"a/b#installer"}"#
        );
    }
}
