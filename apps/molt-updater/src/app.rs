//! The window's controller, on the UI thread: engine events in, commands out.
//!
//! After every batch of events the rows are worked out again and compared with what the
//! table shows; only the rows that differ are replaced, so nothing flickers or scrolls.

#[path = "activity.rs"]
mod activity;
#[path = "categories.rs"]
mod categories;
#[path = "settings.rs"]
mod settings;
#[path = "view.rs"]
mod view;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use molt_core::assets::ChoiceStatus;
use molt_core::config::{AppDef, AppPatch, AssetPattern, effective_dir, find_category};
use molt_core::status::{AppSnapshot, PrimaryAction, RowState};
use molt_core::{AppKey, AppType, MoltError, RepoRef, Timestamp};
use molt_engine::command::{
    CancelTarget, EngineSnapshot, QuitImpact, Selection, TypeOffer, UpdateScope,
};
use molt_engine::event::{Banner, ToastAction, ToastKind, ToastLevel};
use molt_engine::{Ack, Clock, Command, EngineHandle, Event, Query, Reply, SystemClock};
use molt_import::{ImportPreview, ImportSource};
use molt_store::MoltPaths;
use slint::{ComponentHandle, Model as _, ModelRc, SharedString, VecModel};

use crate::markdown;
use crate::model::{Chip, Column, Line, Model, Scope, one, scope_id};
use crate::text;
use crate::ui::{
    Activity, ActivityRow, Choice, Count, Detail, Dialog, DialogKind, IconFamily, MainWindow, Row,
    StatusRole, Ui,
};
pub use view::save as save_view;

/// `Count.category` of an entry that isn't one; -1 is "No category".
const NOT_A_CATEGORY: i32 = -2;

/// What crosses from the engine's threads to the window.
#[derive(Debug)]
pub enum Message {
    Snapshot(Box<EngineSnapshot>),
    Event(Box<Event>),
    /// The event stream ended.
    Gone,
}

/// What the open dialog does when it is accepted.
#[derive(Debug)]
enum Pending {
    AddApp,
    RemoveToken,
    /// The new portable folder, while installed apps are in the old one.
    MoveRoot(String),
    Import(Box<ImportPreview>),
    CloseApp(AppKey),
    RestoreConfig,
    Quit,
    Choose(AppKey, Vec<AssetPattern>),
    /// With the apps to move into it.
    NewCategory(Vec<AppKey>),
    RenameCategory(String),
}

pub struct App {
    window: slint::Weak<MainWindow>,
    engine: EngineHandle,
    runtime: tokio::runtime::Handle,
    model: Model,
    rows: Rc<VecModel<Row>>,
    lines: Vec<Line>,
    pending: Option<Pending>,
    toast_action: Option<ToastAction>,
    toast_until: Option<Instant>,
    /// Which release the notes on show belong to.
    notes: Option<(AppKey, String)>,
    settings: settings::State,
    categories: categories::State,
    activity: activity::State,
    activity_rows: Rc<VecModel<ActivityRow>>,
    view: view::State,
    quitting: bool,
    ticks: u32,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Run `f` on the window's state. Slint calls back only from its event loop, never from
/// inside a property change made here, so this doesn't nest.
pub fn with<R: Default>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|a| match a.borrow_mut().as_mut() {
        Some(app) => f(app),
        None => R::default(),
    })
}

pub fn install(
    window: &MainWindow,
    engine: EngineHandle,
    runtime: tokio::runtime::Handle,
    paths: MoltPaths,
) {
    settings::install(window);
    categories::install(window);
    activity::install(window);
    let rows = Rc::new(VecModel::default());
    let ui = window.global::<Ui>();
    ui.set_rows(ModelRc::from(rows.clone()));
    let activity_rows = Rc::new(VecModel::default());
    window
        .global::<Activity>()
        .set_rows(ModelRc::from(activity_rows.clone()));
    let view = view::State::load(paths.clone());
    let mut model = Model::default();
    let mut activity = activity::State::default();
    activity.seen = view::restore(window, &view, &mut model);
    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            window: window.as_weak(),
            engine,
            runtime,
            model,
            rows,
            lines: Vec::new(),
            pending: None,
            toast_action: None,
            toast_until: None,
            notes: None,
            settings: settings::State::new(paths),
            categories: categories::State::default(),
            activity,
            activity_rows,
            view,
            quitting: false,
            ticks: 0,
        });
    });

    ui.on_search(|t| {
        with(|a| {
            a.model.query = t.to_string();
            a.render();
        });
    });
    ui.on_select_chip(|i| {
        with(|a| {
            if let Some((chip, _)) = a.model.chips().get(i as usize) {
                a.model.chip = *chip;
            }
            a.render();
        });
    });
    ui.on_select_scope(|i| {
        with(|a| {
            if let Some((scope, ..)) = a.model.scopes().into_iter().nth(i as usize) {
                a.model.scope = scope;
            }
            a.set_activity_open(false);
            a.render();
        });
    });
    ui.on_sort_by(|i| {
        with(|a| {
            a.model.sort_by(column(i));
            a.render();
        });
    });
    ui.on_row_clicked(|i, toggle| with(|a| a.row_clicked(i as usize, toggle)));
    ui.on_row_ticked(|i| with(|a| a.row_clicked(i as usize, true)));
    ui.on_row_action(|i| {
        with(|a| {
            if let Some(Line::App(key)) = a.lines.get(i as usize).cloned() {
                a.primary(&key);
            }
        });
    });
    ui.on_move_cursor(|d| with(|a| a.move_cursor(d)));
    ui.on_cursor_action(|| {
        with(|a| {
            if let Some(key) = a.model.cursor.clone() {
                a.primary(&key);
            }
        });
    });
    ui.on_check(|| {
        with(|a| {
            if !a.model.check_targets().is_empty() {
                a.send(a.model.check_command());
            }
        });
    });
    ui.on_update(|| {
        with(|a| {
            if !a.model.update_targets().is_empty() {
                a.send(a.model.update_command());
            }
        });
    });
    ui.on_install(|| with(|a| a.send(a.model.install_command())));
    ui.on_cancel_all(|| {
        with(|a| {
            a.send(Command::Cancel {
                target: CancelTarget::All,
            })
        });
    });
    ui.on_detail_action(|what| with(|a| a.detail_action(&what)));
    ui.on_web_link(|url| url.starts_with("https://") || url.starts_with("http://"));
    ui.on_banner_clicked(|| with(App::banner_clicked));
    ui.on_toast_clicked(|| with(App::toast_clicked));
    ui.on_toast_closed(|| with(App::close_toast));
    ui.on_add_app(|| with(App::ask_add_app));
    ui.on_import(|| with(App::ask_import));
    ui.on_token(|| with(|a| a.open_settings(settings::GITHUB)));
    ui.on_reload_config(|| with(|a| a.send(Command::ReloadConfig)));
    ui.on_restore_config(|| {
        with(|a| {
            a.ask(
                Pending::RestoreConfig,
                confirm(
                    "Restore the last backup?",
                    "Molt goes back to the last good copy of your app list. The broken file is kept beside it.",
                    "Restore",
                ),
            );
        });
    });
    ui.on_dialog_accept(|text, portable| with(|a| a.accept(&text, portable)));
    ui.on_dialog_alt(|| with(App::accept_alt));
    ui.on_dialog_cancel(|| with(App::close_dialog));
    ui.on_choose(|i| with(|a| a.choose(i as usize)));
    ui.on_about(|| {
        with(|a| {
            a.show_dialog(Dialog {
                kind: DialogKind::About,
                title: concat!("Molt Updater ", env!("CARGO_PKG_VERSION")).into(),
                body: "Keeps apps up to date from their GitHub releases.".into(),
                ..Dialog::default()
            });
        });
    });
    ui.on_quit(|| with(App::ask_quit));
    window.window().on_close_requested(|| {
        with(App::ask_quit);
        slint::CloseRequestResponse::KeepWindowShown
    });
}

