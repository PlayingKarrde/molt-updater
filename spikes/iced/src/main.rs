//! O2 GUI toolkit spike: the iced prototype.
//!
//! Same feature list and the same fake data/engine as the Slint prototype
//! (`spikes/shared`). See `docs/decisions/D1-gui-toolkit.md` for the findings.

#[path = "../../shared/data.rs"]
mod data;

use std::cell::Cell;
use std::collections::HashSet;
use std::time::{Duration, Instant};

use data::{App, CATEGORIES, Kind, Progress, SMART_VIEWS, SortKey, Status};
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::theme::Mode;
use iced::widget::{
    button, center, column, container, markdown, mouse_area, opaque, operation, progress_bar, row,
    rule, scrollable, space, stack, text, text_input,
};
use iced::{
    Alignment, Background, Border, Color, Element, Fill, Font, Length, Subscription, Task, Theme,
    event, font, system,
};

const NOTES: &str = include_str!("../../shared/release-notes.md");
const ROW_H: f32 = 32.0;
const SEARCH_ID: &str = "search";
const TABLE_ID: &str = "table";
const ADD_ID: &str = "add-input";
const TOAST_FOR: Duration = Duration::from_secs(4);

pub fn main() -> iced::Result {
    iced::application(State::boot, State::update, State::view)
        .title("Molt Updater — iced spike")
        .subscription(State::subscription)
        // Returning `None` lets iced pick Light/Dark from the OS colour scheme
        // (the `linux-theme-detection` feature reads it through `mundy` on Linux).
        .theme(|_: &State| None::<Theme>)
        .window_size((1280.0, 800.0))
        .run()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    Smart(usize),
    Category(usize),
}

struct State {
    apps: Vec<App>,
    /// Indices into `apps`, filtered and sorted. Rebuilt only on user actions
    /// (search, sort, filter), never on progress events.
    visible: Vec<usize>,
    query: String,
    filter: Filter,
    sort: SortKey,
    ascending: bool,
    selected: HashSet<usize>,
    /// Keyboard cursor and Shift-range anchor, as positions in `visible`.
    cursor: Option<usize>,
    anchor: Option<usize>,
    modifiers: Modifiers,
    scroll_y: f32,
    viewport_h: f32,
    details_open: bool,
    sheet_open: bool,
    sheet_text: String,
    toast: Option<(String, Instant)>,
    notes: Vec<markdown::Item>,
    mode: Mode,
    simulate: bool,
    /// Screenshot helper: re-sort once after the first progress batch.
    resort_once: bool,
    /// FPS-ish counter (MOLT_SPIKE_FPS=1): counts `view()` calls per second,
    /// i.e. widget-tree rebuilds. iced rebuilds the view after every message
    /// and redraws after it, so with the 10 Hz engine this tracks presented
    /// frames closely. For real frame timings build with `--features debug`
    /// and press F12 (iced devtools).
    fps: Option<(Cell<u32>, Cell<Instant>)>,
}

#[derive(Debug, Clone)]
enum Message {
    Search(String),
    SetFilter(Filter),
    Sort(SortKey),
    RowPressed(usize),
    Scrolled(scrollable::Viewport),
    Progress(Vec<Progress>),
    Key(Key, Modifiers, bool),
    Modifiers(Modifiers),
    ToggleDetails,
    OpenSheet,
    CloseSheet,
    SheetInput(String),
    AddApp,
    Link(markdown::Uri),
    ThemeMode(Mode),
    Tick,
    Noop,
}

