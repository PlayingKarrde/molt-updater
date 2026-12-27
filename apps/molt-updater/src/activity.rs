//! The Activity view: what Molt did, newest first, and the last few entries of one app for
//! its details pane.

use std::collections::HashSet;

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use molt_core::activity::{ACTIVITY_KEPT, ActivityEntry, ActivityKind};
use molt_core::outcome::{AppResult, Outcome, SummaryCounts};
use molt_core::release::Verification;
use molt_core::status::Operation;
use molt_core::{AppKey, Timestamp};
use molt_engine::event::{ToastAction, ToastLevel};
use molt_engine::{Ack, Command, Query, Reply};
use slint::{ComponentHandle, ModelRc, VecModel};

use super::{App, with};
use crate::text;
use crate::ui::{Activity, ActivityChip, ActivityRow, IconFamily, MainWindow, StatusRole};

/// How many entries the details pane shows.
const HISTORY: usize = 5;

#[derive(Debug, Default)]
pub struct State {
    /// Newest first.
    entries: Vec<ActivityEntry>,
    chip: Chip,
    query: String,
    only: Option<AppKey>,
    open: HashSet<(Timestamp, u64)>,
    /// What each row of the list is; `None` for a day.
    shown: Vec<Option<ActivityEntry>>,
    /// Failures after this haven't been seen.
    pub seen: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Chip {
    #[default]
    All,
    Problems,
    Updates,
    Checks,
}

const CHIPS: [(Chip, &str); 4] = [
    (Chip::All, "All"),
    (Chip::Problems, "Problems"),
    (Chip::Updates, "Updates"),
    (Chip::Checks, "Checks"),
];

pub fn install(window: &MainWindow) {
    let ui = window.global::<Activity>();
    ui.on_show(|| with(App::open_activity));
    ui.on_search(|t| {
        with(|a| {
            a.activity.query = t.to_string();
            a.render_activity();
        });
    });
    ui.on_select_chip(|i| {
        with(|a| {
            a.activity.chip = CHIPS[(i as usize).min(CHIPS.len() - 1)].0;
            a.render_activity();
        });
    });
    ui.on_any_app(|| {
        with(|a| {
            a.activity.only = None;
            a.render_activity();
        });
    });
    ui.on_clear_filters(|| {
        with(|a| {
            a.clear_activity_filters();
            a.render_activity();
        });
    });
    ui.on_toggle(|i| with(|a| a.toggle_entry(i as usize)));
    ui.on_copy(|i| with(|a| a.copy_entries(i)));
    ui.on_show_app(|i| {
        with(|a| {
            if let Some(key) = a.entry(i as usize).and_then(|e| about(&e.kind)) {
                a.show_app(key);
            }
        });
    });
    ui.on_clear(|| {
        with(|a| {
            a.send_then(Command::ClearActivity, |a, ack| {
                a.load_activity();
                if let Ack::Undoable { undo } = ack {
                    a.toast(
                        "Cleared the activity history.",
                        ToastLevel::Success,
                        Some(ToastAction::Undo { undo }),
                    );
                }
            });
        });
    });
}

fn id(e: &ActivityEntry) -> (Timestamp, u64) {
    (e.at, e.id)
}

/// The one app an entry is about.
fn about(kind: &ActivityKind) -> Option<AppKey> {
    use ActivityKind as K;
    match kind {
        K::Job { result, .. } => Some(result.key.clone()),
        K::Retyped { to, .. } => Some(to.clone()),
        K::Relocated { moves } if moves.len() == 1 => Some(moves[0].key.clone()),
        K::Added { app } | K::Removed { app } => Some(app.clone()),
        _ => None,
    }
}

/// What a line of the list says.
#[derive(Debug, PartialEq)]
struct Line {
    name: String,
    summary: String,
    detail: Vec<String>,
    family: IconFamily,
    role: StatusRole,
}

fn describe(kind: &ActivityKind) -> Line {
    use ActivityKind as K;
    use IconFamily as F;
    use StatusRole as R;
    let line = |name: &str, summary: String, detail: Vec<String>, family, role| Line {
        name: name.into(),
        summary,
        detail,
        family,
        role,
    };
    let app = |k: &AppKey| format!("{} ({})", k.repo, text::type_name(k.app_type));
    match kind {
        K::Job { operation, result } => {
            let (summary, family, role) = job(*operation, result);
            let mut detail = vec![app(&result.key)];
            detail.extend(job_detail(result));
            line(&result.key.repo.repo, summary, detail, family, role)
        }
        K::Batch {
            operation,
            counts,
            results,
        } => {
            let (name, summary) = batch(*operation, counts);
            // A failed update has an entry of its own; a failed check is only here.
            let (family, role) = if counts.failed > 0 && *operation == Operation::Check {
                (F::Attention, R::Warning)
            } else {
                (F::Check, R::Success)
            };
            let detail: Vec<String> = results
                .iter()
                .map(|r| {
                    let (what, ..) = job(*operation, r);
                    format!("{}: {what}", r.key.repo.repo)
                })
                .collect();
            let detail = if detail.is_empty() {
                vec!["Everything was up to date.".into()]
            } else {
                detail
            };
            line(name, summary, detail, family, role)
        }
        K::Retyped { to, notice, .. } => line(
            &to.repo.repo,
            format!("Switched to {}", text::type_name(to.app_type)),
            vec![app(to), sentence(notice.note())],
            F::Attention,
            R::Info,
        ),
        K::Relocated { moves } => {
            let detail = moves
                .iter()
                .map(|m| format!("{}: {} → {}", m.key.repo.repo, m.from, m.to))
                .collect();
            let (name, summary) = match moves.as_slice() {
                [m] => (m.key.repo.repo.as_str(), format!("Moved to {}", m.to)),
                many => (
                    "Move",
                    format!("Moved {}", text::plural(many.len(), "app", "apps")),
                ),
            };
            line(name, summary, detail, F::Check, R::Success)
        }
        K::Added { app: k } => line(
            &k.repo.repo,
            "Started tracking".into(),
            vec![app(k)],
            F::Check,
            R::Success,
        ),
        K::Removed { app: k } => line(
            &k.repo.repo,
            "Stopped tracking".into(),
            vec![app(k), "Its files were left where they are.".into()],
            F::Idle,
            R::Muted,
        ),
        K::Imported { apps, skipped } => {
            let apps = text::plural(*apps as usize, "app", "apps");
            let mut detail = vec![format!("Imported {apps}.")];
            if *skipped > 0 {
                detail.push(format!("{skipped} couldn't be imported."));
            }
            line(
                "Import",
                format!("Imported {apps} from git-updater"),
                detail,
                F::Check,
                R::Success,
            )
        }
        K::SelfUpdate {
            from,
            to,
            ok,
            detail,
        } => {
            let mut lines = vec![format!("{from} → {to}")];
            lines.extend(detail.clone());
            if *ok {
                line(
                    "Molt",
                    format!("Updated Molt to {to}"),
                    lines,
                    F::Check,
                    R::Success,
                )
            } else {
                line(
                    "Molt",
                    format!("Couldn't update Molt to {to}"),
                    lines,
                    F::Error,
                    R::Danger,
                )
            }
        }
        K::RunStopped { error } => line(
            "GitHub",
            format!("Stopped early: {}", text::failure(error).0),
            vec![text::long(error)],
            F::Error,
            R::Danger,
        ),
    }
}

fn job(op: Operation, r: &AppResult) -> (String, IconFamily, StatusRole) {
    use IconFamily as F;
    use StatusRole as R;
    let to = r.to.as_deref().unwrap_or("the latest version");
    let change = match &r.from {
        Some(from) => format!("{from} → {to}"),
        None => to.to_owned(),
    };
    let what = match op {
        Operation::Check => "Check",
        Operation::Install => "Install",
        _ => "Update",
    };
    match &r.outcome {
        Outcome::Current => ("Up to date".into(), F::Check, R::Success),
        Outcome::Available if r.from.is_none() => {
            (format!("Available to install: {to}"), F::Download, R::Info)
        }
        Outcome::Available => (format!("Update available: {change}"), F::Update, R::Info),
        Outcome::Updated => (format!("Updated {change}"), F::Check, R::Success),
        Outcome::Installed => (format!("Installed {to}"), F::Check, R::Success),
        Outcome::DryRun { plan, .. } => (format!("Would {plan}"), F::Idle, R::Muted),
        Outcome::WaitingForInstaller => {
            ("Opened the installer window".into(), F::Hourglass, R::Info)
        }
        Outcome::Skipped { .. } => (format!("{what} skipped"), F::Skip, R::Muted),
        Outcome::Cancelled => (format!("{what} cancelled"), F::Skip, R::Muted),
        Outcome::Failed { error } => {
            let (short, needs_you) = text::failure(error);
            let summary = if short == "Failed" {
                format!("{what} failed")
            } else {
                format!("{what} failed: {short}")
            };
            if needs_you {
                (summary, F::Attention, R::Warning)
            } else {
                (summary, F::Error, R::Danger)
            }
        }
    }
}

fn job_detail(r: &AppResult) -> Vec<String> {
    let mut out = Vec::new();
    let done = matches!(
        r.outcome,
        Outcome::Updated | Outcome::Installed | Outcome::WaitingForInstaller
    );
    match &r.asset {
        Some(file) if done => out.push(format!("Downloaded {file}.")),
        Some(file) => out.push(format!("Download: {file}")),
        None => {}
    }
    match &r.verification {
        Some(Verification::Digest { algo }) => {
            out.push(format!(
                "Verified with GitHub's {} digest.",
                algo_name(*algo)
            ));
        }
        Some(Verification::ChecksumsFile { file, .. }) => {
            out.push(format!("Verified with the release's {file} file."));
        }
        Some(Verification::Skipped { .. }) => {
            out.push("Not verified: the release publishes no checksum.".into());
        }
        None => {}
    }
    if let Outcome::Failed { error } = &r.outcome {
        let long = text::long(error);
        // The engine's own words too, when they say more.
        let raw = error.to_string();
        let said = long.to_lowercase().contains(&raw.to_lowercase());
        out.push(long);
        if !said {
            out.push(format!("Details: {raw}"));
        }
    }
    out
}

fn batch(op: Operation, c: &SummaryCounts) -> (&'static str, String) {
    let all = c.current
        + c.available
        + c.updated
        + c.installed
        + c.waiting
        + c.skipped
        + c.failed
        + c.cancelled;
    let mut parts = Vec::new();
    let mut add = |n: u32, words: String| {
        if n > 0 {
            parts.push(words);
        }
    };
    if op == Operation::Check {
        let n = c.available as usize;
        add(c.available, format!("{n} to update or install"));
        add(c.failed, format!("{} failed", c.failed));
        add(c.cancelled, format!("{} cancelled", c.cancelled));
        if parts.is_empty() {
            parts.push("all up to date".into());
        }
        let apps = text::plural(all as usize, "app", "apps");
        return ("Check", format!("Checked {apps}: {}", parts.join(", ")));
    }
    add(c.updated, format!("{} updated", c.updated));
    add(c.installed, format!("{} installed", c.installed));
    add(
        c.waiting,
        format!("{} waiting for their installer", c.waiting),
    );
    add(c.failed, format!("{} failed", c.failed));
    add(c.cancelled, format!("{} cancelled", c.cancelled));
    let name = if op == Operation::Install {
        "Install"
    } else {
        "Update"
    };
    (name, parts.join(", "))
}

fn algo_name(algo: molt_core::release::DigestAlgo) -> String {
    format!("{algo:?}").to_uppercase().replace("SHA", "SHA-")
}

/// "switched to Portable: no …" as a sentence.
fn sentence(s: &str) -> String {
    let mut chars = s.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + chars.as_str() + "."
}

fn holds(chip: Chip, e: &ActivityEntry, role: StatusRole) -> bool {
    let op = match &e.kind {
        ActivityKind::Job { operation, .. } | ActivityKind::Batch { operation, .. } => {
            Some(*operation)
        }
        _ => None,
    };
    match chip {
        Chip::All => true,
        Chip::Problems => problem(role),
        Chip::Updates => op.is_some_and(|o| o != Operation::Check),
        Chip::Checks => op == Some(Operation::Check),
    }
}

fn problem(role: StatusRole) -> bool {
    matches!(role, StatusRole::Danger | StatusRole::Warning)
}

/// "Today", "Yesterday", "Mon 8 Dec", or "8 Dec 2025" in another year.
fn day(date: NaiveDate, today: NaiveDate) -> String {
    match (today - date).num_days() {
        0 => "TODAY".into(),
        1 => "YESTERDAY".into(),
        _ if date.year() == today.year() => date.format("%a %-d %b").to_string().to_uppercase(),
        _ => date.format("%-d %b %Y").to_string().to_uppercase(),
    }
}

/// The user's own date and time for a moment.
fn local(t: Timestamp) -> chrono::DateTime<Local> {
    Local
        .timestamp_millis_opt(t.0)
        .earliest()
        .unwrap_or_default()
}

impl App {
    // ---- keeping up ----------------------------------------------------------------------------

