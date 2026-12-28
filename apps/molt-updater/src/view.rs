//! How the window was left: its size and place, and the view preferences that aren't in the
//! config. Read once at launch, and saved whenever they have changed and settled.
//!
//! Sizes are logical pixels. A position is in the units its desktop is laid out in: points on
//! macOS, physical pixels elsewhere. Anything else would shift between displays that are
//! scaled differently.

use molt_store::{MoltPaths, Store, WindowState};
use slint::winit_030::{WinitWindowAccessor, winit};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, PhysicalPosition, WindowPosition};

use super::{App, with};
use crate::model::{Column, Model, Sort};
use crate::ui::MainWindow;

/// How much of the title bar must be on a display, to be able to drag the window back.
const GRIP: f64 = 80.0;
const TITLE_BAR: f64 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

pub struct State {
    store: Store,
    /// What the file says.
    saved: WindowState,
    /// What it was a moment ago: a window that is still being dragged isn't saved.
    seen: WindowState,
}

impl State {
    pub fn load(paths: MoltPaths) -> Self {
        let store = Store::new(paths);
        let saved = store.load_window_state().unwrap_or_default();
        State {
            store,
            seen: saved.clone(),
            saved,
        }
    }
}

const COLUMNS: [(Column, &str); 4] = [
    (Column::Name, "name"),
    (Column::Owner, "owner"),
    (Column::Released, "released"),
    (Column::Status, "status"),
];

/// Put things back as they were. Before the window is shown. Returns when Activity was last
/// looked at.
pub fn restore(window: &MainWindow, state: &State, model: &mut Model) -> Option<i64> {
    let was = &state.saved;
    model.collapsed = was.collapsed_categories.iter().cloned().collect();
    model.sort = COLUMNS
        .iter()
        .find(|(_, name)| was.sort.as_deref() == Some(*name))
        .map(|(column, _)| Sort {
            column: *column,
            reversed: was.sort_reversed,
        });
    window.set_details_open(!was.details_hidden);

    let w = window.window();
    if let (Some(width), Some(height)) = (was.width, was.height) {
        w.set_size(LogicalSize::new(width as f32, height as f32));
    }
    let place = was.x.zip(was.y);
    if let Some((x, y)) = place {
        w.set_position(position(x, y));
    }
    w.set_maximized(was.maximized);
    let (Some((x, y)), false) = (place, was.maximized) else {
        return was.activity_seen;
    };
    // The displays are only known once the window exists. It is placed again then, because
    // a new window's position leaves out its title bar on macOS.
    let weak = window.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(window) = weak.upgrade() else {
            return;
        };
        let Ok(native) = window.window().winit_window().await else {
            return;
        };
        let (x, y) = on_a_display(&native, x, y);
        window.window().set_position(position(x, y));
    });
    was.activity_seen
}

fn position(x: i32, y: i32) -> WindowPosition {
    if cfg!(target_os = "macos") {
        LogicalPosition::new(x as f32, y as f32).into()
    } else {
        PhysicalPosition::new(x, y).into()
    }
}

/// Physical pixels in one unit of a position.
fn unit(scale: f64) -> f64 {
    if cfg!(target_os = "macos") {
        scale
    } else {
        1.0
    }
}

/// The saved place, or the middle of the main display when that place is on none of them.
fn on_a_display(native: &winit::window::Window, x: i32, y: i32) -> (i32, i32) {
    let area = |m: winit::monitor::MonitorHandle| {
        let unit = unit(m.scale_factor());
        Area {
            x: f64::from(m.position().x) / unit,
            y: f64::from(m.position().y) / unit,
            width: f64::from(m.size().width) / unit,
            height: f64::from(m.size().height) / unit,
        }
    };
    let displays: Vec<Area> = native.available_monitors().map(area).collect();
    let size = native.outer_size();
    let unit = unit(native.scale_factor());
    let window = Area {
        x: f64::from(x),
        y: f64::from(y),
        width: f64::from(size.width) / unit,
        height: f64::from(size.height) / unit,
    };
    let main = native.primary_monitor().map(area);
    match main.or(displays.first().copied()) {
        Some(main) if !reachable(window, &displays) => centred(window, main),
        _ => (x, y),
    }
}