impl State {
    fn boot() -> (Self, Task<Message>) {
        let mut s = State {
            apps: data::generate(),
            visible: Vec::new(),
            query: String::new(),
            filter: Filter::Smart(0),
            sort: SortKey::Name,
            ascending: true,
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            modifiers: Modifiers::default(),
            scroll_y: 0.0,
            viewport_h: 800.0,
            details_open: false,
            sheet_open: false,
            sheet_text: String::new(),
            toast: None,
            notes: markdown::parse(NOTES).collect(),
            mode: Mode::None,
            simulate: std::env::var_os("MOLT_SPIKE_NO_SIM").is_none(),
            resort_once: false,
            fps: std::env::var_os("MOLT_SPIKE_FPS")
                .map(|_| (Cell::new(0), Cell::new(Instant::now()))),
        };
        s.rebuild();
        // Screenshot helpers: open the details pane or the Add sheet at start.
        if std::env::var_os("MOLT_SPIKE_DETAILS").is_some() {
            s.details_open = true;
            s.cursor = Some(0);
            s.selected.insert(s.visible[0]);
        }
        if std::env::var_os("MOLT_SPIKE_SORT_STATUS").is_some() {
            // Downloading rows first: re-sorted once the first downloads start.
            s.sort = SortKey::Status;
            s.resort_once = true;
        }
        if std::env::var_os("MOLT_SPIKE_SHEET").is_some() {
            s.sheet_open = true;
            s.sheet_text = "ShareX/ShareX".into();
        }
        (s, system::theme().map(Message::ThemeMode))
    }

    /// Recompute the filtered + sorted index list.
    fn rebuild(&mut self) {
        let selected_id = self.cursor.and_then(|c| self.visible.get(c).copied());
        let mut v: Vec<usize> = (0..self.apps.len())
            .filter(|&i| {
                let a = &self.apps[i];
                let in_filter = match self.filter {
                    Filter::Smart(v) => data::in_view(a, v),
                    Filter::Category(c) => a.category == c,
                };
                in_filter && data::matches(a, &self.query)
            })
            .collect();
        v.sort_by(|&a, &b| {
            let o = data::compare(&self.apps[a], &self.apps[b], self.sort);
            if self.ascending { o } else { o.reverse() }
        });
        self.visible = v;
        self.cursor = selected_id.and_then(|id| self.visible.iter().position(|&i| i == id));
        self.anchor = self.cursor;
    }

    fn running(&self) -> usize {
        self.apps
            .iter()
            .filter(|a| matches!(a.status, Status::Downloading(_)))
            .count()
    }

    /// Scroll the table so that row `pos` is visible.
    fn reveal(&self, pos: usize) -> Task<Message> {
        let top = pos as f32 * ROW_H;
        let y = if top < self.scroll_y {
            top
        } else if top + ROW_H > self.scroll_y + self.viewport_h {
            top + ROW_H - self.viewport_h
        } else {
            return Task::none();
        };
        operation::scroll_to(
            TABLE_ID,
            operation::AbsoluteOffset {
                x: None,
                y: Some(y),
            },
        )
    }

