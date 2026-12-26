//! Categories: the sidebar's and Settings' menus, the New category dialog, and moving apps
//! by menu or by dragging (docs/ux/screens/main-window.md §4, interactions.md §4).

use std::path::Path;

use molt_core::AppKey;
use molt_core::config::{Config, find_category};
use molt_engine::command::Place;
use molt_engine::event::{ToastAction, ToastLevel};
use molt_engine::{Ack, Command};
use slint::{ComponentHandle, ModelRc, VecModel};

use super::settings::pick;
use super::{App, Line, Pending, with};
use crate::text;
use crate::ui::{CategoryMenu, Dialog, DialogKind, Drag, MainWindow, MoveItem, Ui};

/// What an open menu is about. Kept by name: the list may change while the menu is open.
#[derive(Debug, Default)]
pub struct State {
    moving: Vec<AppKey>,
    /// The move menu's categories, in its order; `None` is "No category".
    targets: Vec<Option<String>>,
    category: String,
}

pub fn install(window: &MainWindow) {
    let ui = window.global::<Ui>();
    ui.on_row_menu(|i| with(|a| a.row_menu(i as usize)));
    ui.on_move_menu(|only_shown| with(|a| a.move_menu(only_shown)));
    ui.on_move_pick(|i| with(|a| a.move_picked(i)));
    ui.on_category_menu_for(|i| with(|a| a.category_menu(i)));
    ui.on_category_action(|what| with(|a| a.category_action(&what)));
    ui.on_new_category(|| with(|a| a.ask_new_category(Vec::new())));
    ui.on_dialog_pick_folder(|name| with(|a| a.pick_dialog_folder(&name)));
    ui.on_drag_started(|i| with(|a| a.drag_started(i as usize)));
    ui.on_drag_over(|gap| with(|a| a.drag_over(gap)));
    ui.on_drag_ended(|to, line| with(|a| a.drag_ended(to, line)));
    ui.on_nudge(|by| with(|a| a.nudge(by)));
}

/// Why a category can't be called `name`; `old` is its present name, if it has one.
fn name_problem(config: &Config, name: &str, old: Option<&str>) -> Option<String> {
    if name.is_empty() {
        return Some("Give the category a name.".into());
    }
    find_category(config, name)
        .filter(|c| Some(c.name.as_str()) != old)
        .map(|c| format!("There is already a {} category.", c.name))
}

fn folder_problem(name: &str, dir: &str) -> Option<String> {
    if dir.is_empty() {
        Some(format!("Choose a folder for {name}."))
    } else if !Path::new(dir).is_absolute() {
        Some("Enter a full path, starting from a drive or /.".into())
    } else {
        None
    }
}

fn names(apps: &[AppKey]) -> String {
    match apps {
        [one] => one.repo.repo.clone(),
        many => text::plural(many.len(), "app", "apps"),
    }
}

impl App {
    // ---- moving apps ---------------------------------------------------------------------------

    /// A right-click: on a ticked row it is about all the ticked ones, as dragging is.
    fn row_menu(&mut self, i: usize) -> bool {
        self.point_at(i) && self.move_menu(false)
    }

    /// Highlight a row without losing the ticks it is part of.
    fn point_at(&mut self, i: usize) -> bool {
        let Some(Line::App(key)) = self.lines.get(i).cloned() else {
            return false;
        };
        if !self.model.ticked.contains(&key) {
            self.model.ticked.clear();
        }
        self.model.cursor = Some(key);
        self.render();
        true
    }

    /// Fill the move menu. `only_shown`: for the app in the details pane alone.
    fn move_menu(&mut self, only_shown: bool) -> bool {
        let apps = if only_shown {
            self.model.cursor.clone().into_iter().collect()
        } else {
            self.model.move_targets()
        };
        if apps.is_empty() {
            return false;
        }
        let mut targets: Vec<Option<String>> = Vec::new();
        for c in &self.model.config.categories {
            targets.push(Some(c.name.clone()));
        }
        if !targets.is_empty() {
            targets.push(None);
        }
        let items: Vec<MoveItem> = targets
            .iter()
            .map(|t| MoveItem {
                title: t.as_deref().unwrap_or("No category").into(),
                here: self.model.not_in(&apps, t.as_deref()).is_empty(),
            })
            .collect();
        let can = |by| !only_shown && self.model.nudged(by).is_some();
        let (up, down) = (can(-1), can(1));
        self.ui(|ui| {
            ui.set_move_order(!only_shown);
            ui.set_move_can_up(up);
            ui.set_move_can_down(down);
            ui.set_move_title(format!("Move {} to", names(&apps)).into());
            ui.set_move_items(ModelRc::new(VecModel::from(items)));
        });
        self.categories.moving = apps;
        self.categories.targets = targets;
        true
    }