fn reachable(window: Area, displays: &[Area]) -> bool {
    displays.iter().any(|d| {
        let across = (window.x + window.width).min(d.x + d.width) - window.x.max(d.x);
        let down = (window.y + TITLE_BAR).min(d.y + d.height) - window.y.max(d.y);
        across >= GRIP && down >= TITLE_BAR / 2.0
    })
}

fn centred(window: Area, display: Area) -> (i32, i32) {
    let middle = |at: f64, room: f64, needs: f64| (at + ((room - needs) / 2.0).max(0.0)) as i32;
    (
        middle(display.x, display.width, window.width),
        middle(display.y, display.height, window.height),
    )
}

impl App {
    /// The window as it is now. While it is maximized, minimized or full screen, the size
    /// and place it goes back to are kept.
    fn view_now(&self) -> WindowState {
        let mut now = self.view.seen.clone();
        let Some(window) = self.window.upgrade() else {
            return now;
        };
        let w = window.window();
        let size = w.size();
        if !w.is_minimized() && !w.is_fullscreen() && size.width > 0 && size.height > 0 {
            now.maximized = w.is_maximized();
            if !now.maximized {
                let scale = f64::from(w.scale_factor());
                let logical = |n: u32| (f64::from(n) / scale).round() as u32;
                now.width = Some(logical(size.width));
                now.height = Some(logical(size.height));
                let at = w.position();
                let place = |n: i32| (f64::from(n) / unit(scale)).round() as i32;
                now.x = Some(place(at.x));
                now.y = Some(place(at.y));
            }
        }
        now.activity_seen = self.activity.seen;
        now.details_hidden = !window.get_details_open();
        now.collapsed_categories = self.model.collapsed.iter().cloned().collect();
        now.collapsed_categories.sort();
        now.sort = self.model.sort.and_then(|s| {
            let (_, name) = COLUMNS.iter().find(|(c, _)| *c == s.column)?;
            Some((*name).into())
        });
        now.sort_reversed = self.model.sort.is_some_and(|s| s.reversed);
        now
    }

    /// Once a second: save the view when it has changed and then stayed the same.
    pub(super) fn keep_view(&mut self) {
        let now = self.view_now();
        let settled = now == self.view.seen;
        self.view.seen = now;
        if settled {
            self.save_view();
        }
    }

    fn save_view(&mut self) {
        if self.view.seen != self.view.saved {
            // Not worth telling anyone about: the window opens in its old place.
            let _ = self.view.store.save_window_state(&self.view.seen);
            self.view.saved = self.view.seen.clone();
        }
    }
}

/// The last word, when the event loop has ended.
pub fn save() {
    with(|a| {
        a.view.seen = a.view_now();
        a.save_view();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: f64, y: f64, width: f64, height: f64) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_window_left_on_a_display_that_is_gone_is_centred() {
        let main = area(0.0, 0.0, 1500.0, 900.0);
        let left = area(-1920.0, 0.0, 1920.0, 1080.0);
        let window = area(-1500.0, 100.0, 1200.0, 700.0);
        assert!(reachable(window, &[main, left]));
        assert!(!reachable(window, &[main]));
        assert_eq!(centred(window, main), (150, 100));
        // A corner of the title bar is enough; the rest of the window isn't.
        assert!(reachable(area(1400.0, 850.0, 1200.0, 700.0), &[main]));
        assert!(!reachable(area(1450.0, 100.0, 1200.0, 700.0), &[main]));
        assert!(!reachable(area(100.0, -300.0, 1200.0, 700.0), &[main]));
        // Too big for the display: its top left corner is what must show.
        assert_eq!(centred(area(0.0, 0.0, 2000.0, 1200.0), main), (0, 0));
    }
}