/// Take a batch of messages from the engine, in order.
pub fn receive(batch: Vec<Message>) {
    with(|a| {
        for m in batch {
            match m {
                Message::Snapshot(s) => {
                    a.model.load(*s);
                    a.load_activity();
                }
                Message::Event(e) => a.event(*e),
                Message::Gone => {
                    if !a.quitting {
                        a.show_dialog(Dialog {
                            kind: DialogKind::Busy,
                            title: "Molt stopped working".into(),
                            body: "Something went wrong inside Molt. Quit and open it again; anything half done is put right at the next start.".into(),
                            ..Dialog::default()
                        });
                    }
                    a.quitting = true;
                }
            }
        }
        a.render();
    });
}

/// Once a second: countdowns, ages, and the toast's time on screen.
pub fn tick() {
    with(|a| {
        if a.toast_until.is_some_and(|t| t <= Instant::now()) {
            a.close_toast();
        }
        a.keep_view();
        a.ticks += 1;
        if a.model.jobs().waiting > 0 || a.ticks.is_multiple_of(30) {
            a.render();
        }
    });
}

/// Replace only the rows that differ, so that the list neither flickers nor scrolls.
fn update_rows<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if rows.len() != model.row_count() {
        return model.set_vec(rows);
    }
    for (i, row) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
}

/// As `Ui.sort-column` numbers them.
const SORT_COLUMNS: [Column; 4] = [
    Column::Name,
    Column::Owner,
    Column::Status,
    Column::Released,
];

fn column(i: i32) -> Option<Column> {
    SORT_COLUMNS.get(usize::try_from(i).ok()?).copied()
}

fn now() -> Timestamp {
    SystemClock.now()
}

fn confirm(title: &str, body: &str, ok: &str) -> Dialog {
    Dialog {
        kind: DialogKind::Confirm,
        title: title.into(),
        body: body.into(),
        ok: ok.into(),
        ..Dialog::default()
    }
}

/// The icon family and colour role of a state (row-states.md §2).
fn look(state: &RowState) -> (IconFamily, StatusRole) {
    use IconFamily as F;
    use RowState as S;
    use StatusRole as R;
    match state {
        S::Loading => (F::Spinner, R::Muted),
        S::NotChecked => (F::Idle, R::Muted),
        S::NotInstalled => (F::Idle, R::Warning),
        S::WaitingGithub { .. } => (F::Queued, R::Warning),
        S::Queued { .. } => (F::Queued, R::Muted),
        S::Downloading => (F::Progress, R::Working),
        S::WaitingInstaller { .. } => (F::Hourglass, R::Working),
        S::Checking
        | S::ClosingApp
        | S::Verifying { .. }
        | S::Installing { .. }
        | S::Moving { .. } => (F::Spinner, R::Working),
        S::Current | S::Updated | S::Installed => (F::Check, R::Success),
        S::UpdateAvailable => (F::Update, R::Info),
        S::AvailableToInstall => (F::Download, R::Info),
        S::Skipped => (F::Skip, R::Muted),
        S::Paused => (F::Pause, R::Muted),
        S::Failed { .. } | S::BadToken { .. } | S::RepoMissing | S::NoReleases { .. } => {
            (F::Error, R::Danger)
        }
        S::AppRunning { .. }
        | S::ChooseDownload { .. }
        | S::RateLimited { .. }
        | S::TypeUnavailable { .. }
        | S::InstallerUnfinished
        | S::FinishByHand => (F::Attention, R::Warning),
    }
}

impl App {
    // ---- talking to the engine -------------------------------------------------------------

    /// Send a command; a refusal is shown as a toast.
    fn send(&self, command: Command) {
        self.send_then(command, |_, _| {});
    }

    fn send_then(&self, command: Command, done: impl FnOnce(&mut App, Ack) + Send + 'static) {
        // Submitted here, not in the task, so commands arrive in the order they were given.
        let reply = self.engine.submit(command);
        self.runtime.spawn(async move {
            let result = reply.wait().await;
            let _ = slint::invoke_from_event_loop(move || {
                with(|a| match result {
                    Ok(ack) => done(a, ack),
                    Err(e) => a.toast(&text::long(&e), ToastLevel::Error, None),
                });
            });
        });
    }

    fn query(
        &self,
        query: Query,
        done: impl FnOnce(&mut App, Result<Reply, MoltError>) + Send + 'static,
    ) {
        let reply = self.engine.ask(query);
        self.runtime.spawn(async move {
            let result = reply.wait().await;
            let _ = slint::invoke_from_event_loop(move || with(|a| done(a, result)));
        });
    }

    fn event(&mut self, event: Event) {
        match &event {
            Event::Toast { toast } => {
                self.engine_toast(&toast.kind, toast.level, toast.action.clone());
            }
            // Close & retry gave up: the engine puts the row back without a word.
            Event::AppState { app }
                if !app.state.is_working()
                    && self
                        .model
                        .apps
                        .get(&app.key)
                        .is_some_and(|old| old.state == RowState::ClosingApp) =>
            {
                let name = &app.key.repo.repo;
                self.toast(
                    &format!("{name} is still running. Close it yourself, then retry."),
                    ToastLevel::Warning,
                    None,
                );
            }
            Event::Activity { entry } => self.new_activity(entry),
            Event::ShuttingDown { installs } if *installs > 0 => {
                self.show_dialog(Dialog {
                    kind: DialogKind::Busy,
                    title: format!(
                        "Finishing {}…",
                        text::plural(*installs as usize, "install", "installs")
                    )
                    .into(),
                    body: "Molt closes by itself when it's done.".into(),
                    ..Dialog::default()
                });
            }
            Event::Stopped => {
                self.quitting = true;
                let _ = slint::quit_event_loop();
            }
            _ => {}
        }
        self.model.apply(&event);
    }