    /// -1 is "New category…".
    fn move_picked(&mut self, i: i32) {
        let apps = std::mem::take(&mut self.categories.moving);
        if i < 0 {
            return self.ask_new_category(apps);
        }
        if let Some(to) = self.categories.targets.get(i as usize).cloned() {
            self.move_apps(&apps, to);
        }
    }

    fn move_apps(&mut self, apps: &[AppKey], to: Option<String>) {
        let keys = self.model.not_in(apps, to.as_deref());
        if keys.is_empty() {
            return;
        }
        let one = keys.len() == 1;
        let done = match &to {
            Some(c) if one => format!("{} is now in {c}.", names(&keys)),
            Some(c) => format!("Moved {} to {c}.", names(&keys)),
            None if one => format!("{} is no longer in a category.", names(&keys)),
            None => format!("{} are no longer in a category.", names(&keys)),
        };
        self.send_undoable(Command::MoveToCategory { keys, category: to }, done);
    }

    /// Say what was done, with Undo. When files moved, the engine's own toast says so.
    fn send_undoable(&self, command: Command, done: String) {
        self.send_then(command, move |a, ack| {
            if let Ack::Undoable { undo } = ack {
                a.toast(&done, ToastLevel::Success, Some(ToastAction::Undo { undo }));
            }
        });
    }

    fn drag_started(&mut self, i: usize) {
        if !self.point_at(i) {
            return;
        }
        self.categories.moving = self.model.move_targets();
        self.model.dragging = true;
        let label = names(&self.categories.moving);
        if let Some(w) = self.window.upgrade() {
            w.global::<Drag>().set_label(label.into());
        }
        self.render();
    }

    fn drag_over(&self, gap: i32) -> i32 {
        match self.model.reordered(&self.categories.moving, gap as usize) {
            None => -2,
            Some(order) if self.model.in_order(&order) => -1,
            Some(_) => gap,
        }
    }

    /// One place up or down. Says which row the highlighted app will be on.
    fn nudge(&mut self, by: i32) -> i32 {
        if self.model.sort.is_some() {
            self.toast(
                "The list is sorted. Click the sorted heading until its arrow goes to get your own order back.",
                ToastLevel::Info,
                None,
            );
            return -1;
        }
        let Some(order) = self.model.nudged(by) else {
            return -1;
        };
        self.send(Command::ReorderApps { order });
        let at = |l: &Line| matches!(l, Line::App(k) if Some(k) == self.model.cursor.as_ref());
        self.lines.iter().position(at).map_or(-1, |i| i as i32 + by)
    }

    /// `to`: a category's place, -1 for no category, less for nowhere. `line`: the row to
    /// put them above, less than 0 for none.
    fn drag_ended(&mut self, to: i32, line: i32) {
        self.model.dragging = false;
        let apps = std::mem::take(&mut self.categories.moving);
        if to == -1 {
            self.move_apps(&apps, None);
        } else if let Some(name) = self.category_name(to) {
            self.move_apps(&apps, Some(name));
        } else if line >= 0
            && let Some(order) = self.model.reordered(&apps, line as usize)
        {
            self.send(Command::ReorderApps { order });
        }
        self.render();
    }

    /// The table was rebuilt, and the row being dragged went with it.
    pub(super) fn drop_drag(&mut self, window: &MainWindow) {
        self.model.dragging = false;
        self.categories.moving.clear();
        window.global::<Drag>().set_active(false);
    }

    // ---- one category --------------------------------------------------------------------------

    fn category_name(&self, i: i32) -> Option<String> {
        let i = usize::try_from(i).ok()?;
        Some(self.model.config.categories.get(i)?.name.clone())
    }

    fn category_menu(&mut self, i: i32) -> bool {
        let Some(name) = self.category_name(i) else {
            return false;
        };
        let apps = self.model.members(&name);
        let last = self.model.config.categories.len() as i32 - 1;
        self.ui(|ui| {
            ui.set_category_menu(CategoryMenu {
                can_up: i > 0,
                can_down: i < last,
                can_remove: apps == 0,
                remove: match apps {
                    0 => "Remove category".into(),
                    1 => "Remove category (move its app out first)".into(),
                    n => format!("Remove category (move its {n} apps out first)").into(),
                },
            });
        });
        self.categories.category = name;
        true
    }

    fn category_action(&mut self, what: &str) {
        let name = self.categories.category.clone();
        let Some(dir) = find_category(&self.model.config, &name).map(|c| c.dir.clone()) else {
            return;
        };
        match what {
            "rename" => self.ask(
                Pending::RenameCategory(name.clone()),
                Dialog {
                    kind: DialogKind::Prompt,
                    title: format!("Rename {name}").into(),
                    text: name.into(),
                    placeholder: "Name".into(),
                    ok: "Rename".into(),
                    ..Dialog::default()
                },
            ),
            "folder" => pick(
                &self.window,
                &format!("Select the folder for {name}"),
                true,
                Some(dir),
                move |a, dir| a.set_category_folder(name, dir.to_string_lossy().into_owned()),
            ),
            "open" => self.send(Command::OpenPlace {
                place: Place::Category(name),
            }),
            "up" => self.shift_category(&name, -1),
            "down" => self.shift_category(&name, 1),
            "remove" => self.send(Command::RemoveCategory { name }),
            _ => {}
        }
    }

