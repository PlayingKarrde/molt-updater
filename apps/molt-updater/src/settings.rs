//! The Settings view (docs/ux/screens/settings.md). Everything saves as it is changed,
//! except the token, which GitHub has to accept first.

use std::path::PathBuf;

use molt_core::{MoltError, Timestamp};
use molt_engine::command::{Place, PortableRootChange, SettingsPatch};
use molt_engine::event::{Banner, ToastLevel, TokenStatus};
use molt_engine::{Ack, Command, Query, Reply};
use molt_github::GithubToken;
use molt_import::source_from_file;
use molt_store::MoltPaths;
use slint::{ComponentHandle, SharedString};

use super::{App, Pending, confirm, with};
use crate::text;
use crate::ui::{CategoryRow, Dialog, MainWindow, Prefs, StatusRole};

/// The GitHub access section; the order is the list in `settings.slint`.
pub const GITHUB: i32 = 2;
const IMPORT: i32 = 4;

pub struct State {
    paths: MoltPaths,
    token_busy: bool,
    /// Why the last token wasn't saved.
    token_error: Option<String>,
    self_busy: bool,
    self_status: String,
    self_available: bool,
}

impl State {
    pub fn new(paths: MoltPaths) -> Self {
        State {
            paths,
            token_busy: false,
            token_error: None,
            self_busy: false,
            self_status: "Not checked yet".into(),
            self_available: false,
        }
    }
}

pub fn install(window: &MainWindow) {
    let prefs = window.global::<Prefs>();
    prefs.on_shown(|section| with(|a| a.section_shown(section)));
    prefs.on_act(|what| with(|a| a.settings_action(&what)));
}

/// Ask for a folder or file with the system's picker. `done` runs only if one was chosen.
pub(super) fn pick(
    window: &slint::Weak<MainWindow>,
    title: &str,
    folder: bool,
    start: Option<String>,
    done: impl FnOnce(&mut App, PathBuf) + 'static,
) {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
    if let Some(dir) = start {
        dialog = dialog.set_directory(dir);
    }
    if !folder {
        dialog = dialog.add_filter("JSON", &["json"]);
    }
    if let Some(w) = window.upgrade() {
        dialog = dialog.set_parent(&w.window().window_handle());
    }
    let _ = slint::spawn_local(async move {
        let chosen = if folder {
            dialog.pick_folder().await
        } else {
            dialog.pick_file().await
        };
        if let Some(file) = chosen {
            with(|a| done(a, file.path().to_owned()));
        }
    });
}