    /// Read it all again: at the start, on opening the view (the `molt` command writes to it
    /// too), and after clearing it or undoing that.
    pub(super) fn load_activity(&mut self) {
        self.query(
            Query::Activity {
                app: None,
                limit: 0,
            },
            |a, r| {
                if let Ok(Reply::Activity(mut entries)) = r {
                    entries.retain(|e| e.kind.worth_keeping());
                    entries.sort_by_key(|e| std::cmp::Reverse(id(e)));
                    a.activity.entries = entries;
                    a.render();
                }
            },
        );
    }

    pub(super) fn new_activity(&mut self, entry: &ActivityEntry) {
        self.activity.entries.insert(0, entry.clone());
        self.activity.entries.truncate(ACTIVITY_KEPT);
    }

    // ---- the view ------------------------------------------------------------------------------

    fn open_activity(&mut self) {
        self.clear_activity_filters();
        self.show_activity();
    }

    fn show_activity(&mut self) {
        self.set_activity_open(true);
        self.load_activity();
        self.render();
    }

    pub(super) fn set_activity_open(&self, open: bool) {
        if let Some(w) = self.window.upgrade() {
            w.global::<crate::ui::Prefs>().set_open(false);
            w.global::<Activity>().set_open(open);
        }
    }

    /// From a message: with the newest entry, which the message was about, opened.
    pub(super) fn show_latest_activity(&mut self) {
        self.activity.open = self.activity.entries.first().map(id).into_iter().collect();
        self.open_activity();
    }

