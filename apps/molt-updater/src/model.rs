//! The window's own copy of the library, kept current by engine events, and what the
//! user has filtered and selected. No toolkit code: `main.rs` turns it into Slint models.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use molt_core::config::{AppDef, Config, ConfigError, find_category};
use molt_core::status::{AppSnapshot, Operation, RowState};
use molt_core::{AppKey, Timestamp};
use molt_engine::Command;
use molt_engine::command::{EngineSnapshot, Selection, UpdateScope};
use molt_engine::event::{Banner, Event, TokenStatus};
use molt_github::Quota;

use crate::text::Progress;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Chip {
    #[default]
    All,
    Updates,
    Failed,
    NotInstalled,
    Held,
}

impl Chip {
    pub const ALL: [Chip; 5] = [
        Chip::All,
        Chip::Updates,
        Chip::Failed,
        Chip::NotInstalled,
        Chip::Held,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Chip::All => "All",
            Chip::Updates => "Updates",
            Chip::Failed => "Failed",
            Chip::NotInstalled => "Not installed",
            Chip::Held => "Paused & skipped",
        }
    }

    fn holds(self, app: &AppSnapshot) -> bool {
        use RowState as S;
        match self {
            Chip::All => true,
            // Apps being updated stay in view until they are done.
            Chip::Updates => matches!(
                app.state,
                S::UpdateAvailable
                    | S::Queued { .. }
                    | S::ClosingApp
                    | S::Downloading
                    | S::Verifying { .. }
                    | S::Installing { .. }
                    | S::WaitingInstaller { .. }
            ),
            Chip::Failed => failed(&app.state),
            Chip::NotInstalled => !app.present() && app.state != S::Loading,
            Chip::Held => app.flags.paused || app.state == S::Skipped,
        }
    }
}