    // ---- what the user does ----------------------------------------------------------------

    fn row_clicked(&mut self, i: usize, toggle: bool) {
        match self.lines.get(i).cloned() {
            Some(Line::Group { scope, .. }) => {
                let id = scope_id(&scope).to_owned();
                if !self.model.collapsed.remove(&id) {
                    self.model.collapsed.insert(id);
                }
            }
            Some(Line::App(key)) => {
                if toggle {
                    if !self.model.ticked.remove(&key) {
                        self.model.ticked.insert(key.clone());
                    }
                } else {
                    self.model.ticked.clear();
                }
                self.model.cursor = Some(key);
            }
            None => {}
        }
        self.render();
    }

    /// Move the highlight by `delta` apps; returns its row, or -1.
    fn move_cursor(&mut self, delta: i32) -> i32 {
        let apps: Vec<(usize, &AppKey)> = self
            .lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| match l {
                Line::App(k) => Some((i, k)),
                Line::Group { .. } => None,
            })
            .collect();
        if apps.is_empty() {
            return -1;
        }
        let at = apps
            .iter()
            .position(|(_, k)| Some(*k) == self.model.cursor.as_ref());
        let to = match at {
            Some(at) => (at as i64 + i64::from(delta)).clamp(0, apps.len() as i64 - 1) as usize,
            None => 0,
        };
        let (row, key) = (apps[to].0, apps[to].1.clone());
        self.model.cursor = Some(key);
        self.render();
        row as i32
    }

    fn primary(&mut self, key: &AppKey) {
        let Some(app) = self.model.apps.get(key) else {
            return;
        };
        let check = || Command::Check {
            apps: Selection::Apps(vec![key.clone()]),
        };
        match app.state.primary_action(app.present(), true) {
            Some(PrimaryAction::Check | PrimaryAction::ChangeRepo) => self.send(check()),
            Some(PrimaryAction::Install) => self.send(one(key, UpdateScope::InstallMissing)),
            Some(PrimaryAction::Update) => self.send(one(key, UpdateScope::UpdatesOnly)),
            Some(PrimaryAction::Cancel) => self.send(Command::Cancel {
                target: CancelTarget::App(key.clone()),
            }),
            Some(PrimaryAction::Open) => self.send(Command::LaunchApp { key: key.clone() }),
            Some(PrimaryAction::Retry) => self.send(self.model.retry_command(key)),
            Some(PrimaryAction::CloseAndRetry) => {
                let name = &key.repo.repo;
                self.ask(
                    Pending::CloseApp(key.clone()),
                    confirm(
                        &format!("Close {name} and update it?"),
                        &format!(
                            "{name} will be asked to close. Unsaved work in {name} may be lost."
                        ),
                        "Close and update",
                    ),
                );
            }
            Some(PrimaryAction::Choose) => self.ask_choose(key.clone()),
            Some(PrimaryAction::FixToken) => self.open_settings(settings::GITHUB),
            Some(PrimaryAction::SwitchType { to }) => self.edit(
                key,
                AppPatch {
                    app_type: Some(to),
                    ..AppPatch::default()
                },
            ),
            Some(PrimaryAction::Busy { .. }) | None => {}
        }
    }

    fn edit(&self, key: &AppKey, patch: AppPatch) {
        self.send(Command::EditApp {
            key: key.clone(),
            patch,
        });
    }

    fn detail_action(&mut self, what: &str) {
        let Some(key) = self.model.cursor.clone() else {
            return;
        };
        let Some(app) = self.model.apps.get(&key) else {
            return;
        };
        match what {
            "primary" => self.primary(&key),
            "skip" => {
                let tag = match app.state {
                    RowState::Skipped => None,
                    _ => app.latest.as_ref().map(|l| l.tag.clone()),
                };
                self.send(Command::SkipVersion { key, tag });
            }
            "pause" => self.send(Command::SetPaused {
                paused: !app.flags.paused,
                key,
            }),
            "beta" => self.edit(
                &key,
                AppPatch {
                    prerelease: Some(!app.flags.beta),
                    ..AppPatch::default()
                },
            ),
            "open" => self.send(Command::LaunchApp { key }),
            "folder" => self.send(Command::OpenFolder { key }),
            "page" => self.send(Command::OpenReleasePage { key }),
            "choose" => self.ask_choose(key),
            "activity" => self.show_activity_of(key),
            "dismiss" => self.send(Command::DismissNotice { key }),
            "stop-tracking" => self.send(Command::RemoveApps { keys: vec![key] }),
            _ => {}
        }
    }

    fn banner_clicked(&mut self) {
        match self.model.banners.first() {
            Some(Banner::RateLimited { .. } | Banner::BadToken { .. }) => {
                self.open_settings(settings::GITHUB)
            }
            Some(Banner::PortableFolderUnset { .. }) => self.pick_root(),
            Some(Banner::CheckSuggested { .. }) => self.send(Command::Check {
                apps: Selection::All,
            }),
            Some(Banner::ConfigInvalid { .. }) => self.send(Command::ReloadConfig),
            _ => {}
        }
    }

    // ---- dialogs ----------------------------------------------------------------------------

    fn ui(&self, f: impl FnOnce(Ui<'_>)) {
        if let Some(w) = self.window.upgrade() {
            f(w.global::<Ui>());
        }
    }

    fn show_dialog(&self, dialog: Dialog) {
        self.ui(|ui| {
            ui.set_dialog_error(SharedString::new());
            ui.set_dialog_busy(false);
            ui.set_dialog(dialog);
        });
    }

    fn ask(&mut self, pending: Pending, dialog: Dialog) {
        self.pending = Some(pending);
        self.show_dialog(dialog);
    }

    fn close_dialog(&mut self) {
        if !self.quitting {
            self.pending = None;
            self.show_dialog(Dialog::default());
        }
    }

    fn dialog_error(&self, message: &str) {
        self.ui(|ui| {
            ui.set_dialog_busy(false);
            ui.set_dialog_error(message.into());
        });
    }

    fn ask_add_app(&mut self) {
        self.ask(
            Pending::AddApp,
            Dialog {
                kind: DialogKind::Prompt,
                title: "Add app".into(),
                body: match &self.model.scope {
                    Scope::Category(c) => {
                        format!(
                            "Paste the app's GitHub address, or type owner/repo. It goes in {c}."
                        )
                    }
                    _ => "Paste the app's GitHub address, or type owner/repo.".into(),
                }
                .into(),
                placeholder: "owner/repo".into(),
                ok: "Add".into(),
                ask_type: true,
                ..Dialog::default()
            },
        );
    }

    fn ask_import(&mut self) {
        self.query(Query::FindImportSources, |a, r| match r {
            Ok(Reply::ImportSources(sources)) => match sources.into_iter().next() {
                Some(source) => a.preview_import(source),
                None => a.toast(
                    "No git-updater settings were found on this computer.",
                    ToastLevel::Info,
                    None,
                ),
            },
            Ok(_) => {}
            Err(e) => a.toast(&text::long(&e), ToastLevel::Error, None),
        });
    }

    fn preview_import(&mut self, source: ImportSource) {
        self.query(Query::ImportPreview { source }, |a, r| match r {
            Ok(Reply::ImportPreview(p)) => a.confirm_import(p),
            Ok(_) => {}
            Err(e) => a.toast(&text::long(&e), ToastLevel::Error, None),
        });
    }

    fn confirm_import(&mut self, p: Box<ImportPreview>) {
        let new = p.apps.iter().filter(|a| !a.already_present).count();
        if new == 0 {
            self.toast(
                "Everything in git-updater is already here.",
                ToastLevel::Info,
                None,
            );
            return;
        }
        let mut body = format!(
            "From {}.\n\nMolt copies the list and leaves git-updater's files alone. Nothing is installed or moved.",
            p.source.config_file.display()
        );
        if !p.skipped.is_empty() {
            let names: Vec<&str> = p
                .skipped
                .iter()
                .map(|s| s.label.as_deref().unwrap_or(&s.at))
                .collect();
            body += &format!("\n\nCan't be imported: {}.", names.join(", "));
        }
        if p.token_reentry_needed {
            body += "\n\nYour GitHub token can't be copied. You can enter it again afterwards.";
        }
        let title = format!("Import {}?", text::plural(new, "app", "apps"));
        self.ask(Pending::Import(p), confirm(&title, &body, "Import"));
    }

    fn ask_choose(&mut self, key: AppKey) {
        self.query(Query::AssetChoices { key: key.clone() }, move |a, r| {
            let c = match r {
                Ok(Reply::AssetChoices(c)) => c,
                Ok(_) => return,
                Err(e) => return a.toast(&text::long(&e), ToastLevel::Error, None),
            };
            let choices: Vec<Choice> = c
                .choices
                .iter()
                .map(|x| Choice {
                    name: x.name.as_str().into(),
                    note: format!(
                        "{:.1} MB{}",
                        x.size as f64 / 1_048_576.0,
                        match x.status {
                            ChoiceStatus::Ok if x.auto => " · Molt's pick",
                            ChoiceStatus::Ok => " · fits this computer",
                            ChoiceStatus::Unknown => " · Molt can't tell if it fits",
                            ChoiceStatus::Rejected => " · looks wrong for this computer",
                            ChoiceStatus::OtherType => " · the other package type",
                        }
                    )
                    .into(),
                    current: c.current.as_ref() == Some(&x.name),
                })
                .collect();
            let patterns = c.choices.into_iter().map(|x| x.pattern).collect();
            a.ui(|ui| ui.set_choices(ModelRc::new(VecModel::from(choices))));
            a.ask(
                Pending::Choose(key.clone(), patterns),
                Dialog {
                    kind: DialogKind::Chooser,
                    title: format!("Choose a download for {}", key.repo.repo).into(),
                    body: format!(
                        "Files in {}. Molt remembers your choice for later releases.",
                        c.tag
                    )
                    .into(),
                    ok: if c.pattern.is_some() {
                        "Pick automatically".into()
                    } else {
                        SharedString::new()
                    },
                    ..Dialog::default()
                },
            );
        });
    }

    fn choose(&mut self, i: usize) {
        if let Some(Pending::Choose(key, patterns)) = &self.pending
            && let Some(p) = patterns.get(i)
        {
            self.edit(
                key,
                AppPatch {
                    asset: Some(Some(p.clone())),
                    ..AppPatch::default()
                },
            );
        }
        self.close_dialog();
    }

    fn accept(&mut self, typed: &str, portable: bool) {
        let typed = typed.trim().to_owned();
        match self.pending.take() {
            Some(Pending::AddApp) => {
                self.pending = Some(Pending::AddApp);
                self.add_app(&typed, portable);
            }
            Some(Pending::RemoveToken) => {
                self.close_dialog();
                self.remove_token();
            }
            Some(Pending::MoveRoot(root)) => {
                self.close_dialog();
                self.set_root(root, true);
            }
            Some(Pending::Import(preview)) => {
                self.close_dialog();
                self.send(Command::Import { preview });
            }
            Some(Pending::CloseApp(key)) => {
                self.close_dialog();
                self.send(Command::CloseApp { key, force: false });
            }
            Some(Pending::RestoreConfig) => {
                self.close_dialog();
                self.send(Command::RestoreConfigBackup);
            }
            Some(Pending::Choose(key, _)) => {
                self.close_dialog();
                self.edit(
                    &key,
                    AppPatch {
                        asset: Some(None),
                        ..AppPatch::default()
                    },
                );
            }
            Some(Pending::NewCategory(apps)) => self.create_category(typed, apps),
            Some(Pending::RenameCategory(old)) => self.rename_category(old, typed),
            Some(Pending::Quit) => self.quit(),
            None => self.close_dialog(),
        }
    }

    /// The dialog's second answer.
    fn accept_alt(&mut self) {
        if let Some(Pending::MoveRoot(root)) = self.pending.take() {
            self.set_root(root, false);
        }
        self.close_dialog();
    }

    /// Close the dialog when the command is accepted, or show in it why it wasn't.
    fn finish_dialog(&self, reply: molt_engine::Pending<Ack>) {
        self.runtime.spawn(async move {
            let result = reply.wait().await;
            let _ = slint::invoke_from_event_loop(move || {
                with(|a| match result {
                    Ok(_) => a.close_dialog(),
                    Err(e) => a.dialog_error(&text::long(&e)),
                });
            });
        });
    }

    fn add_app(&mut self, typed: &str, portable: bool) {
        let Some(repo) = parse_repo(typed) else {
            return self.dialog_error("That isn't a GitHub address or owner/repo.");
        };
        self.ui(|ui| {
            ui.set_dialog_error(SharedString::new());
            ui.set_dialog_busy(true);
        });
        let query = Query::Validate {
            repo,
            query: Default::default(),
        };
        self.query(query, move |a, r| {
            // Cancelled while GitHub answered.
            if !matches!(a.pending, Some(Pending::AddApp)) {
                return;
            }
            let p = match r {
                Ok(Reply::Validate(p)) => p,
                Ok(_) => return,
                Err(e) => return a.dialog_error(&text::long(&e)),
            };
            let (want, offer, other) = if portable {
                (AppType::Portable, &p.portable, &p.installer)
            } else {
                (AppType::Installer, &p.installer, &p.portable)
            };
            if matches!(offer, TypeOffer::NotPublished) {
                let name = text::type_name(want.other());
                return a.dialog_error(&if matches!(other, TypeOffer::NotPublished) {
                    format!(
                        "{} publishes nothing Molt can install on this computer.",
                        p.repo
                    )
                } else {
                    format!(
                        "{} publishes only the other kind for this computer. Choose {name}.",
                        p.repo
                    )
                });
            }
            let mut def = AppDef::new(p.repo.clone(), want);
            // Added while looking at a category: it goes there.
            if let Scope::Category(c) = &a.model.scope {
                def.category = Some(c.clone());
            }
            let key = def.key();
            a.model.cursor = Some(key);
            let reply = a.engine.submit(Command::AddApp {
                def: Box::new(def),
                install: false,
            });
            a.finish_dialog(reply);
        });
    }

    // ---- quitting -----------------------------------------------------------------------------

    fn ask_quit(&mut self) {
        if self.quitting {
            // The engine is gone, or quitting is already under way and shown.
            if self.engine_gone() {
                let _ = slint::quit_event_loop();
            }
            return;
        }
        self.query(Query::QuitImpact, |a, r| match r {
            Ok(Reply::QuitImpact(q)) if q.needs_confirmation() => {
                let ok = if q.installs > 0 {
                    "Quit when installs finish"
                } else {
                    "Quit"
                };
                a.ask(Pending::Quit, confirm("Quit Molt?", &quit_body(&q), ok));
            }
            Ok(_) => a.quit(),
            Err(_) => {
                let _ = slint::quit_event_loop();
            }
        });
    }

    fn engine_gone(&self) -> bool {
        self.window
            .upgrade()
            .is_some_and(|w| w.global::<Ui>().get_dialog().title == "Molt stopped working")
    }

    /// Installs that are running finish first; `Stopped` then ends the event loop.
    fn quit(&mut self) {
        self.quitting = true;
        self.pending = None;
        self.show_dialog(Dialog {
            kind: DialogKind::Busy,
            title: "Closing…".into(),
            ..Dialog::default()
        });
        self.send(Command::Shutdown);
    }

    // ---- toasts -------------------------------------------------------------------------------

    fn toast(&mut self, message: &str, level: ToastLevel, action: Option<ToastAction>) {
        let label = match &action {
            Some(ToastAction::Undo { .. }) => "Undo",
            Some(ToastAction::Retry { .. }) => "Retry",
            Some(ToastAction::AddToken) => "Add a token…",
            Some(ToastAction::Show { .. }) => "Show",
            Some(ToastAction::OpenFolder { .. }) => "Open folder",
            Some(ToastAction::ViewActivity { .. }) => "View",
            None => "",
        };
        let (family, role) = match level {
            ToastLevel::Info => (IconFamily::Check, StatusRole::Info),
            ToastLevel::Success => (IconFamily::Check, StatusRole::Success),
            ToastLevel::Warning => (IconFamily::Attention, StatusRole::Warning),
            ToastLevel::Error => (IconFamily::Error, StatusRole::Danger),
        };
        self.ui(|ui| {
            ui.set_toast_family(family);
            ui.set_toast_role(role);
            ui.set_toast_action(label.into());
            ui.set_toast(message.into());
        });
        // Longer when there is something to press or to act on.
        let secs = if label.is_empty() && level != ToastLevel::Error {
            6
        } else {
            12
        };
        self.toast_action = action;
        self.toast_until = Some(Instant::now() + Duration::from_secs(secs));
    }

    fn close_toast(&mut self) {
        self.toast_action = None;
        self.toast_until = None;
        self.ui(|ui| ui.set_toast(SharedString::new()));
    }

    fn toast_clicked(&mut self) {
        match self.toast_action.take() {
            Some(ToastAction::Undo { undo }) => {
                // It may be the clearing of Activity.
                self.send_then(Command::Undo { expect: Some(undo) }, |a, _| {
                    a.load_activity();
                });
            }
            Some(ToastAction::Retry { app }) => self.send(self.model.retry_command(&app)),
            Some(ToastAction::AddToken) => self.open_settings(settings::GITHUB),
            Some(ToastAction::Show { app }) => {
                self.model.cursor = Some(app);
                self.render();
            }
            Some(ToastAction::OpenFolder { app }) => self.send(Command::OpenFolder { key: app }),
            Some(ToastAction::ViewActivity { .. }) => self.show_latest_activity(),
            None => {}
        }
        self.close_toast();
    }

    fn engine_toast(&mut self, kind: &ToastKind, level: ToastLevel, action: Option<ToastAction>) {
        use molt_core::status::Operation;
        let names = |apps: &[AppKey]| {
            let shown: Vec<&str> = apps.iter().take(3).map(|k| k.repo.repo.as_str()).collect();
            match apps.len() {
                0..=3 => shown.join(", "),
                n => format!("{} and {} others", shown.join(", "), n - 3),
            }
        };
        let message = match kind {
            ToastKind::BatchFinished { op, counts: c } => {
                let mut parts = Vec::new();
                for (n, word) in [
                    (c.updated, "updated"),
                    (c.installed, "installed"),
                    (c.waiting, "waiting for their installer"),
                    (c.available, "to update or install"),
                    (c.current, "up to date"),
                    (c.failed, "failed"),
                    (c.cancelled, "cancelled"),
                ] {
                    if n > 0 {
                        parts.push(format!("{n} {word}"));
                    }
                }
                match (op, parts.is_empty()) {
                    (Operation::Check, true) => "Nothing was checked.".into(),
                    (Operation::Check, false) => format!("Checked: {}.", parts.join(", ")),
                    (_, true) => "Nothing to update.".into(),
                    (_, false) => format!("{}.", parts.join(", ")),
                }
            }
            ToastKind::StoppedTracking { apps } => {
                format!(
                    "Stopped tracking {}. The files are still there.",
                    names(apps)
                )
            }
            ToastKind::CategoryRemoved { name } => format!("Removed the {name} category."),
            ToastKind::Retyped { to, notice, .. } => {
                format!("{}: {}.", to.repo.repo, notice.note())
            }
            ToastKind::NeedsChoice { apps } => {
                format!("{}: choose which download to use.", names(apps))
            }
            ToastKind::RunStopped { error } | ToastKind::Refused { error } => text::long(error),
            ToastKind::Relocated { apps } => {
                // Said only when they all went to one place.
                let mut to = apps.iter().map(|k| {
                    let dir = effective_dir(&self.model.config, self.model.def(k)?)?;
                    Some(std::path::Path::new(&dir).parent()?.to_owned())
                });
                match to.next().flatten() {
                    Some(dir) if to.all(|d| d.as_ref() == Some(&dir)) => {
                        format!("Moved {} to {}.", names(apps), dir.display())
                    }
                    _ => format!("Moved {}.", names(apps)),
                }
            }
            ToastKind::Imported { apps, skipped } => {
                let mut s = format!("Imported {}.", text::plural(*apps as usize, "app", "apps"));
                if *skipped > 0 {
                    s += &format!(" {skipped} couldn't be imported.");
                }
                s
            }
            ToastKind::TokenSaved { quota } => format!(
                "Token saved. GitHub allows {} requests an hour.",
                quota.limit
            ),
        };
        self.toast(&message, level, action);
    }

    // ---- drawing --------------------------------------------------------------------------------

    fn render(&mut self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let ui = window.global::<Ui>();
        let now = now();
        self.model.settle();
        let sort = self.model.sort;
        ui.set_sort_column(sort.map_or(-1, |s| {
            let at = SORT_COLUMNS.iter().position(|c| *c == s.column);
            at.map_or(-1, |i| i as i32)
        }));
        ui.set_sort_reversed(sort.is_some_and(|s| s.reversed));
        ui.set_sort_outdated(self.model.sort_outdated());
        self.lines = self.model.lines();
        let rows: Vec<Row> = self.lines.iter().map(|l| self.row(l, now)).collect();
        if rows.len() == self.rows.row_count() {
            update_rows(&self.rows, rows);
        } else {
            if self.model.dragging {
                self.drop_drag(&window);
            }
            self.rows.set_vec(rows);
        }

        let chips = self.model.chips();
        ui.set_chip(
            chips
                .iter()
                .position(|(c, _)| *c == self.model.chip)
                .map_or(0, |i| i as i32),
        );
        replace(
            ui.get_chips(),
            chips
                .iter()
                .map(|(c, n)| Count {
                    label: c.label().into(),
                    count: *n as i32,
                    updates: 0,
                    category: NOT_A_CATEGORY,
                })
                .collect(),
            |m| ui.set_chips(m),
        );
        let scopes = self.model.scopes();
        ui.set_scope(
            scopes
                .iter()
                .position(|(s, ..)| *s == self.model.scope)
                .map_or(0, |i| i as i32),
        );
        replace(
            ui.get_scopes(),
            scopes
                .iter()
                .map(|(s, n, u)| Count {
                    label: scope_name(s).into(),
                    count: *n as i32,
                    updates: *u as i32,
                    category: match s {
                        Scope::All => NOT_A_CATEGORY,
                        Scope::Uncategorised => -1,
                        Scope::Category(c) => {
                            let mut all = self.model.config.categories.iter();
                            all.position(|x| x.name == *c)
                                .map_or(NOT_A_CATEGORY, |i| i as i32)
                        }
                    },
                })
                .collect(),
            |m| ui.set_scopes(m),
        );
        ui.set_has_categories(!self.model.config.categories.is_empty());

        self.render_activity();
        self.render_toolbar(&ui);
        self.render_empty(&ui);
        self.render_banner(&ui, now);
        self.render_status(&ui, now);
        self.render_detail(&ui, now);
        self.render_settings(&window, now);
    }

    fn render_toolbar(&self, ui: &Ui<'_>) {
        ui.set_query(self.model.query.as_str().into());
        let suffix = if self.model.has_selection() {
            " selected"
        } else {
            ""
        };
        let n = self.model.check_targets().len();
        ui.set_check_label(
            if !self.model.filtered() && !self.model.has_selection() {
                "Check all".into()
            } else if n == 0 {
                "Check".into()
            } else {
                format!("Check {n}{suffix}")
            }
            .into(),
        );
        ui.set_check_enabled(n > 0);
        let n = self.model.update_targets().len();
        ui.set_update_label(
            if n > 0 {
                format!("Update {n}{suffix}")
            } else {
                "Update".into()
            }
            .into(),
        );
        ui.set_update_enabled(n > 0);
        let n = self.model.install_targets().len();
        ui.set_install_label(
            if n > 0 {
                format!("Install {n}{suffix}")
            } else {
                String::new()
            }
            .into(),
        );
    }

    fn render_empty(&self, ui: &Ui<'_>) {
        let m = &self.model;
        let broken = m.config_error.is_some() && m.apps.is_empty();
        let first = m.ready && !broken && m.config.apps.is_empty();
        ui.set_config_broken(broken);
        ui.set_first_run(first);
        let (title, body) = if let (true, Some(e)) = (broken, &m.config_error) {
            (
                "Molt can't read your app list".into(),
                format!("config.json has a mistake: {e}. Your apps are untouched."),
            )
        } else if !m.ready {
            (String::new(), String::new())
        } else if first {
            (
                "No apps yet".into(),
                "Add an app from its GitHub page, or import your list from git-updater.".into(),
            )
        } else if !m.query.trim().is_empty() {
            (
                format!("No apps match \"{}\"", m.query.trim()),
                String::new(),
            )
        } else {
            (
                match m.chip {
                    Chip::Updates => "Everything here is up to date",
                    Chip::Failed => "Nothing has failed",
                    Chip::NotInstalled => "Every app here is installed",
                    Chip::Held => "No paused or skipped apps",
                    Chip::All => "No apps in this category",
                }
                .into(),
                String::new(),
            )
        };
        ui.set_empty_title(title.into());
        ui.set_empty_body(body.into());
    }

    fn render_banner(&mut self, ui: &Ui<'_>, now: Timestamp) {
        // Highest priority first (main-window.md §3); the click acts on the first one.
        self.model.banners.sort_by_key(|b| match b {
            Banner::ConfigInvalid { .. } => 1,
            Banner::SelfUpdateMismatch { .. } => 2,
            Banner::BadToken { .. } => 3,
            Banner::RateLimited { .. } => 4,
            Banner::PortableFolderUnset { .. } => 5,
            Banner::UpdateLocked { .. } => 6,
            Banner::SelfUpdate { .. } => 7,
            Banner::CheckSuggested { .. } => 8,
        });
        let (message, role, action) = match self.model.banners.first() {
            None => (String::new(), StatusRole::Info, ""),
            Some(b) => match b {
                Banner::ConfigInvalid { error } => (
                    format!(
                        "config.json has a mistake, so Molt is using the last good version: {error}"
                    ),
                    StatusRole::Danger,
                    "Try again",
                ),
                Banner::SelfUpdateMismatch { expected, running } => (
                    format!("Molt tried to update to {expected} but is running {running}."),
                    StatusRole::Danger,
                    "",
                ),
                Banner::BadToken { .. } => (
                    "GitHub rejected your token, so Molt stopped checking. Replace it.".into(),
                    StatusRole::Danger,
                    "Fix token…",
                ),
                Banner::RateLimited {
                    throttled: true, ..
                } => (
                    "GitHub asked Molt to slow down. Checks continue by themselves.".into(),
                    StatusRole::Warning,
                    "",
                ),
                Banner::RateLimited {
                    reset,
                    authenticated,
                    ..
                } => (
                    format!(
                        "GitHub's rate limit is used up. Checks resume {}.",
                        reset.map_or("by themselves".into(), |t| format!(
                            "in {}",
                            text::countdown(t, now)
                        ))
                    ),
                    StatusRole::Warning,
                    if *authenticated { "" } else { "Add a token…" },
                ),
                Banner::PortableFolderUnset { apps } => (
                    format!(
                        "Choose a folder for portable apps. {} can't be installed or updated until you do.",
                        text::plural(*apps as usize, "app", "apps")
                    ),
                    StatusRole::Warning,
                    "Choose folder…",
                ),
                Banner::UpdateLocked { .. } => (
                    "Another Molt is updating apps. Updates here start when it finishes.".into(),
                    StatusRole::Info,
                    "",
                ),
                Banner::SelfUpdate { version, .. } => (
                    format!("Molt Updater {version} is available on GitHub."),
                    StatusRole::Accent,
                    "",
                ),
                Banner::CheckSuggested { apps, after_import } => (
                    if *after_import {
                        format!("Check the {apps} imported apps now?")
                    } else {
                        format!("Check all {apps} apps for updates now?")
                    },
                    StatusRole::Info,
                    "Check all",
                ),
            },
        };
        ui.set_banner(message.into());
        ui.set_banner_role(role);
        ui.set_banner_action(action.into());
    }

    fn render_status(&self, ui: &Ui<'_>, now: Timestamp) {
        let n = self.model.jobs();
        let parts: Vec<String> = [
            (n.checking, "Checking {n}"),
            (n.waiting, "{n} waiting for GitHub"),
            (n.updating, "Updating {n}"),
            (n.moving, "Moving {n}"),
            (n.queued, "{n} queued"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, words)| words.replace("{n}", &n.to_string()))
        .collect();
        ui.set_can_cancel(self.model.apps.values().any(|a| a.state.is_cancellable()));
        ui.set_jobs(parts.join(" · ").into());
        ui.set_quota(
            match self.model.quota {
                Some(q) => format!("GitHub: {} of {} left", q.remaining, q.limit),
                None => "GitHub token…".into(),
            }
            .into(),
        );
        let oldest = self
            .model
            .apps
            .values()
            .filter_map(|a| a.checked_at)
            .min_by_key(|t| t.0);
        ui.set_checked(
            oldest
                .map_or(String::new(), |t| format!("Checked {}", text::ago(t, now)))
                .into(),
        );
    }

    fn row(&self, line: &Line, now: Timestamp) -> Row {
        let key = match line {
            Line::Group {
                scope,
                apps,
                updates,
                collapsed,
            } => {
                let mut summary = text::plural(*apps, "app", "apps");
                if *updates > 0 {
                    summary += &format!(" · {}", text::plural(*updates, "update", "updates"));
                }
                let folder = match scope {
                    Scope::Category(c) => {
                        find_category(&self.model.config, c).map(|c| c.dir.clone())
                    }
                    _ => self.model.config.portable_root.clone(),
                };
                return Row {
                    header: true,
                    title: scope_name(scope).to_uppercase().into(),
                    summary: summary.into(),
                    folder: folder.unwrap_or_default().into(),
                    collapsed: *collapsed,
                    ..Row::default()
                };
            }
            Line::App(key) => key,
        };
        let Some(app) = self.model.apps.get(key) else {
            return Row::default();
        };
        let progress = self.model.progress.get(key).copied();
        let (family, role) = look(&app.state);
        let status = text::status(app, progress, now);
        let kind = text::type_name(key.app_type);
        let (current, available) = versions(app);
        let action = app.state.primary_action(app.present(), true);
        Row {
            name: key.repo.repo.as_str().into(),
            owner: key.repo.owner.as_str().into(),
            kind: kind.into(),
            beta: app.flags.beta,
            paused: app.flags.paused && app.state != RowState::Paused,
            notice: app.notice.is_some(),
            stale: app.flags.stale,
            newer: newer(app),
            released: app
                .latest
                .as_ref()
                .and_then(|l| l.published_at)
                .map_or("—".into(), |t| text::ago(t, now))
                .into(),
            label: format!(
                "{}, {}, {kind}, {current}{}, {status}",
                key.repo.repo,
                key.repo.owner,
                if newer(app) {
                    format!(" to {available}")
                } else {
                    String::new()
                },
            )
            .into(),
            current: current.into(),
            available: available.into(),
            status: status.into(),
            role,
            family,
            progress: fraction(progress),
            action_enabled: !matches!(action, Some(PrimaryAction::Busy { .. })),
            action: action
                .map_or(String::new(), |a| text::action(&a, app.present()))
                .into(),
            selected: self.model.cursor.as_ref() == Some(key) || self.model.ticked.contains(key),
            ticked: self.model.ticked.contains(key),
            ..Row::default()
        }
    }

    fn render_detail(&mut self, ui: &Ui<'_>, now: Timestamp) {
        let found = self
            .model
            .cursor
            .as_ref()
            .and_then(|k| Some((self.model.def(k)?, self.model.apps.get(k)?)));
        let Some((def, app)) = found else {
            if ui.get_detail().valid {
                ui.set_detail(Detail::default());
            }
            return;
        };
        let progress = self.model.progress.get(&app.key).copied();
        let (family, role) = look(&app.state);
        let (current, available) = versions(app);
        let mut line = if newer(app) && app.present() {
            format!("{current} → {available}")
        } else if app.present() {
            current
        } else if app.latest.is_some() {
            format!("Not installed · latest {available}")
        } else {
            String::new()
        };
        if let Some(t) = app.latest.as_ref().and_then(|l| l.published_at)
            && !line.is_empty()
        {
            line += &format!(" · released {}", text::ago(t, now));
        }
        let action = app.state.primary_action(app.present(), true);
        let (notice_title, notice_body) = app.notice.as_ref().map(text::notice).unwrap_or_default();
        let version = app.latest.as_ref().map(|l| l.version.clone());
        let has_notes = app
            .latest
            .as_ref()
            .is_some_and(|l| l.notes.as_ref().is_some_and(|n| !n.trim().is_empty()));
        let detail = Detail {
            valid: true,
            name: app.key.repo.repo.as_str().into(),
            repo: app.key.repo.to_string().into(),
            kind: text::type_name(app.key.app_type).into(),
            beta: app.flags.beta,
            paused: app.flags.paused,
            status: match app.state {
                RowState::Downloading => {
                    format!("Downloading {}", text::status(app, progress, now))
                }
                _ => text::status(app, progress, now),
            }
            .into(),
            role,
            family,
            progress: fraction(progress),
            reason: text::reason(app, now).into(),
            versions: line.into(),
            checked: app
                .checked_at
                .map_or("Not checked yet".into(), |t| {
                    format!("Checked {}", text::ago(t, now))
                })
                .into(),
            action_enabled: !matches!(action, Some(PrimaryAction::Busy { .. })),
            action: action
                .map_or(String::new(), |a| text::action(&a, app.present()))
                .into(),
            skip: match (&app.state, &version) {
                (RowState::UpdateAvailable, Some(v)) => format!("Skip {v}"),
                (RowState::Skipped, _) => "Stop skipping".into(),
                _ => String::new(),
            }
            .into(),
            notice_title: notice_title.into(),
            notice_body: notice_body.into(),
            notes_title: match &version {
                Some(v) if has_notes => format!("WHAT'S NEW IN {v}"),
                _ => String::new(),
            }
            .into(),
            asset: app
                .asset
                .clone()
                .unwrap_or(
                    if app.latest.is_some() {
                        "Picked when there is something to download."
                    } else {
                        "Check this app to see which file it will download."
                    }
                    .into(),
                )
                .into(),
            asset_how: match &def.asset {
                Some(p) => format!("Your choice: {}", p.as_str()),
                None if app.asset.is_some() => "Picked automatically".into(),
                None => String::new(),
            }
            .into(),
            category: def.category.clone().unwrap_or("No category".into()).into(),
            folder: match app.key.app_type {
                AppType::Portable => effective_dir(&self.model.config, def).unwrap_or_default(),
                AppType::Installer => String::new(),
            }
            .into(),
            installed: app.present(),
            editable: !app.state.locks_install_fields(),
        };
        let history = self.history(&app.key);
        // Parsing the notes is the only costly part: only when the release changes.
        let release = app
            .latest
            .as_ref()
            .map(|l| (app.key.clone(), l.tag.clone()));
        if self.notes != release {
            let notes = app
                .latest
                .as_ref()
                .and_then(|l| l.notes.as_deref())
                .unwrap_or("");
            let mut blocks = markdown::to_blocks(notes);
            blocks.truncate(80);
            ui.set_notes(ModelRc::new(VecModel::from(blocks)));
            self.notes = release;
        }
        if ui.get_history().iter().ne(history.iter().cloned()) {
            ui.set_history(ModelRc::new(VecModel::from(history)));
        }
        if ui.get_detail() != detail {
            ui.set_detail(detail);
        }
    }
}