    pub(super) fn show_activity_of(&mut self, app: AppKey) {
        self.clear_activity_filters();
        self.activity.only = Some(app);
        self.show_activity();
    }

    fn clear_activity_filters(&mut self) {
        self.activity.only = None;
        self.activity.query.clear();
        self.activity.chip = Chip::All;
    }

    fn entry(&self, i: usize) -> Option<&ActivityEntry> {
        self.activity.shown.get(i)?.as_ref()
    }

    fn toggle_entry(&mut self, i: usize) {
        let Some(id) = self.entry(i).map(id) else {
            return;
        };
        if !self.activity.open.remove(&id) {
            self.activity.open.insert(id);
        }
        self.render_activity();
    }

    fn show_app(&mut self, key: AppKey) {
        self.set_activity_open(false);
        self.model.reveal(&key);
        if let Some(w) = self.window.upgrade() {
            w.set_details_open(true);
        }
        self.render();
    }

    /// As plain text, newest first.
    fn copy_entries(&mut self, i: i32) {
        let entries: Vec<&ActivityEntry> = if i < 0 {
            self.activity.shown.iter().flatten().collect()
        } else {
            self.entry(i as usize).into_iter().collect()
        };
        let text: Vec<String> = entries
            .iter()
            .map(|e| {
                let line = describe(&e.kind);
                let at = local(e.at).format("%Y-%m-%d %H:%M");
                let mut out = format!("{at}  {}: {}", line.name, line.summary);
                for d in line.detail {
                    out += "\n    ";
                    out += &d;
                }
                out
            })
            .collect();
        if text.is_empty() {
            return;
        }
        let done = format!("Copied {}.", text::plural(text.len(), "entry", "entries"));
        let text = format!(
            "Molt Updater {}\n{}\n",
            env!("CARGO_PKG_VERSION"),
            text.join("\n")
        );
        if let Some(w) = self.window.upgrade() {
            w.invoke_copy_text(text.into());
        }
        self.toast(&done, ToastLevel::Success, None);
    }

