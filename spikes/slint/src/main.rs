//! Molt Updater toolkit spike (O2): Slint prototype.
//!
//! Pattern under test (PLAN §5.3, WP-O7): the engine runs on tokio threads and sends
//! coalesced events; the GUI thread owns the app model and applies each event batch
//! as a *diff* (`VecModel::set_row_data` on the affected rows only). Slint then
//! re-renders only the visible rows whose data changed.

#[path = "../../shared/data.rs"]
mod data;
mod markdown;

use data::{App, Progress, SortKey, Status};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

slint::include_modules!();

struct State {
    apps: Vec<App>,
    /// Visible rows: app ids in display order.
    order: Vec<usize>,
    /// App id -> row in `order`, for O(1) diffs.
    pos: Vec<Option<usize>>,
    selected: Vec<bool>,
    anchor: Option<usize>,
    cursor: Option<usize>,
    query: String,
    view: usize,
    category: Option<usize>,
    sort: SortKey,
    ascending: bool,
    rows: Rc<VecModel<AppRow>>,
    ui: slint::Weak<MainWindow>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(s.borrow_mut().as_mut().expect("state initialised")))
}

fn status_kind(s: Status) -> i32 {
    match s {
        Status::UpToDate => 0,
        Status::Update => 1,
        Status::Failed => 2,
        Status::NotInstalled => 3,
        Status::Skipped => 4,
        Status::Downloading(_) => 5,
    }
}

fn progress_of(s: Status) -> f32 {
    match s {
        Status::Downloading(p) => p,
        _ => 0.0,
    }
}

impl State {
    fn row(&self, id: usize) -> AppRow {
        let a = &self.apps[id];
        AppRow {
            id: id as i32,
            name: a.name.as_str().into(),
            owner: a.owner.as_str().into(),
            kind: a.kind.label().into(),
            kind_name: a.kind.name().into(),
            current: a.current.as_str().into(),
            available: a.available.as_str().into(),
            status: a.status.label().into(),
            status_kind: status_kind(a.status),
            progress: progress_of(a.status),
            selected: self.selected[id],
        }
    }

    /// Full rebuild: only on filter/sort changes (user actions), never on engine events.
    fn rebuild(&mut self) {
        let mut order: Vec<usize> = self
            .apps
            .iter()
            .filter(|a| match self.category {
                Some(c) => a.category == c,
                None => data::in_view(a, self.view),
            })
            .filter(|a| data::matches(a, &self.query))
            .map(|a| a.id)
            .collect();
        let apps = &self.apps;
        let (key, asc) = (self.sort, self.ascending);
        order.sort_by(|&x, &y| {
            let o = data::compare(&apps[x], &apps[y], key);
            if asc { o } else { o.reverse() }
        });
        self.pos = vec![None; self.apps.len()];
        for (i, &id) in order.iter().enumerate() {
            self.pos[id] = Some(i);
        }
        self.order = order;
        let rows: Vec<AppRow> = self.order.iter().map(|&id| self.row(id)).collect();
        self.rows.set_vec(rows);
        self.push_globals();
    }

    fn refresh_row(&self, id: usize) {
        if let Some(r) = self.pos[id] {
            self.rows.set_row_data(r, self.row(id));
        }
    }

    fn push_globals(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<Ui>();
        let views: Vec<NavItem> = data::SMART_VIEWS
            .iter()
            .enumerate()
            .map(|(i, l)| NavItem {
                label: (*l).into(),
                count: self.apps.iter().filter(|a| data::in_view(a, i)).count() as i32,
            })
            .collect();
        // Only replace the small sidebar models when a count actually changed.
        if g.get_views()
            .iter()
            .map(|v| v.count)
            .ne(views.iter().map(|v| v.count))
        {
            g.set_views(ModelRc::new(VecModel::from(views)));
        }
        if g.get_categories().row_count() == 0 {
            let cats: Vec<NavItem> = data::CATEGORIES
                .iter()
                .enumerate()
                .map(|(i, l)| NavItem {
                    label: (*l).into(),
                    count: self.apps.iter().filter(|a| a.category == i).count() as i32,
                })
                .collect();
            g.set_categories(ModelRc::new(VecModel::from(cats)));
        }
        let running = self
            .apps
            .iter()
            .filter(|a| matches!(a.status, Status::Downloading(_)))
            .count();
        g.set_running(running as i32);
        g.set_update_count(
            self.apps
                .iter()
                .filter(|a| a.status == Status::Update)
                .count() as i32,
        );
        g.set_selected_count(self.selected.iter().filter(|s| **s).count() as i32);
        g.set_total(self.apps.len() as i32);
        g.set_active_view(self.view as i32);
        g.set_active_category(self.category.map_or(-1, |c| c as i32));
        g.set_sort_column(self.sort as i32);
        g.set_sort_ascending(self.ascending);
        g.set_cursor(self.cursor.map_or(-1, |c| c as i32));
        self.push_detail(&g);
    }