/// Replace a small list only when it changed.
fn replace<T: Clone + PartialEq + 'static>(
    old: ModelRc<T>,
    new: Vec<T>,
    set: impl FnOnce(ModelRc<T>),
) {
    if !old.iter().eq(new.iter().cloned()) {
        set(ModelRc::new(VecModel::from(new)));
    }
}

fn scope_name(s: &Scope) -> &str {
    match s {
        Scope::All => "All apps",
        Scope::Uncategorised => "No category",
        Scope::Category(c) => c,
    }
}

/// The Current and Available cells.
fn versions(app: &AppSnapshot) -> (String, String) {
    let current = match (&app.installed, &app.state) {
        (Some(i), _) => i.version.clone().unwrap_or("Unknown".into()),
        (None, RowState::Loading) => "…".into(),
        (None, _) => "Not installed".into(),
    };
    let available = app
        .latest
        .as_ref()
        .map_or("—".into(), |l| l.version.clone());
    (current, available)
}

fn newer(app: &AppSnapshot) -> bool {
    match (&app.installed, &app.latest) {
        (Some(i), Some(l)) => match &i.version {
            Some(v) => molt_core::version::cmp_version(&l.version, v).is_gt(),
            None => app.state == RowState::UpdateAvailable,
        },
        _ => false,
    }
}