    // ---- drawing -------------------------------------------------------------------------------

    pub(super) fn render_activity(&mut self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let ui = window.global::<Activity>();
        let state = &mut self.activity;
        let newest = state.entries.first().map_or(0, |e| e.at.0);
        // Everything is news only from the first time on.
        let seen = *state.seen.get_or_insert(super::now().0);
        if ui.get_open() {
            state.seen = Some(seen.max(newest));
        }
        let described: Vec<(&ActivityEntry, Line)> = state
            .entries
            .iter()
            .map(|e| (e, describe(&e.kind)))
            .collect();
        let news = described
            .iter()
            .filter(|(e, l)| problem(l.role) && Some(e.at.0) > state.seen)
            .count();
        ui.set_problems(news as i32);
        if !ui.get_open() {
            return;
        }

        let query = state.query.trim().to_lowercase();
        let only = state.only.as_ref();
        let matching: Vec<&(&ActivityEntry, Line)> = described
            .iter()
            .filter(|(e, l)| {
                only.is_none_or(|k| e.kind.mentions(k))
                    && (query.is_empty()
                        || [&l.name, &l.summary]
                            .into_iter()
                            .chain(&l.detail)
                            .any(|s| s.to_lowercase().contains(&query)))
            })
            .collect();
        let chips: Vec<ActivityChip> = CHIPS
            .iter()
            .map(|(chip, label)| ActivityChip {
                label: (*label).into(),
                count: matching
                    .iter()
                    .filter(|(e, l)| holds(*chip, e, l.role))
                    .count() as i32,
            })
            .collect();

        let today = local(super::now()).date_naive();
        let mut rows = Vec::new();
        let mut shown = Vec::new();
        let mut last = None;
        for (e, l) in matching {
            if !holds(state.chip, e, l.role) {
                continue;
            }
            let at = local(e.at);
            if last != Some(at.date_naive()) {
                last = Some(at.date_naive());
                shown.push(None);
                rows.push(ActivityRow {
                    header: true,
                    title: day(at.date_naive(), today).into(),
                    ..ActivityRow::default()
                });
            }
            let app = about(&e.kind).is_some_and(|k| self.model.def(&k).is_some());
            shown.push(Some((*e).clone()));
            rows.push(ActivityRow {
                time: at.format("%H:%M").to_string().into(),
                name: l.name.as_str().into(),
                summary: l.summary.as_str().into(),
                detail: l.detail.join("\n").into(),
                role: l.role,
                family: l.family,
                open: state.open.contains(&id(e)),
                app,
                ..ActivityRow::default()
            });
        }
        let has_entries = !state.entries.is_empty();
        let chip = CHIPS.iter().position(|(c, _)| *c == state.chip);
        ui.set_has_entries(has_entries);
        ui.set_chip(chip.unwrap_or(0) as i32);
        ui.set_chips(ModelRc::new(VecModel::from(chips)));
        ui.set_query(state.query.as_str().into());
        ui.set_only(only.map_or(String::new(), |k| k.repo.repo.clone()).into());
        state.shown = shown;
        super::update_rows(&self.activity_rows, rows);
    }