    fn set_category_folder(&mut self, name: String, dir: String) {
        let old = find_category(&self.model.config, &name).map(|c| c.dir.as_str());
        if old == Some(dir.as_str()) {
            return;
        }
        let done = format!("{name} now uses {dir}.");
        let command = Command::EditCategory {
            name,
            rename: None,
            dir: Some(dir),
        };
        self.send_undoable(command, done);
    }

    fn shift_category(&mut self, name: &str, by: isize) {
        let categories = &self.model.config.categories;
        let mut order: Vec<String> = categories.iter().map(|c| c.name.clone()).collect();
        if let Some(i) = order.iter().position(|n| n == name)
            && let Some(j) = i.checked_add_signed(by)
            && j < order.len()
        {
            order.swap(i, j);
            self.send(Command::ReorderCategories { order });
        }
    }

    // ---- dialogs ---------------------------------------------------------------------------------

    /// `then_move`: apps to put in the category once it exists.
    fn ask_new_category(&mut self, then_move: Vec<AppKey>) {
        let body = if then_move.is_empty() {
            "Each portable app in this category gets its own folder inside the one you choose."
                .into()
        } else {
            format!(
                "{} will be moved to it. Each portable app gets its own folder inside the one you choose.",
                names(&then_move)
            )
        };
        self.ui(|ui| ui.set_dialog_folder(Default::default()));
        self.ask(
            Pending::NewCategory(then_move),
            Dialog {
                kind: DialogKind::Prompt,
                title: "New category".into(),
                body: body.into(),
                placeholder: "Name".into(),
                ok: "Create".into(),
                ask_folder: true,
                ..Dialog::default()
            },
        );
    }

    fn pick_dialog_folder(&mut self, name: &str) {
        let title = match name.trim() {
            "" => "Select the folder for the new category".into(),
            name => format!("Select the folder for {name}"),
        };
        let start = self.model.config.portable_root.clone();
        pick(&self.window, &title, true, start, |a, dir| {
            a.ui(|ui| ui.set_dialog_folder(dir.to_string_lossy().as_ref().into()));
        });
    }

    pub(super) fn create_category(&mut self, name: String, then_move: Vec<AppKey>) {
        let mut dir = String::new();
        self.ui(|ui| dir = ui.get_dialog_folder().trim().to_owned());
        let problem =
            name_problem(&self.model.config, &name, None).or_else(|| folder_problem(&name, &dir));
        if let Some(problem) = problem {
            // Still open, for another try.
            self.pending = Some(Pending::NewCategory(then_move));
            return self.dialog_error(&problem);
        }
        self.close_dialog();
        let command = Command::AddCategory {
            name: name.clone(),
            dir,
        };
        self.send_then(command, move |a, _| {
            a.toast(
                &format!("Added the {name} category."),
                ToastLevel::Success,
                None,
            );
            // The window may not have heard of the category yet, so this goes to the engine
            // as it is.
            if !then_move.is_empty() {
                let done = format!("Added {name} and moved {} to it.", names(&then_move));
                let command = Command::MoveToCategory {
                    keys: then_move,
                    category: Some(name),
                };
                a.send_undoable(command, done);
            }
        });
    }

    pub(super) fn rename_category(&mut self, old: String, new: String) {
        if let Some(problem) = name_problem(&self.model.config, &new, Some(&old)) {
            self.pending = Some(Pending::RenameCategory(old));
            return self.dialog_error(&problem);
        }
        self.close_dialog();
        if new == old {
            return;
        }
        let done = format!("Renamed {old} to {new}.");
        let command = Command::EditCategory {
            name: old,
            rename: Some(new),
            dir: None,
        };
        self.send_undoable(command, done);
    }
}

#[cfg(test)]
mod tests {
    use molt_core::config::Category;

    use super::*;

    #[test]
    fn category_names_and_folders_are_checked_before_they_are_sent() {
        let config = Config {
            categories: vec![Category {
                name: "Games".into(),
                dir: "/games".into(),
                extra: Default::default(),
            }],
            ..Config::default()
        };
        assert!(name_problem(&config, "", None).is_some());
        assert!(name_problem(&config, "games", None).is_some());
        assert_eq!(name_problem(&config, "Tools", None), None);
        // Only the capitals change.
        assert_eq!(name_problem(&config, "GAMES", Some("Games")), None);

        assert!(folder_problem("Tools", "").is_some());
        assert!(folder_problem("Tools", "tools").is_some());
        let here = std::env::temp_dir().to_string_lossy().into_owned();
        assert_eq!(folder_problem("Tools", &here), None);
    }
}