    fn move_cursor(&mut self, delta: isize, extend: bool) -> Task<Message> {
        if self.visible.is_empty() {
            return Task::none();
        }
        let last = self.visible.len() as isize - 1;
        let pos = match self.cursor {
            None => 0,
            Some(c) => (c as isize + delta).clamp(0, last) as usize,
        };
        self.cursor = Some(pos);
        if extend {
            let anchor = self.anchor.unwrap_or(pos);
            self.selected.clear();
            let (a, b) = (anchor.min(pos), anchor.max(pos));
            self.selected.extend(self.visible[a..=b].iter().copied());
        } else {
            self.anchor = Some(pos);
            self.selected.clear();
            self.selected.insert(self.visible[pos]);
        }
        self.reveal(pos)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Search(q) => {
                self.query = q;
                self.rebuild();
            }
            Message::SetFilter(f) => {
                self.filter = f;
                self.rebuild();
            }
            Message::Sort(key) => {
                if self.sort == key {
                    self.ascending = !self.ascending;
                } else {
                    self.sort = key;
                    self.ascending = true;
                }
                self.rebuild();
            }
            Message::RowPressed(pos) => {
                let id = self.visible[pos];
                if self.modifiers.shift() {
                    let anchor = self.anchor.unwrap_or(pos);
                    if !self.modifiers.command() {
                        self.selected.clear();
                    }
                    let (a, b) = (anchor.min(pos), anchor.max(pos));
                    self.selected.extend(self.visible[a..=b].iter().copied());
                } else if self.modifiers.command() {
                    if !self.selected.remove(&id) {
                        self.selected.insert(id);
                    }
                    self.anchor = Some(pos);
                } else {
                    self.selected.clear();
                    self.selected.insert(id);
                    self.anchor = Some(pos);
                }
                self.cursor = Some(pos);
            }
            Message::Scrolled(vp) => {
                self.scroll_y = vp.absolute_offset().y;
                self.viewport_h = vp.bounds().height;
            }
            Message::Progress(batch) => {
                // The model diff: touch only the rows named in the batch.
                for p in batch {
                    self.apps[p.id].status = match p.fraction {
                        Some(f) => Status::Downloading(f),
                        None => Status::UpToDate,
                    };
                }
                if std::mem::take(&mut self.resort_once) {
                    self.rebuild();
                }
            }
            Message::Modifiers(m) => self.modifiers = m,
            Message::Key(key, mods, ignored) => return self.on_key(key, mods, ignored),
            Message::ToggleDetails => self.details_open = !self.details_open,
            Message::OpenSheet => {
                self.sheet_open = true;
                self.sheet_text.clear();
                return operation::focus(ADD_ID);
            }
            Message::CloseSheet => self.sheet_open = false,
            Message::SheetInput(s) => self.sheet_text = s,
            Message::AddApp => {
                let repo = self.sheet_text.trim();
                if !repo.is_empty() {
                    self.toast = Some((format!("Added {repo}"), Instant::now()));
                    self.sheet_open = false;
                }
            }
            Message::Link(url) => eprintln!("link clicked: {url}"),
            Message::ThemeMode(m) => self.mode = m,
            Message::Tick => {
                if self
                    .toast
                    .as_ref()
                    .is_some_and(|t| t.1.elapsed() > TOAST_FOR)
                {
                    self.toast = None;
                }
            }
            Message::Noop => {}
        }
        Task::none()
    }

    fn on_key(&mut self, key: Key, mods: Modifiers, ignored: bool) -> Task<Message> {
        match key.as_ref() {
            Key::Character("f") if mods.command() => {
                return Task::batch([
                    operation::focus(SEARCH_ID),
                    operation::select_all(SEARCH_ID),
                ]);
            }
            Key::Character("n") if mods.command() => return self.update(Message::OpenSheet),
            // A focused text_input captures Escape (to unfocus itself), so
            // Escape is handled whatever the capture status.
            Key::Named(Named::Escape) => {
                if self.sheet_open {
                    self.sheet_open = false;
                } else if self.details_open {
                    self.details_open = false;
                }
            }
            // iced has no built-in Tab traversal, and only text inputs are
            // focusable, so Tab moves between the text fields only.
            Key::Named(Named::Tab) => {
                return if mods.shift() {
                    operation::focus_previous()
                } else {
                    operation::focus_next()
                };
            }
            _ if !ignored || self.sheet_open => {}
            Key::Named(Named::ArrowDown) => return self.move_cursor(1, mods.shift()),
            Key::Named(Named::ArrowUp) => return self.move_cursor(-1, mods.shift()),
            Key::Named(Named::PageDown) => return self.move_cursor(20, mods.shift()),
            Key::Named(Named::PageUp) => return self.move_cursor(-20, mods.shift()),
            Key::Named(Named::Enter) => {
                if self.cursor.is_some() {
                    self.details_open = true;
                }
            }
            Key::Named(Named::Space) => {
                if let Some(c) = self.cursor {
                    let id = self.visible[c];
                    if !self.selected.remove(&id) {
                        self.selected.insert(id);
                    }
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        let keys = event::listen_with(|event, status, _window| match event {
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => Some(
                Message::Key(key, modifiers, status == event::Status::Ignored),
            ),
            iced::Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
                Some(Message::Modifiers(m))
            }
            _ => None,
        });
        let mut subs = vec![keys, system::theme_changes().map(Message::ThemeMode)];
        if self.simulate {
            subs.push(Subscription::run(engine));
        }
        if self.toast.is_some() {
            subs.push(iced::time::every(Duration::from_millis(250)).map(|_| Message::Tick));
        }
        Subscription::batch(subs)
    }

    /// The theme in use, for widgets that need one explicitly (markdown).
    fn theme(&self) -> Theme {
        match self.mode {
            Mode::Dark => Theme::Dark,
            _ => Theme::Light,
        }
    }

    fn view(&self) -> Element<'_, Message> {
        if let Some((count, since)) = &self.fps {
            count.set(count.get() + 1);
            if since.get().elapsed() >= Duration::from_secs(1) {
                eprintln!("views/s: {}", count.get());
                count.set(0);
                since.set(Instant::now());
            }
        }

        let mut middle = row![self.sidebar(), rule::vertical(1), self.table()];
        if self.details_open {
            middle = middle.push(rule::vertical(1)).push(self.details());
        }
        let main = column![
            self.toolbar(),
            rule::horizontal(1),
            middle.height(Fill),
            rule::horizontal(1),
            self.status_bar()
        ];

        let mut layers = stack![main].width(Fill).height(Fill);
        if self.sheet_open {
            layers = layers.push(self.sheet());
        }
        if let Some((msg, _)) = &self.toast {
            layers = layers.push(
                container(
                    container(text(msg.as_str()))
                        .padding([10, 16])
                        .style(container::dark),
                )
                .align_right(Fill)
                .align_bottom(Fill)
                .padding([48, 24]),
            );
        }
        layers.into()
    }

    fn toolbar(&self) -> Element<'_, Message> {
        let chips = row((0..4).map(|v| {
            let active = self.filter == Filter::Smart(v);
            button(text(SMART_VIEWS[v]).size(13))
                .padding([4, 10])
                .style(if active {
                    button::primary
                } else {
                    button::secondary
                })
                .on_press(Message::SetFilter(Filter::Smart(v)))
                .into()
        }))
        .spacing(6);
        let updates = self
            .apps
            .iter()
            .filter(|a| a.status == Status::Update)
            .count();
        row![
            text("Molt").size(20).font(Font {
                weight: font::Weight::Bold,
                ..Font::DEFAULT
            }),
            text_input("Search apps…  (Ctrl+F)", &self.query)
                .id(SEARCH_ID)
                .on_input(Message::Search)
                .width(280)
                .padding(6),
            chips,
            space::horizontal(),
            button("Check all")
                .style(button::secondary)
                .on_press(Message::Noop),
            button(text(format!("Update {updates}"))).on_press(Message::Noop),
            button(if self.details_open {
                "Hide details"
            } else {
                "Details"
            })
            .style(button::text)
            .on_press(Message::ToggleDetails),
        ]
        .spacing(12)
        .padding([8, 12])
        .align_y(Alignment::Center)
        .into()
    }

    fn sidebar(&self) -> Element<'_, Message> {
        let item = |label: &'static str, count: usize, f: Filter| -> Element<'_, Message> {
            let active = self.filter == f;
            button(row![text(label).width(Fill), text(count.to_string()).size(12)].spacing(8))
                .width(Fill)
                .padding([5, 10])
                .style(if active {
                    button::primary
                } else {
                    button::text
                })
                .on_press(Message::SetFilter(f))
                .into()
        };
        let heading = |s: &'static str| text(s).size(11).style(text::secondary);
        let mut col = column![heading("LIBRARY")]
            .spacing(2)
            .padding(10)
            .width(200);
        for (v, name) in SMART_VIEWS.iter().enumerate() {
            let n = self.apps.iter().filter(|a| data::in_view(a, v)).count();
            col = col.push(item(name, n, Filter::Smart(v)));
        }
        col = col.push(space().height(10)).push(heading("CATEGORIES"));
        for (c, name) in CATEGORIES.iter().enumerate() {
            let n = self.apps.iter().filter(|a| a.category == c).count();
            col = col.push(item(name, n, Filter::Category(c)));
        }
        col.push(space::vertical())
            .push(
                button("+ Add app")
                    .width(Fill)
                    .style(button::secondary)
                    .on_press(Message::OpenSheet),
            )
            .into()
    }

    fn table(&self) -> Element<'_, Message> {
        let header_cell = |label: &'static str, key: SortKey, w: Length| {
            let arrow = if self.sort != key {
                ""
            } else if self.ascending {
                " ▲"
            } else {
                " ▼"
            };
            button(text(format!("{label}{arrow}")).size(13).font(Font {
                weight: font::Weight::Semibold,
                ..Font::DEFAULT
            }))
            .width(w)
            .padding([6, 8])
            .style(button::text)
            .on_press(Message::Sort(key))
        };
        let header = row![
            header_cell("App", SortKey::Name, Length::FillPortion(3)),
            header_cell("Owner", SortKey::Owner, Length::FillPortion(2)),
            header_cell("Current", SortKey::Current, Length::Fixed(90.0)),
            header_cell("Available", SortKey::Available, Length::Fixed(90.0)),
            header_cell("Status", SortKey::Status, Length::Fixed(190.0)),
        ]
        .spacing(16)
        .padding([0, 8]);

        // Manual virtualization: only the rows intersecting the viewport (plus
        // two) are built; spacers stand in for the rest so the scrollbar and
        // scroll range stay right.
        let total = self.visible.len();
        let first = ((self.scroll_y / ROW_H).floor() as usize).min(total);
        let count = (self.viewport_h / ROW_H).ceil() as usize + 2;
        let last = (first + count).min(total);
        let mut body = column![space().height(first as f32 * ROW_H)];
        for pos in first..last {
            body = body.push(self.row(pos));
        }
        body = body.push(space().height((total - last) as f32 * ROW_H));

        column![
            header,
            rule::horizontal(1),
            scrollable(body)
                .id(TABLE_ID)
                .on_scroll(Message::Scrolled)
                .height(Fill),
        ]
        .width(Fill)
        .into()
    }

    fn row(&self, pos: usize) -> Element<'_, Message> {
        let app = &self.apps[self.visible[pos]];
        let selected = self.selected.contains(&app.id);
        let is_cursor = self.cursor == Some(pos);
        let status: Element<'_, Message> = match app.status {
            Status::Downloading(p) => row![
                progress_bar(0.0..=1.0, p).girth(8).length(110),
                text(format!("{}%", (p * 100.0).round() as i32)).size(12),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into(),
            s => {
                // Status is never colour-only: a glyph and a label go with it.
                let (glyph, style): (&str, fn(&Theme) -> text::Style) = match s {
                    Status::UpToDate => ("●", |t| {
                        strong(t, t.extended_palette().success.base.color)
                    }),
                    Status::Update => ("▲", |t| {
                        strong(t, t.extended_palette().primary.base.color)
                    }),
                    Status::Failed => {
                        ("✕", |t| strong(t, t.extended_palette().danger.base.color))
                    }
                    _ => ("○", text::secondary),
                };
                text(format!("{glyph} {}", s.label()))
                    .size(13)
                    .style(style)
                    .into()
            }
        };
        let content = row![
            row![text(app.name.as_str()).size(13), badge(app.kind)]
                .spacing(6)
                .align_y(Alignment::Center)
                .width(Length::FillPortion(3)),
            text(app.owner.as_str())
                .size(13)
                .width(Length::FillPortion(2)),
            text(app.current.as_str())
                .size(13)
                .width(Length::Fixed(90.0)),
            text(app.available.as_str())
                .size(13)
                .width(Length::Fixed(90.0)),
            container(status).width(Length::Fixed(190.0)),
        ]
        .spacing(16)
        .padding([0, 8])
        .height(ROW_H)
        .align_y(Alignment::Center);

        let alt = pos % 2 == 1;
        mouse_area(container(content).width(Fill).style(move |t: &Theme| {
            let p = t.extended_palette();
            let bg = if selected {
                Some(p.primary.weak.color)
            } else if alt {
                Some(p.background.weakest.color)
            } else {
                None
            };
            container::Style {
                background: bg.map(Background::Color),
                text_color: selected.then_some(p.primary.weak.text),
                border: Border {
                    color: if is_cursor {
                        p.primary.strong.color
                    } else {
                        Color::TRANSPARENT
                    },
                    width: if is_cursor { 1.0 } else { 0.0 },
                    radius: 0.0.into(),
                },
                ..container::Style::default()
            }
        }))
        .on_press(Message::RowPressed(pos))
        .on_double_click(Message::ToggleDetails)
        .into()
    }

    fn details(&self) -> Element<'_, Message> {
        let app = self
            .cursor
            .and_then(|c| self.visible.get(c))
            .map(|&i| &self.apps[i]);
        let content: Element<'_, Message> = match app {
            None => text("Select an app to see its details.")
                .style(text::secondary)
                .into(),
            Some(app) => {
                let progress: Element<'_, Message> = match app.status {
                    Status::Downloading(p) => progress_bar(0.0..=1.0, p).girth(8).into(),
                    _ => space().into(),
                };
                column![
                    text(app.name.as_str()).size(22),
                    text(format!("{}/{}", app.owner, app.name)).style(text::secondary),
                    text(format!(
                        "{} · {}",
                        app.kind.name(),
                        CATEGORIES[app.category]
                    ))
                    .size(13),
                    text(format!("{} → {}", app.current, app.available)).size(16),
                    text(app.status.label()).size(13),
                    progress,
                    row![
                        button("Update").on_press(Message::Noop),
                        button("⋯").style(button::secondary).on_press(Message::Noop)
                    ]
                    .spacing(8),
                    rule::horizontal(1),
                    text("What's new").size(15),
                    markdown::view(
                        &self.notes,
                        markdown::Settings::with_text_size(14, self.theme())
                    )
                    .map(Message::Link),
                ]
                .spacing(10)
                .into()
            }
        };
        container(scrollable(container(content).padding(16)).height(Fill))
            .width(380)
            .into()
    }

    fn status_bar(&self) -> Element<'_, Message> {
        row![
            text(format!("{} running · 0 queued", self.running())).size(12),
            space::horizontal(),
            text(format!(
                "{} of {} shown · {} selected",
                self.visible.len(),
                self.apps.len(),
                self.selected.len()
            ))
            .size(12),
            text("GitHub 4,812/5,000 left").size(12),
            text("Checked 2 min ago").size(12),
        ]
        .spacing(24)
        .padding([4, 12])
        .into()
    }

    fn sheet(&self) -> Element<'_, Message> {
        let card = container(
            column![
                text("Add app").size(20),
                text("Paste a GitHub URL or owner/repo.").style(text::secondary),
                text_input("owner/repo", &self.sheet_text)
                    .id(ADD_ID)
                    .on_input(Message::SheetInput)
                    .on_submit(Message::AddApp)
                    .padding(8),
                row![
                    space::horizontal(),
                    button("Cancel")
                        .style(button::secondary)
                        .on_press(Message::CloseSheet),
                    button("Add").on_press_maybe(
                        (!self.sheet_text.trim().is_empty()).then_some(Message::AddApp)
                    ),
                ]
                .spacing(8),
            ]
            .spacing(12),
        )
        .padding(20)
        .width(440)
        .style(container::bordered_box);
        // `opaque` swallows input so the table behind the backdrop is inert;
        // clicking the backdrop closes the sheet.
        opaque(
            mouse_area(center(opaque(card)).style(|_| {
                container::background(Color {
                    a: 0.45,
                    ..Color::BLACK
                })
            }))
            .on_press(Message::CloseSheet),
        )
    }
}