    /// The last few entries about an app, for its details pane.
    pub(super) fn history(&self, app: &AppKey) -> Vec<ActivityRow> {
        let entries = self.activity.entries.iter();
        entries
            .filter(|e| match &e.kind {
                // Each of its apps has an entry of its own.
                ActivityKind::Batch { operation, .. } if *operation != Operation::Check => false,
                kind => kind.mentions(app),
            })
            .take(HISTORY)
            .map(|e| {
                let line = match &e.kind {
                    // What it says about this app.
                    ActivityKind::Batch {
                        operation, results, ..
                    } => results.iter().find(|r| r.key == *app).map(|r| {
                        let (summary, family, role) = job(*operation, r);
                        (summary, family, role)
                    }),
                    _ => None,
                };
                let (summary, family, role) = line.unwrap_or_else(|| {
                    let l = describe(&e.kind);
                    (l.summary, l.family, l.role)
                });
                ActivityRow {
                    time: text::ago(e.at, super::now()).into(),
                    summary: summary.into(),
                    family,
                    role,
                    ..ActivityRow::default()
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use molt_core::{AppType, MoltError, RepoRef};

    #[test]
    fn days_are_named_by_how_far_back_they_are() {
        let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let today = date(2026, 1, 2);
        assert_eq!(day(today, today), "TODAY");
        assert_eq!(day(date(2026, 1, 1), today), "YESTERDAY");
        assert_eq!(day(date(2025, 12, 8), today), "8 DEC 2025");
        assert_eq!(day(date(2026, 3, 2), date(2026, 3, 9)), "MON 2 MAR");
    }

    #[test]
    fn a_failure_says_what_failed_and_counts_as_a_problem() {
        let result = |outcome| AppResult {
            key: AppKey::new(RepoRef::new("acme", "tool"), AppType::Portable),
            outcome,
            from: Some("1.0".into()),
            to: Some("2.0".into()),
            asset: Some("tool.zip".into()),
            verification: None,
            retyped: None,
        };
        let job = |operation, outcome| {
            describe(&ActivityKind::Job {
                operation,
                result: result(outcome),
            })
        };
        let failed = job(
            Operation::Check,
            Outcome::Failed {
                error: MoltError::RepoMissing,
            },
        );
        assert_eq!(failed.summary, "Check failed: Repository not found");
        assert!(problem(failed.role));
        let updated = job(Operation::Update, Outcome::Updated);
        assert_eq!(updated.summary, "Updated 1.0 → 2.0");
        assert_eq!(
            updated.detail,
            ["acme/tool (Portable)", "Downloaded tool.zip."]
        );
        assert!(!problem(updated.role));
    }
}