/// row-states.md §2.4: failures and states needing the user.
pub fn failed(s: &RowState) -> bool {
    use RowState as S;
    matches!(
        s,
        S::Failed { .. }
            | S::AppRunning { .. }
            | S::ChooseDownload { .. }
            | S::RateLimited { .. }
            | S::BadToken { .. }
            | S::RepoMissing
            | S::NoReleases { .. }
            | S::TypeUnavailable { .. }
            | S::InstallerUnfinished
            | S::FinishByHand
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    All,
    Uncategorised,
    Category(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Owner,
    /// Newest first.
    Released,
    /// What needs attention first.
    Status,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub column: Column,
    pub reversed: bool,
}

/// What a sort goes by that changes while jobs run: the status, and the release date.
type Standing = (u8, Option<Timestamp>);

fn standing(app: &AppSnapshot) -> Standing {
    use RowState as S;
    let rank = match &app.state {
        s if failed(s) => 0,
        S::UpdateAvailable | S::AvailableToInstall => 1,
        s if s.is_working() => 2,
        S::Current | S::Updated | S::Installed => 3,
        _ => 4,
    };
    (rank, app.latest.as_ref().and_then(|l| l.published_at))
}

/// One line of the table.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Group {
        scope: Scope,
        apps: usize,
        updates: usize,
        collapsed: bool,
    },
    App(AppKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Jobs {
    pub checking: usize,
    /// For GitHub.
    pub waiting: usize,
    pub updating: usize,
    pub moving: usize,
    pub queued: usize,
}

#[derive(Debug, Default)]
pub struct Model {
    pub config: Config,
    pub config_error: Option<ConfigError>,
    pub ready: bool,
    pub apps: HashMap<AppKey, AppSnapshot>,
    pub progress: HashMap<AppKey, Progress>,
    /// What each app's last job was, so Retry repeats it.
    last_op: HashMap<AppKey, Operation>,
    pub quota: Option<Quota>,
    pub banners: Vec<Banner>,
    /// Known from the first snapshot on.
    pub token: Option<TokenStatus>,

    pub chip: Chip,
    pub scope: Scope,
    pub query: String,
    pub collapsed: HashSet<String>,
    /// `None`: the user's own order.
    pub sort: Option<Sort>,
    /// What the table is sorted by. It stands still while jobs run, so that rows don't jump
    /// about under the pointer.
    standings: HashMap<AppKey, Standing>,
    /// The highlighted row, shown in the details pane.
    pub cursor: Option<AppKey>,
    /// Ticked rows: with 2 or more, the toolbar acts on them.
    pub ticked: HashSet<AppKey>,
    /// Rows are being dragged, so "No category" is a place to drop them.
    pub dragging: bool,
}

impl Model {
    pub fn load(&mut self, s: EngineSnapshot) {
        self.config = s.config;
        self.config_error = s.config_error;
        self.apps = s.apps.into_iter().map(|a| (a.key.clone(), a)).collect();
        self.quota = s.quota;
        self.banners = s.banners;
        self.token = Some(s.token);
        self.ready = true;
    }

    /// Apply one engine event. Toasts and shutdown are the caller's.
    pub fn apply(&mut self, event: &Event) {
        match event {
            Event::AppState { app } => {
                if app.state != RowState::Downloading {
                    self.progress.remove(&app.key);
                }
                self.apps.insert(app.key.clone(), app.clone());
            }
            Event::AppRemoved { key } => {
                self.apps.remove(key);
                self.ticked.remove(key);
                if self.cursor.as_ref() == Some(key) {
                    self.cursor = None;
                }
            }
            Event::AppRekeyed { from, to, .. } => {
                if let Some(mut app) = self.apps.remove(from) {
                    app.key = to.clone();
                    self.apps.entry(to.clone()).or_insert(app);
                }
                if let Some(op) = self.last_op.remove(from) {
                    self.last_op.insert(to.clone(), op);
                }
                if self.ticked.remove(from) {
                    self.ticked.insert(to.clone());
                }
                if self.cursor.as_ref() == Some(from) {
                    self.cursor = Some(to.clone());
                }
            }
            Event::ConfigChanged { config } => {
                self.follow_rename(config);
                self.config = (**config).clone();
                self.config_error = None;
                if let Scope::Category(c) = &self.scope
                    && find_category(&self.config, c).is_none()
                {
                    self.scope = Scope::All;
                }
            }
            Event::ConfigUnreadable { error, at_launch } if *at_launch => {
                self.config_error = Some(error.clone());
            }
            Event::JobStarted {
                app: Some(key), op, ..
            } => {
                self.last_op.insert(key.clone(), *op);
            }
            Event::Progress {
                app: Some(key),
                bytes,
                total,
                ..
            } => {
                self.progress.insert(key.clone(), (*bytes, *total));
            }
            Event::Banner { banner } => {
                self.banners.retain(|b| b.kind() != banner.kind());
                self.banners.push(banner.clone());
            }
            Event::BannerCleared { kind } => self.banners.retain(|b| b.kind() != *kind),
            Event::TokenChanged { status } => self.token = Some(*status),
            Event::Quota { quota } => self.quota = Some(*quota),
            _ => {}
        }
    }

    /// A category with a new name in the same place was renamed (or a rename was undone):
    /// it stays selected, and stays collapsed.
    fn follow_rename(&mut self, new: &Config) {
        let old = &self.config.categories;
        if old.len() != new.categories.len() {
            return;
        }
        for (was, is) in old.iter().zip(&new.categories) {
            let gone = !new.categories.iter().any(|c| c.name == was.name);
            let fresh = !old.iter().any(|c| c.name == is.name);
            if gone && fresh {
                if self.scope == Scope::Category(was.name.clone()) {
                    self.scope = Scope::Category(is.name.clone());
                }
                if self.collapsed.remove(&was.name) {
                    self.collapsed.insert(is.name.clone());
                }
            }
        }
    }

    /// The apps a move applies to: every ticked app on show when the highlighted one is
    /// among them, else only the highlighted one.
    pub fn move_targets(&self) -> Vec<AppKey> {
        let Some(cursor) = &self.cursor else {
            return Vec::new();
        };
        if self.ticked.contains(cursor) {
            return keys(self.visible(), |a| self.ticked.contains(&a.key));
        }
        vec![cursor.clone()]
    }

    /// Those of `apps` that aren't in the category yet (`None`: in any category).
    pub fn not_in(&self, apps: &[AppKey], category: Option<&str>) -> Vec<AppKey> {
        let to = category.map_or(Scope::Uncategorised, |c| Scope::Category(c.into()));
        apps.iter()
            .filter(|k| self.def(k).is_some_and(|d| self.category_of(d) != to))
            .cloned()
            .collect()
    }

    /// Every app in its new order once `moving` is dropped just above line `gap`. They go
    /// between apps of their own group only, so that a drop a little off never moves files:
    /// `None` anywhere else, and while the table is sorted by a column.
    pub fn reordered(&self, moving: &[AppKey], gap: usize) -> Option<Vec<AppKey>> {
        if self.sort.is_some() {
            return None;
        }
        let group = |k: &AppKey| self.def(k).map(|d| self.category_of(d));
        let home = group(moving.first()?)?;
        if moving.iter().any(|k| group(k).as_ref() != Some(&home)) {
            return None;
        }
        let lines = self.lines();
        let (above, below) = lines.split_at_checked(gap)?;
        let near = |l: &Line| match l {
            Line::App(k) if group(k).as_ref() == Some(&home) => Some(k.clone()),
            _ => None,
        };
        // The nearest app that stays put says where the others go.
        let stays = |k: &AppKey| !moving.contains(k);
        let after = above.iter().rev().map_while(near).find(stays);
        let before = below.iter().map_while(near).find(stays);
        let beside_own = above.last().and_then(near).or(below.first().and_then(near));
        beside_own?;
        let mut order: Vec<AppKey> = self.config.apps.iter().map(AppDef::key).collect();
        order.retain(stays);
        let at = match (after, before) {
            (Some(k), _) => order.iter().position(|o| *o == k)? + 1,
            (None, Some(k)) => order.iter().position(|o| *o == k)?,
            (None, None) => return Some(self.config.apps.iter().map(AppDef::key).collect()),
        };
        order.splice(at..at, moving.iter().cloned());
        // Back where they were, as the group shows it.
        let now = self.config.apps.iter().map(AppDef::key);
        let shown = |k: &AppKey| group(k).as_ref() == Some(&home);
        if now
            .clone()
            .filter(shown)
            .eq(order.iter().filter(|k| shown(k)).cloned())
        {
            return Some(now.collect());
        }
        Some(order)
    }

    /// Whether `order` is the order the apps are in now.
    pub fn in_order(&self, order: &[AppKey]) -> bool {
        self.config
            .apps
            .iter()
            .map(AppDef::key)
            .eq(order.iter().cloned())
    }

    /// The new order with the highlighted app, or the ticked ones, one place up or down.
    pub fn nudged(&self, by: i32) -> Option<Vec<AppKey>> {
        let moving = self.move_targets();
        let lines = self.lines();
        let is_moving = |l: &Line| matches!(l, Line::App(k) if moving.contains(k));
        let gap = if by < 0 {
            lines.iter().position(is_moving)?.checked_sub(1)?
        } else {
            lines.iter().rposition(is_moving)? + 2
        };
        self.reordered(&moving, gap).filter(|o| !self.in_order(o))
    }

    /// Highlight an app, and drop whatever filter or collapsed group hides it.
    pub fn reveal(&mut self, key: &AppKey) {
        self.cursor = Some(key.clone());
        self.ticked.clear();
        if !self.visible().iter().any(|a| a.key == *key) {
            self.scope = Scope::All;
            self.chip = Chip::All;
            self.query.clear();
        }
        if let Some(scope) = self.def(key).map(|d| self.category_of(d)) {
            self.collapsed.remove(scope_id(&scope));
        }
    }

    /// How many apps are in a category.
    pub fn members(&self, category: &str) -> usize {
        let scope = Scope::Category(category.into());
        let apps = self.config.apps.iter();
        apps.filter(|d| self.category_of(d) == scope).count()
    }

    fn category_of(&self, def: &AppDef) -> Scope {
        def.category
            .as_deref()
            .and_then(|c| find_category(&self.config, c))
            .map_or(Scope::Uncategorised, |c| Scope::Category(c.name.clone()))
    }

    fn in_scope(&self, def: &AppDef) -> bool {
        self.scope == Scope::All || self.category_of(def) == self.scope
    }

    fn matches(&self, def: &AppDef) -> bool {
        let q = self.query.trim().to_lowercase();
        q.is_empty()
            || format!("{}/{}", def.owner, def.repo)
                .to_lowercase()
                .contains(&q)
            || def
                .category
                .as_deref()
                .is_some_and(|c| c.to_lowercase().contains(&q))
    }

    /// Tracked apps in config order, with their rows.
    fn tracked(&self) -> impl Iterator<Item = (&AppDef, &AppSnapshot)> {
        self.config
            .apps
            .iter()
            .filter_map(|d| self.apps.get(&d.key()).map(|a| (d, a)))
    }

    /// A click on a heading: sort by it, then the other way round, then not at all. When
    /// the order is out of date, the click brings it up to date. `None`: not at all.
    pub fn sort_by(&mut self, column: Option<Column>) {
        let now = self.sort.filter(|s| Some(s.column) == column);
        let outdated = now.is_some() && self.sort_outdated();
        self.take_standings();
        if outdated {
            return;
        }
        self.sort = match (now, column) {
            (Some(s), _) if s.reversed => None,
            (Some(s), _) => Some(Sort {
                reversed: true,
                ..s
            }),
            (None, column) => column.map(|column| Sort {
                column,
                reversed: false,
            }),
        };
    }

    /// Bring the order up to date, unless jobs are running.
    pub fn settle(&mut self) {
        if !self.apps.values().any(|a| a.state.is_working()) {
            self.take_standings();
        }
    }

    fn take_standings(&mut self) {
        let apps = self.apps.iter();
        self.standings = apps.map(|(k, a)| (k.clone(), standing(a))).collect();
    }

    /// Whether the apps would be in another order if they were sorted now.
    pub fn sort_outdated(&self) -> bool {
        let keys = |v: Vec<&AppSnapshot>| v.into_iter().map(|a| a.key.clone()).collect::<Vec<_>>();
        self.sort
            .is_some_and(|s| matches!(s.column, Column::Released | Column::Status))
            && keys(self.visible()) != keys(self.visible_by(standing))
    }

    /// The visible set: scope, chip, then search (main-window.md §1). Collapsed groups
    /// still count: collapsing hides rows, it doesn't filter them.
    pub fn visible(&self) -> Vec<&AppSnapshot> {
        self.visible_by(|a| {
            let known = self.standings.get(&a.key).copied();
            known.unwrap_or_else(|| standing(a))
        })
    }

    fn visible_by(&self, standing: impl Fn(&AppSnapshot) -> Standing) -> Vec<&AppSnapshot> {
        let mut out: Vec<(usize, &AppSnapshot)> = self
            .tracked()
            .filter(|(d, a)| self.in_scope(d) && self.chip.holds(a) && self.matches(d))
            .map(|(d, a)| {
                // Apps with no category come last, as in the sidebar.
                let group = match self.category_of(d) {
                    Scope::Category(c) => self.config.categories.iter().position(|x| x.name == c),
                    _ => None,
                }
                .unwrap_or(usize::MAX);
                (group, a)
            })
            .collect();
        if let Some(sort) = self.sort {
            let name = |a: &AppSnapshot| a.key.repo.repo.to_lowercase();
            out.sort_by_cached_key(|(_, a)| name(a));
            let turned = |o: Ordering| if sort.reversed { o.reverse() } else { o };
            match sort.column {
                Column::Name => out.sort_by(|(_, a), (_, b)| turned(name(a).cmp(&name(b)))),
                Column::Owner => {
                    let owner = |a: &AppSnapshot| a.key.repo.owner.to_lowercase();
                    out.sort_by(|(_, a), (_, b)| turned(owner(a).cmp(&owner(b))));
                }
                Column::Status => {
                    out.sort_by(|(_, a), (_, b)| turned(standing(a).0.cmp(&standing(b).0)));
                }
                // Unknown dates come last either way.
                Column::Released => {
                    out.sort_by(|(_, a), (_, b)| match (standing(a).1, standing(b).1) {
                        (Some(a), Some(b)) => turned(b.cmp(&a)),
                        (a, b) => b.is_some().cmp(&a.is_some()),
                    })
                }
            }
        }
        out.sort_by_key(|(group, _)| *group);
        out.into_iter().map(|(_, a)| a).collect()
    }

    pub fn def(&self, key: &AppKey) -> Option<&AppDef> {
        self.config.apps.iter().find(|d| d.key() == *key)
    }

    /// The table: grouped by category when all apps are shown and categories exist.
    pub fn lines(&self) -> Vec<Line> {
        let visible = self.visible();
        if self.scope != Scope::All || self.config.categories.is_empty() {
            return visible.iter().map(|a| Line::App(a.key.clone())).collect();
        }
        let mut out: Vec<Line> = Vec::new();
        for app in visible {
            let scope = self
                .def(&app.key)
                .map_or(Scope::Uncategorised, |d| self.category_of(d));
            let same = out.iter().rev().find_map(|l| match l {
                Line::Group { scope, .. } => Some(scope),
                Line::App(_) => None,
            }) == Some(&scope);
            if !same {
                out.push(Line::Group {
                    collapsed: self.collapsed.contains(scope_id(&scope)),
                    scope,
                    apps: 0,
                    updates: 0,
                });
            }
            let mut hidden = false;
            if let Some(Line::Group {
                apps,
                updates,
                collapsed,
                ..
            }) = out
                .iter_mut()
                .rev()
                .find(|l| matches!(l, Line::Group { .. }))
            {
                *apps += 1;
                *updates += usize::from(app.state == RowState::UpdateAvailable);
                hidden = *collapsed;
            }
            if !hidden {
                out.push(Line::App(app.key.clone()));
            }
        }
        out
    }

    /// Chip labels with how many apps each holds in the current scope.
    pub fn chips(&self) -> Vec<(Chip, usize)> {
        Chip::ALL
            .into_iter()
            .map(|c| {
                let n = self
                    .tracked()
                    .filter(|(d, a)| self.in_scope(d) && c.holds(a))
                    .count();
                (c, n)
            })
            .filter(|(c, n)| *c != Chip::Held || *n > 0 || self.chip == Chip::Held)
            .collect()
    }

    /// The sidebar: (scope, apps, updates).
    pub fn scopes(&self) -> Vec<(Scope, usize, usize)> {
        let mut scopes = vec![Scope::All];
        if !self.config.categories.is_empty() {
            scopes.extend(
                self.config
                    .categories
                    .iter()
                    .map(|c| Scope::Category(c.name.clone())),
            );
            scopes.push(Scope::Uncategorised);
        }
        scopes
            .into_iter()
            .map(|s| {
                let (mut n, mut updates) = (0, 0);
                for (d, a) in self.tracked() {
                    if s == Scope::All || self.category_of(d) == s {
                        n += 1;
                        updates += usize::from(a.state == RowState::UpdateAvailable);
                    }
                }
                (s, n, updates)
            })
            .filter(|(s, n, _)| {
                *s != Scope::Uncategorised || *n > 0 || self.scope == *s || self.dragging
            })
            .collect()
    }

    /// The apps the toolbar acts on: the ticked ones when there are 2 or more, else the
    /// visible set.
    fn targets(&self) -> (Vec<&AppSnapshot>, bool) {
        let visible = self.visible();
        let ticked: Vec<_> = visible
            .iter()
            .copied()
            .filter(|a| self.ticked.contains(&a.key))
            .collect();
        if ticked.len() >= 2 {
            (ticked, true)
        } else {
            (visible, false)
        }
    }

    pub fn has_selection(&self) -> bool {
        self.targets().1
    }

    pub fn filtered(&self) -> bool {
        self.scope != Scope::All || self.chip != Chip::All || !self.query.trim().is_empty()
    }

    pub fn check_targets(&self) -> Vec<AppKey> {
        keys(self.targets().0, |a| !a.state.is_working())
    }

    /// Update never installs something that isn't installed. Paused and skipped apps are
    /// left out unless they were ticked.
    pub fn update_targets(&self) -> Vec<AppKey> {
        let (apps, chosen) = self.targets();
        keys(apps, |a| {
            a.present()
                && (a.state == RowState::UpdateAvailable
                    || chosen && matches!(a.state, RowState::Paused | RowState::Skipped))
        })
    }

    pub fn install_targets(&self) -> Vec<AppKey> {
        let (apps, chosen) = self.targets();
        keys(apps, |a| {
            matches!(
                a.state,
                RowState::NotInstalled | RowState::AvailableToInstall
            ) && !a.present()
                && (chosen || !a.flags.paused)
        })
    }

    pub fn check_command(&self) -> Command {
        Command::Check {
            apps: if self.filtered() || self.has_selection() {
                Selection::Apps(self.check_targets())
            } else {
                Selection::All
            },
        }
    }

    pub fn update_command(&self) -> Command {
        Command::Update {
            apps: Selection::Apps(self.update_targets()),
            scope: UpdateScope::UpdatesOnly,
            include_held: self.has_selection(),
            dry_run: false,
        }
    }

    pub fn install_command(&self) -> Command {
        Command::Update {
            apps: Selection::Apps(self.install_targets()),
            scope: UpdateScope::InstallMissing,
            include_held: self.has_selection(),
            dry_run: false,
        }
    }

    /// Retry repeats the job that failed. When Molt doesn't know which it was (it was
    /// before a restart), it only checks.
    pub fn retry_command(&self, key: &AppKey) -> Command {
        match self.last_op.get(key) {
            Some(Operation::Update | Operation::Install) => {
                one(key, UpdateScope::UpdatesAndInstalls)
            }
            _ => Command::Check {
                apps: Selection::Apps(vec![key.clone()]),
            },
        }
    }

    /// Working rows, by what they are doing.
    pub fn jobs(&self) -> Jobs {
        let mut n = Jobs::default();
        for app in self.apps.values() {
            match app.state {
                RowState::Checking => n.checking += 1,
                RowState::WaitingGithub { .. } => n.waiting += 1,
                RowState::Queued { .. } => n.queued += 1,
                RowState::Moving { .. } => n.moving += 1,
                RowState::WaitingInstaller { .. } => {}
                ref s if s.is_working() => n.updating += 1,
                _ => {}
            }
        }
        n
    }
}

/// Update or install one app because the user asked for that app.
pub fn one(key: &AppKey, scope: UpdateScope) -> Command {
    Command::Update {
        apps: Selection::Apps(vec![key.clone()]),
        scope,
        include_held: true,
        dry_run: false,
    }
}

/// How a group is remembered as collapsed.
pub fn scope_id(s: &Scope) -> &str {
    match s {
        Scope::Category(c) => c,
        _ => "",
    }
}

fn keys(apps: Vec<&AppSnapshot>, want: impl Fn(&AppSnapshot) -> bool) -> Vec<AppKey> {
    apps.into_iter()
        .filter(|a| want(a))
        .map(|a| a.key.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use molt_core::config::Category;
    use molt_core::state::LatestRelease;
    use molt_core::status::{InstalledInfo, InstalledSource, RowFlags};
    use molt_core::{AppType, RepoRef};

    fn key(name: &str) -> AppKey {
        AppKey::new(RepoRef::new("acme", name), AppType::Portable)
    }

    fn model(apps: &[(&str, RowState, bool)]) -> Model {
        let mut m = Model::default();
        for (name, state, present) in apps {
            m.config
                .apps
                .push(AppDef::new(RepoRef::new("acme", *name), AppType::Portable));
            m.apps.insert(
                key(name),
                AppSnapshot {
                    key: key(name),
                    state: state.clone(),
                    flags: RowFlags::default(),
                    installed: present.then_some(InstalledInfo {
                        version: None,
                        source: InstalledSource::Record,
                        flavor: None,
                    }),
                    latest: None,
                    releases_behind: None,
                    asset: None,
                    skip_version: None,
                    checked_at: None,
                    notice: None,
                },
            );
        }
        m
    }

    #[test]
    fn update_takes_only_installed_apps_with_an_update() {
        let mut m = model(&[
            ("a", RowState::UpdateAvailable, true),
            ("b", RowState::AvailableToInstall, false),
            ("c", RowState::Paused, true),
            ("d", RowState::Skipped, true),
            ("e", RowState::Downloading, true),
        ]);
        assert_eq!(m.update_targets(), [key("a")]);
        assert_eq!(m.install_targets(), [key("b")]);
        // Ticking rows includes held ones, and leaves the others alone.
        m.ticked = [key("b"), key("c")].into();
        assert_eq!(m.update_targets(), [key("c")]);
        // A ticked row that is filtered out isn't acted on.
        m.ticked = [key("c"), key("d")].into();
        m.query = "acme/a".into();
        assert_eq!(m.update_targets(), [key("a")]);
    }

    #[test]
    fn retry_installs_only_when_the_failed_job_was_an_install() {
        let mut m = model(&[("a", RowState::RepoMissing, true)]);
        assert!(matches!(m.retry_command(&key("a")), Command::Check { .. }));
        m.last_op.insert(key("a"), Operation::Update);
        assert!(matches!(m.retry_command(&key("a")), Command::Update { .. }));
    }

    #[test]
    fn a_renamed_category_stays_selected_and_collapsed() {
        let mut m = model(&[("a", RowState::Current, true)]);
        let named = |names: &[&str]| Config {
            categories: names
                .iter()
                .map(|n| Category {
                    name: (*n).into(),
                    dir: "/x".into(),
                    extra: Default::default(),
                })
                .collect(),
            ..Config::default()
        };
        let becomes = |m: &mut Model, names: &[&str]| {
            let config = Box::new(named(names));
            m.apply(&Event::ConfigChanged { config });
        };
        becomes(&mut m, &["Games", "Tools"]);
        m.scope = Scope::Category("Games".into());
        m.collapsed.insert("Games".into());
        becomes(&mut m, &["Play", "Tools"]);
        assert_eq!(m.scope, Scope::Category("Play".into()));
        assert!(m.collapsed.contains("Play") && !m.collapsed.contains("Games"));
        // Changing places is not a rename.
        becomes(&mut m, &["Tools", "Play"]);
        assert_eq!(m.scope, Scope::Category("Play".into()));
        // Nor is going away.
        becomes(&mut m, &["Tools"]);
        assert_eq!(m.scope, Scope::All);
    }

    #[test]
    fn a_move_takes_all_ticked_apps_or_just_the_highlighted_one() {
        let apps = [
            ("a", RowState::Current, true),
            ("b", RowState::Current, true),
            ("c", RowState::Current, true),
        ];
        let mut m = model(&apps);
        assert!(m.move_targets().is_empty());
        m.ticked = [key("a"), key("b")].into();
        m.cursor = Some(key("c"));
        assert_eq!(m.move_targets(), [key("c")]);
        m.cursor = Some(key("a"));
        assert_eq!(m.move_targets(), [key("a"), key("b")]);
        // A ticked app the search hides stays where it is.
        m.query = "acme/a".into();
        assert_eq!(m.move_targets(), [key("a")]);
    }

    fn shown(m: &Model) -> String {
        m.visible()
            .iter()
            .map(|a| a.key.repo.repo.as_str())
            .collect()
    }

    #[test]
    fn a_heading_sorts_then_reverses_then_gives_the_own_order_back() {
        let mut m = model(&["b", "C", "a", "d"].map(|n| (n, RowState::Current, true)));
        for (name, days) in [("b", 1), ("a", 3), ("d", 2)] {
            m.apps.get_mut(&key(name)).unwrap().latest = Some(LatestRelease {
                tag: "v1".into(),
                version: "1".into(),
                name: None,
                published_at: Some(Timestamp(days)),
                notes: None,
                html_url: None,
            });
        }
        m.settle();
        let mut click = |c| {
            m.sort_by(Some(c));
            shown(&m)
        };
        assert_eq!(click(Column::Name), "abCd");
        assert_eq!(click(Column::Name), "dCba");
        assert_eq!(click(Column::Name), "bCad");
        // Newest first. The one with no date stays last.
        assert_eq!(click(Column::Released), "adbC");
        assert_eq!(click(Column::Released), "bdaC");
        // Another heading starts afresh; equal ones go by name.
        assert_eq!(click(Column::Owner), "abCd");
        // Within each group.
        m.config.categories.push(Category {
            name: "Games".into(),
            dir: "/games".into(),
            extra: Default::default(),
        });
        m.config.apps[3].category = Some("Games".into());
        assert_eq!(shown(&m), "dabC");
    }

    #[test]
    fn sorting_by_status_waits_for_the_jobs() {
        let mut m = model(&[
            ("a", RowState::Current, true),
            ("b", RowState::UpdateAvailable, true),
            ("c", RowState::RepoMissing, true),
        ]);
        m.sort_by(Some(Column::Status));
        assert_eq!(shown(&m), "cba");
        let to = |m: &mut Model, name: &str, state| {
            m.apps.get_mut(&key(name)).unwrap().state = state;
            m.settle();
        };
        to(&mut m, "b", RowState::Downloading);
        to(&mut m, "a", RowState::UpdateAvailable);
        assert_eq!(shown(&m), "cba");
        assert!(m.sort_outdated());
        // A click brings it up to date rather than turning it round.
        m.sort_by(Some(Column::Status));
        assert_eq!(shown(&m), "cab");
        assert!(!m.sort_outdated());
        to(&mut m, "c", RowState::Current);
        assert_eq!(shown(&m), "cab");
        to(&mut m, "b", RowState::Updated);
        assert_eq!(shown(&m), "abc");
    }

    #[test]
    fn apps_are_reordered_within_their_group_only() {
        let names = ["a", "b", "c", "d", "e"];
        let mut m = model(&names.map(|n| (n, RowState::Current, true)));
        m.config.categories.push(Category {
            name: "Games".into(),
            dir: "/games".into(),
            extra: Default::default(),
        });
        for i in [1, 3] {
            m.config.apps[i].category = Some("Games".into());
        }
        // Lines: 0 Games, 1 b, 2 d, 3 No category, 4 a, 5 c, 6 e.
        let order = |o: Option<Vec<AppKey>>| {
            o.map(|o| o.iter().map(|k| k.repo.repo.clone()).collect::<String>())
        };
        let drop = |m: &Model, apps: &[&str], gap| {
            let apps: Vec<_> = apps.iter().map(|a| key(a)).collect();
            order(m.reordered(&apps, gap))
        };
        assert_eq!(drop(&m, &["e"], 4).as_deref(), Some("eabcd"));
        assert_eq!(drop(&m, &["a"], 7).as_deref(), Some("bcdea"));
        assert_eq!(drop(&m, &["a", "e"], 6).as_deref(), Some("bcaed"));
        assert_eq!(drop(&m, &["b"], 3).as_deref(), Some("acdbe"));
        // Beside itself: no change. In another group, or from two groups: refused.
        assert_eq!(drop(&m, &["c"], 5).as_deref(), Some("abcde"));
        assert_eq!(drop(&m, &["c"], 6).as_deref(), Some("abcde"));
        assert_eq!(drop(&m, &["a"], 1), None);
        assert_eq!(drop(&m, &["a", "b"], 5), None);
        assert_eq!(drop(&m, &["a"], 8), None);

        m.sort_by(Some(Column::Name));
        assert_eq!(drop(&m, &["e"], 4), None);
        m.sort_by(None);

        m.cursor = Some(key("c"));
        assert_eq!(order(m.nudged(-1)).as_deref(), Some("cabde"));
        assert_eq!(order(m.nudged(1)).as_deref(), Some("abdec"));
        m.cursor = Some(key("a"));
        assert_eq!(m.nudged(-1), None);
        m.cursor = Some(key("d"));
        assert_eq!(m.nudged(1), None);
        m.cursor = Some(key("e"));
        assert_eq!(m.nudged(1), None);
    }

    #[test]
    fn groups_follow_category_order_and_collapse() {
        let mut m = model(&[
            ("a", RowState::Current, true),
            ("b", RowState::UpdateAvailable, true),
            ("c", RowState::Current, true),
        ]);
        m.config.categories = vec![Category {
            name: "Games".into(),
            dir: "/games".into(),
            extra: Default::default(),
        }];
        m.config.apps[0].category = Some("games".into());
        m.config.apps[1].category = Some("Games".into());
        m.collapsed.insert("Games".into());
        assert_eq!(
            m.lines(),
            [
                Line::Group {
                    scope: Scope::Category("Games".into()),
                    apps: 2,
                    updates: 1,
                    collapsed: true
                },
                Line::Group {
                    scope: Scope::Uncategorised,
                    apps: 1,
                    updates: 0,
                    collapsed: false
                },
                Line::App(key("c")),
            ]
        );
    }
}