    fn push_detail(&self, g: &Ui<'_>) {
        let detail = match self.cursor.and_then(|r| self.order.get(r)) {
            Some(&id) => {
                let a = &self.apps[id];
                Detail {
                    valid: true,
                    name: a.name.as_str().into(),
                    owner: a.owner.as_str().into(),
                    kind_name: a.kind.name().into(),
                    category: data::CATEGORIES[a.category].into(),
                    current: a.current.as_str().into(),
                    available: a.available.as_str().into(),
                    status: a.status.label().into(),
                    status_kind: status_kind(a.status),
                    progress: progress_of(a.status),
                }
            }
            None => Detail::default(),
        };
        g.set_detail(detail);
    }

    /// Apply one coalesced batch of engine events as a model diff.
    fn apply(&mut self, batch: &[Progress]) {
        let mut finished = false;
        for p in batch {
            let app = &mut self.apps[p.id];
            app.status = match p.fraction {
                Some(f) => Status::Downloading(f),
                None => {
                    finished = true;
                    app.current = app.available.clone();
                    Status::UpToDate
                }
            };
            self.refresh_row(p.id);
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<Ui>();
        // Counts and the details pane are cheap; the visible order is left alone so
        // rows don't jump under the pointer (a re-sort happens on the next user action).
        if finished {
            self.push_globals();
        } else {
            g.set_running(batch.len() as i32);
            let cur = self.cursor.and_then(|r| self.order.get(r)).copied();
            if cur.is_some_and(|id| batch.iter().any(|p| p.id == id)) {
                self.push_detail(&g);
            }
        }
    }

    fn set_selected(&mut self, id: usize, on: bool) {
        if self.selected[id] != on {
            self.selected[id] = on;
            self.refresh_row(id);
        }
    }

    fn clear_selection(&mut self) {
        for id in 0..self.apps.len() {
            self.set_selected(id, false);
        }
    }

    fn select_range(&mut self, a: usize, b: usize) {
        self.clear_selection();
        let (lo, hi) = (a.min(b), a.max(b));
        for r in lo..=hi {
            let id = self.order[r];
            self.set_selected(id, true);
        }
    }

    fn press(&mut self, row: usize, ctrl: bool, shift: bool) {
        if row >= self.order.len() {
            return;
        }
        let id = self.order[row];
        if shift {
            let anchor = self.anchor.unwrap_or(row);
            self.select_range(anchor, row);
        } else if ctrl {
            let on = !self.selected[id];
            self.set_selected(id, on);
            self.anchor = Some(row);
        } else {
            self.clear_selection();
            self.set_selected(id, true);
            self.anchor = Some(row);
        }
        self.cursor = Some(row);
        self.push_globals();
    }

    fn move_cursor(&mut self, delta: i32, shift: bool) {
        if self.order.is_empty() {
            return;
        }
        let last = self.order.len() as i64 - 1;
        let row = match self.cursor {
            Some(c) => (c as i64 + delta as i64).clamp(0, last) as usize,
            None => 0,
        };
        if shift {
            let anchor = *self.anchor.get_or_insert(self.cursor.unwrap_or(row));
            self.select_range(anchor, row);
        } else {
            self.clear_selection();
            self.set_selected(self.order[row], true);
            self.anchor = Some(row);
        }
        self.cursor = Some(row);
        self.push_globals();
        if let Some(ui) = self.ui.upgrade() {
            ui.invoke_reveal(row as i32);
        }
    }

    fn toggle_cursor(&mut self) {
        if let Some(&id) = self.cursor.and_then(|r| self.order.get(r)) {
            let on = !self.selected[id];
            self.set_selected(id, on);
            self.push_globals();
        }
    }

    /// Re-filtering/sorting keeps the selection; the cursor follows its app.
    fn rebuild_keep_cursor(&mut self) {
        let cur = self.cursor.and_then(|r| self.order.get(r)).copied();
        self.rebuild();
        self.cursor = cur.and_then(|id| self.pos[id]);
        self.push_globals();
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = MainWindow::new()?;
    let rows = Rc::new(VecModel::<AppRow>::default());
    let g = ui.global::<Ui>();
    g.set_rows(ModelRc::from(rows.clone()));
    g.set_notes(ModelRc::new(VecModel::from(markdown::to_blocks(
        include_str!("../../shared/release-notes.md"),
    ))));

    let apps = data::generate();
    let n = apps.len();
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            apps,
            order: Vec::new(),
            pos: vec![None; n],
            selected: vec![false; n],
            anchor: None,
            cursor: None,
            query: String::new(),
            view: 0,
            category: None,
            sort: SortKey::Name,
            ascending: true,
            rows,
            ui: ui.as_weak(),
        })
    });
    with_state(|s| s.rebuild());

    g.on_search_edited(|q| {
        with_state(|s| {
            s.query = q.to_string();
            s.rebuild_keep_cursor();
        })
    });
    g.on_sort_by(|col| {
        with_state(|s| {
            let key = [
                SortKey::Name,
                SortKey::Owner,
                SortKey::Current,
                SortKey::Available,
                SortKey::Status,
            ][col as usize];
            if s.sort == key {
                s.ascending = !s.ascending;
            } else {
                s.sort = key;
                s.ascending = true;
            }
            s.rebuild_keep_cursor();
        })
    });
    g.on_select_view(|v| {
        with_state(|s| {
            s.view = v as usize;
            s.category = None;
            s.rebuild_keep_cursor();
        })
    });
    g.on_select_category(|c| {
        with_state(|s| {
            s.category = Some(c as usize);
            s.rebuild_keep_cursor();
        })
    });
    g.on_row_pressed(|row, ctrl, shift| with_state(|s| s.press(row as usize, ctrl, shift)));
    g.on_move_cursor(|d, shift| with_state(|s| s.move_cursor(d, shift)));
    g.on_toggle_cursor(|| with_state(|s| s.toggle_cursor()));
    g.on_link_clicked(|url| eprintln!("link clicked: {url}"));

    let toast_timer = Rc::new(slint::Timer::default());
    {
        let weak = ui.as_weak();
        let toast_timer = toast_timer.clone();
        g.on_add_app(move |repo| {
            let Some(ui) = weak.upgrade() else { return };
            ui.global::<Ui>()
                .set_toast(SharedString::from(format!("Added {repo}")));
            let weak = weak.clone();
            toast_timer.start(
                slint::TimerMode::SingleShot,
                Duration::from_secs(4),
                move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.global::<Ui>().set_toast(SharedString::new());
                    }
                },
            );
        });
    }

    // Screenshot/measurement helpers.
    if let Ok(s) = std::env::var("MOLT_SPIKE_SCHEME") {
        ui.set_scheme(s.into());
    }
    if std::env::var_os("MOLT_SPIKE_DETAILS").is_some() {
        with_state(|s| s.press(0, false, false));
        ui.set_details_open(true);
    }
    if std::env::var_os("MOLT_SPIKE_SHEET").is_some() {
        ui.set_sheet_open(true);
    }
    ui.invoke_focus_table();

    // The fake engine on its own tokio runtime; batches cross into the UI thread via
    // `upgrade_in_event_loop` (Slint's cross-thread mechanism, `invoke_from_event_loop`).
    if std::env::var_os("MOLT_SPIKE_NO_SIM").is_none() {
        let weak = ui.as_weak();
        let sort_status = std::env::var_os("MOLT_SPIKE_SORT_STATUS").is_some();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_time()
                .build()
                .expect("tokio runtime");
            rt.block_on(async move {
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
                tokio::spawn(data::simulate(tx));
                let mut first = sort_status;
                while let Some(mut batch) = rx.recv().await {
                    // Coalesce anything that queued up while the UI was busy.
                    while let Ok(more) = rx.try_recv() {
                        batch.extend(more);
                    }
                    let resort = std::mem::take(&mut first);
                    let ok = weak.upgrade_in_event_loop(move |_ui| {
                        with_state(|s| {
                            s.apply(&batch);
                            if resort {
                                s.sort = SortKey::Status;
                                s.rebuild_keep_cursor();
                            }
                        })
                    });
                    if ok.is_err() {
                        break;
                    }
                }
            });
        });
    }

    if std::env::var_os("MOLT_SPIKE_FPS").is_some() {
        // Count frames actually rendered (not just requested).
        let f = Rc::new(RefCell::new((0u32, Instant::now())));
        ui.window()
            .set_rendering_notifier(move |state, _| {
                if let slint::RenderingState::AfterRendering = state {
                    let mut f = f.borrow_mut();
                    f.0 += 1;
                    if f.1.elapsed() >= Duration::from_secs(1) {
                        eprintln!("fps: {}", f.0);
                        *f = (0, Instant::now());
                    }
                }
            })
            .ok();
    }

    ui.run()
}