impl App {
    fn prefs(&self, f: impl FnOnce(Prefs<'_>)) {
        if let Some(w) = self.window.upgrade() {
            f(w.global::<Prefs>());
        }
    }

    pub(super) fn open_settings(&mut self, section: i32) {
        self.prefs(|p| {
            p.set_section(section);
            p.set_open(true);
        });
    }

    fn section_shown(&mut self, section: i32) {
        match section {
            // Asking for the quota is free, and shows whether the token still works.
            GITHUB => self.query(Query::Quota { candidate: None }, |a, r| {
                if let Ok(Reply::Quota(q)) = r {
                    a.model.quota = Some(q);
                    a.render();
                }
            }),
            IMPORT => self.query(Query::FindImportSources, |a, r| {
                let found = match r {
                    Ok(Reply::ImportSources(s)) => s.into_iter().next(),
                    _ => None,
                };
                a.prefs(|p| {
                    p.set_import_ready(found.is_some());
                    p.set_import_found(
                        match found {
                            Some(s) => format!(
                                "Found git-updater's settings at {}.",
                                s.config_file.display()
                            ),
                            None => {
                                "Didn't find git-updater's settings in the usual places.".into()
                            }
                        }
                        .into(),
                    );
                });
            }),
            _ => {}
        }
    }

    fn settings_action(&mut self, what: &str) {
        let config = &self.model.config;
        let open = |place| Command::OpenPlace { place };
        match what {
            "check-on-open" => self.send(Command::SetSettings {
                patch: SettingsPatch {
                    check_on_open: Some(!config.check_on_open),
                    ..SettingsPatch::default()
                },
            }),
            "self-beta" => self.send(Command::SetSettings {
                patch: SettingsPatch {
                    self_update_prerelease: Some(!config.self_update_prerelease),
                    ..SettingsPatch::default()
                },
            }),
            "root" => self.pick_root(),
            "root-open" => self.send(open(Place::PortableRoot)),
            "token-save" => self.save_token(),
            "token-remove" => self.ask(
                Pending::RemoveToken,
                confirm(
                    "Remove the saved GitHub token?",
                    "Molt will make requests without it (60 an hour instead of 5,000). To use it again you'll need to paste it again.",
                    "Remove",
                ),
            ),
            "self-check" => self.check_self(),
            "import-file" => pick(
                &self.window,
                "Choose git-updater's config.json",
                false,
                None,
                |a, file| a.preview_import(source_from_file(file)),
            ),
            "open-config" => self.send(open(Place::ConfigFile)),
            "open-config-folder" => self.send(open(Place::ConfigFolder)),
            "open-data" => self.send(open(Place::DataFolder)),
            "open-logs" => self.send(Command::OpenLog),
            "reload" => self.send_then(Command::ReloadConfig, |a, _| {
                a.toast("Reloaded the config file.", ToastLevel::Success, None);
            }),
            _ => {}
        }
    }

    // ---- the portable apps folder ----------------------------------------------------------

    pub(super) fn pick_root(&mut self) {
        pick(
            &self.window,
            "Select the folder for portable apps",
            true,
            self.model.config.portable_root.clone(),
            |a, dir| a.root_chosen(dir.to_string_lossy().into_owned()),
        );
    }

    /// Ask what to do with the apps already in the old folder, if there are any.
    fn root_chosen(&mut self, root: String) {
        if self.model.config.portable_root.as_ref() == Some(&root) {
            return;
        }
        let query = Query::PortableRootImpact {
            root: Some(root.clone()),
        };
        self.query(query, move |a, r| {
            let n = match r {
                Ok(Reply::PortableRootImpact(moves)) => moves.len(),
                Ok(_) => return,
                Err(e) => return a.toast(&text::long(&e), ToastLevel::Error, None),
            };
            if n == 0 {
                return a.set_root(root, false);
            }
            let apps = text::plural(n, "app", "apps");
            let old = a.model.config.portable_root.clone().unwrap_or_default();
            let dialog = Dialog {
                alt: "Leave them".into(),
                ..confirm(
                    &format!("Move {apps} to the new folder?"),
                    &format!(
                        "{} in {old}. Molt can move them to {root}, or leave them where they are. If you leave them, Molt will look for them in the new folder, show them as not installed, and install fresh copies there if you install them again.",
                        text::plural(n, "installed portable app is", "installed portable apps are"),
                    ),
                    &format!("Move {apps}"),
                )
            };
            a.ask(Pending::MoveRoot(root), dialog);
        });
    }

    pub(super) fn set_root(&mut self, root: String, move_apps: bool) {
        let command = Command::SetPortableRoot {
            root: Some(root.clone()),
            apps: if move_apps {
                PortableRootChange::Move
            } else {
                PortableRootChange::Leave
            },
        };
        self.send_then(command, move |a, ack| {
            // Moved apps get the engine's own toast, with Undo.
            if !matches!(ack, Ack::Relocated { .. } | Ack::Undoable { .. }) {
                a.toast(
                    &format!("Portable apps folder set to {root}."),
                    ToastLevel::Success,
                    None,
                );
            }
        });
    }

    // ---- the token ---------------------------------------------------------------------------

    fn save_token(&mut self) {
        let mut typed = SharedString::new();
        self.prefs(|p| typed = p.get_token_text());
        let Some(token) = GithubToken::new(&typed) else {
            return;
        };
        self.settings.token_busy = true;
        self.settings.token_error = None;
        self.render();
        self.set_token(Some(token));
    }

    pub(super) fn remove_token(&mut self) {
        self.set_token(None);
    }

    fn set_token(&mut self, token: Option<GithubToken>) {
        let reply = self.engine.submit(Command::SetToken { token });
        self.runtime.spawn(async move {
            let result = reply.wait().await;
            let _ = slint::invoke_from_event_loop(move || {
                with(|a| {
                    a.settings.token_busy = false;
                    match result {
                        Ok(_) => a.prefs(|p| p.set_token_text(SharedString::new())),
                        Err(e) => a.settings.token_error = Some(token_refusal(&e)),
                    }
                    a.render();
                });
            });
        });
    }

    // ---- Molt's own updates --------------------------------------------------------------------

    fn check_self(&mut self) {
        self.settings.self_busy = true;
        self.settings.self_available = false;
        self.settings.self_status = "Checking…".into();
        self.render();
        self.query(Query::SelfUpdateCheck, |a, r| {
            let s = &mut a.settings;
            s.self_busy = false;
            s.self_status = match r {
                Ok(Reply::SelfUpdate(Some(info))) => {
                    s.self_available = true;
                    format!("Version {} is available.", info.version)
                }
                Ok(_) => "Up to date · checked just now".into(),
                Err(MoltError::NoReleases { .. }) => "Molt has no releases yet.".into(),
                Err(e) => format!("Couldn't check. {}", text::long(&e)),
            };
            a.render();
        });
    }

    // ---- drawing ---------------------------------------------------------------------------------

    pub(super) fn render_settings(&self, window: &MainWindow, now: Timestamp) {
        let p = window.global::<Prefs>();
        let (m, s) = (&self.model, &self.settings);
        p.set_check_on_open(m.config.check_on_open);
        p.set_self_beta(m.config.self_update_prerelease);
        super::replace(
            p.get_categories(),
            m.config
                .categories
                .iter()
                .map(|c| CategoryRow {
                    name: c.name.as_str().into(),
                    folder: c.dir.as_str().into(),
                    apps: text::plural(m.members(&c.name), "app", "apps").into(),
                })
                .collect(),
            |rows| p.set_categories(rows),
        );
        p.set_root(m.config.portable_root.clone().unwrap_or_default().into());
        p.set_about(
            format!(
                "Molt Updater {} · {} {}",
                env!("CARGO_PKG_VERSION"),
                match std::env::consts::OS {
                    "macos" => "macOS",
                    "windows" => "Windows",
                    _ => "Linux",
                },
                std::env::consts::ARCH
            )
            .into(),
        );
        p.set_self_status(s.self_status.as_str().into());
        p.set_self_busy(s.self_busy);
        p.set_self_available(s.self_available);

        let path = |p: PathBuf| SharedString::from(p.to_string_lossy().as_ref());
        p.set_config_file(path(s.paths.config_file.clone()));
        p.set_config_folder(path(s.paths.config_dir.clone()));
        p.set_data_folder(path(s.paths.data_dir.clone()));
        p.set_log_folder(path(s.paths.logs_dir()));

        let saved = matches!(m.token, Some(TokenStatus::Saved | TokenStatus::Unreadable));
        p.set_token_saved(saved);
        p.set_token_busy(s.token_busy);
        p.set_token_allowed(m.token != Some(TokenStatus::NoStore));
        p.set_token_placeholder(
            if m.token == Some(TokenStatus::Saved) {
                "Saved. Paste a new token to replace it"
            } else {
                "github_pat_… or ghp_…"
            }
            .into(),
        );
        p.set_token_store(
            match std::env::consts::OS {
                "macos" => "your macOS Keychain",
                "windows" => "Windows Credential Manager",
                _ => "your system keyring",
            }
            .into(),
        );
        let (status, role) = self.token_status(now);
        p.set_token_status(status.into());
        p.set_token_role(role);
    }

    fn token_status(&self, now: Timestamp) -> (String, StatusRole) {
        if self.settings.token_busy {
            return (
                "Checking the token with GitHub…".into(),
                StatusRole::Working,
            );
        }
        if let Some(e) = &self.settings.token_error {
            return (format!("Token not saved: {e}"), StatusRole::Danger);
        }
        let left = self.model.quota.map_or(String::new(), |q| {
            let mut left = format!(" {} of {} requests left", q.remaining, q.limit);
            if q.reset.0 > now.0 && q.remaining < q.limit {
                left += &format!("; the count resets in {}", text::countdown(q.reset, now));
            }
            left + "."
        });
        let rejected = self
            .model
            .banners
            .iter()
            .any(|b| matches!(b, Banner::BadToken { .. }));
        match self.model.token {
            Some(TokenStatus::Saved) if rejected => (
                "GitHub rejected this token (expired or revoked?). Paste a new one or remove it."
                    .into(),
                StatusRole::Danger,
            ),
            Some(TokenStatus::Saved) => (format!("Token saved.{left}"), StatusRole::Success),
            Some(TokenStatus::Env) => (
                format!("Using the GITHUB_TOKEN environment variable.{left}"),
                StatusRole::Success,
            ),
            Some(TokenStatus::Unreadable) => (
                "The saved token couldn't be read on this computer and isn't being used. Paste it again.".into(),
                StatusRole::Warning,
            ),
            Some(TokenStatus::NoStore) => (
                "This computer has no secure credential store to keep a token in. Set the GITHUB_TOKEN environment variable instead.".into(),
                StatusRole::Warning,
            ),
            Some(TokenStatus::None) | None => (format!("No token.{left}"), StatusRole::Muted),
        }
    }
}

fn token_refusal(e: &MoltError) -> String {
    match e {
        MoltError::BadToken { .. } => "GitHub says this token is invalid or expired.".into(),
        e => text::long(e),
    }
}