/// Readable status text in both themes: the built-in dark palette's status
/// colours are too dim on its background (WCAG AA fails), so dark mode lifts
/// them halfway towards white.
fn strong(t: &Theme, base: Color) -> text::Style {
    let c = if t.extended_palette().is_dark {
        Color::from_rgb(
            (base.r + 1.0) / 2.0,
            (base.g + 1.0) / 2.0,
            (base.b + 1.0) / 2.0,
        )
    } else {
        base
    };
    text::Style { color: Some(c) }
}

fn badge(kind: Kind) -> Element<'static, Message> {
    container(text(kind.label()).size(10))
        .padding([1, 5])
        .style(|t: &Theme| {
            let p = t.extended_palette();
            container::Style {
                background: Some(p.background.strong.color.into()),
                text_color: Some(p.background.strong.text),
                border: Border {
                    radius: 6.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }
        })
        .into()
}

/// The fake engine as an iced subscription: a tokio task runs
/// `data::simulate`, and each tick's batch becomes one `Message::Progress`.
fn engine() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(
        16,
        async |mut output: iced::futures::channel::mpsc::Sender<Message>| {
            use iced::futures::SinkExt;
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            tokio::spawn(data::simulate(tx));
            while let Some(batch) = rx.recv().await {
                if output.send(Message::Progress(batch)).await.is_err() {
                    break;
                }
            }
        },
    )
}