/// How far a download is, or -1 when the size isn't known.
fn fraction(p: Option<text::Progress>) -> f32 {
    match p {
        Some((done, Some(total))) if total > 0 => done as f32 / total as f32,
        Some((_, _)) => -1.0,
        None => 0.0,
    }
}

fn quit_body(q: &QuitImpact) -> String {
    let mut out = Vec::new();
    if q.downloads > 0 {
        out.push(format!(
            "{} will be cancelled; nothing is installed from them.",
            text::plural(q.downloads as usize, "download", "downloads")
        ));
    }
    if q.installs > 0 {
        out.push(format!(
            "{} in progress will finish before Molt quits.",
            text::plural(q.installs as usize, "install", "installs")
        ));
    }
    if !q.watching.is_empty() {
        let names: Vec<&str> = q.watching.iter().map(|k| k.repo.repo.as_str()).collect();
        out.push(format!(
            "Molt will stop watching these installers: {}. Check them when you next open Molt.",
            names.join(", ")
        ));
    }
    out.join("\n\n")
}

/// `owner/repo`, or any address on github.com that has them.
pub fn parse_repo(typed: &str) -> Option<RepoRef> {
    let t = typed.trim();
    let t = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"))
        .unwrap_or(t);
    let t = t.strip_prefix("www.").unwrap_or(t);
    let path = match t.strip_prefix("github.com/") {
        Some(rest) => {
            let mut parts = rest.split(['/', '?', '#']);
            format!("{}/{}", parts.next()?, parts.next()?)
        }
        None => t.to_owned(),
    };
    let path = path.strip_suffix(".git").unwrap_or(&path);
    if path.contains([' ', ':', '?', '\\']) {
        return None;
    }
    path.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_addresses() {
        let want = Some(RepoRef::new("ShareX", "ShareX"));
        for typed in [
            "ShareX/ShareX",
            " https://github.com/ShareX/ShareX ",
            "github.com/ShareX/ShareX/releases/tag/v17.0.0",
            "https://www.github.com/ShareX/ShareX.git",
        ] {
            assert_eq!(parse_repo(typed), want, "{typed}");
        }
        for typed in ["", "ShareX", "https://example.com/a/b", "a b/c", "a/b/c"] {
            assert_eq!(parse_repo(typed), None, "{typed}");
        }
    }
}
