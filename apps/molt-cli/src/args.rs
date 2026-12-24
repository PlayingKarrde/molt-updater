//! Command-line arguments.
//!
//! The verbs and their flags are git-updater's `bin/watch.js`:
//!
//! ```text
//! watch check        [--config p] [--only owner/repo] [--state p]
//! watch update       [--config p] [--only owner/repo] [--dry-run] [--force] [--state p]
//! watch list-assets  owner/repo
//! ```
//!
//! `watch.js` took its flags in any position and ignored the ones a verb didn't use, so
//! `check --dry-run` was accepted. Molt keeps both: global flags work before or after the
//! verb, and `--dry-run` / `--force` are accepted (and do nothing) on `check`, which never
//! installs.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};
use molt_engine::protocol::PROTOCOL_VERSION;

const AFTER_HELP: &str = "\
Exit codes:
  0    done (a check that found failures still exits 0, as git-updater's did)
  1    update: at least one app failed, or GitHub's rate limit cut the run short
  2    usage error: unknown flag, missing argument
  3    Molt couldn't run: config.json unreadable, the engine stopped, GitHub refused list-assets
  4    another Molt (the window or another molt command) is already updating
  130  stopped with Ctrl-C

Environment:
  MOLT_CONFIG       the config file (same as --config)
  MOLT_CONFIG_DIR   the folder for config.json, state.json and the update lock
  MOLT_DATA_DIR     the folder for downloads and caches
  GITHUB_TOKEN      raises GitHub's rate limit from 60 to 5,000 requests an hour

With --json, stdout is one JSON object per line, one per engine event, each carrying the
protocol version (\"v\"). Nothing else is written to stdout.";

/// `molt`: check for updates and update the apps Molt Updater tracks, without its window.
#[derive(Debug, Parser)]
#[command(
    name = "molt",
    about = "Check for updates and update the apps Molt Updater tracks, without the window.",
    arg_required_else_help = true,
    after_help = AFTER_HELP
)]
pub struct Cli {
    /// Write one JSON event per line to stdout instead of text.
    #[arg(long, global = true)]
    pub json: bool,

    /// Use this config.json (same as MOLT_CONFIG). State and the update lock stay in the
    /// config folder.
    #[arg(long, global = true, value_name = "FILE")]
    pub config: Option<PathBuf>,

    /// Keep config.json, state.json and the update lock in this folder (same as
    /// MOLT_CONFIG_DIR).
    #[arg(long = "config-dir", global = true, value_name = "DIR")]
    pub config_dir: Option<PathBuf>,

    /// Keep downloads and caches in this folder (same as MOLT_DATA_DIR).
    #[arg(long = "data-dir", global = true, value_name = "DIR")]
    pub data_dir: Option<PathBuf>,

    /// git-updater's `--state`. Molt keeps state.json in the config folder, so there is no
    /// separate flag; this one is only here to explain that.
    #[arg(long, global = true, hide = true, value_name = "FILE")]
    pub state: Option<PathBuf>,

    #[command(subcommand)]
    pub verb: Verb,
}

#[derive(Debug, Clone, Subcommand)]
pub enum Verb {
    /// Check every tracked app for a newer release. Installs nothing.
    Check(CheckArgs),
    /// Update the apps that have a newer release, and install the ones that aren't installed.
    Update(UpdateArgs),
    /// List the files in a project's latest release. For an app you track, that is the
    /// release `molt check` looks at.
    #[command(name = "list-assets")]
    ListAssets(ListAssetsArgs),
}

#[derive(Debug, Clone, Args)]
pub struct CheckArgs {
    /// Only this app: owner/repo, or owner/repo#portable or owner/repo#installer. Case is
    /// ignored.
    #[arg(long, value_name = "OWNER/REPO")]
    pub only: Option<String>,

    /// Accepted and ignored: a check never installs.
    #[arg(long = "dry-run", hide = true)]
    pub dry_run: bool,

    /// Accepted and ignored: a check never installs.
    #[arg(long, hide = true)]
    pub force: bool,
}

#[derive(Debug, Clone, Args)]
pub struct UpdateArgs {
    /// Only this app: owner/repo, or owner/repo#portable or owner/repo#installer. Case is
    /// ignored.
    #[arg(long, value_name = "OWNER/REPO")]
    pub only: Option<String>,

    /// Say what would be installed, and download nothing.
    #[arg(long = "dry-run")]
    pub dry_run: bool,

    /// Reinstall the latest release even when the app is up to date.
    #[arg(long)]
    pub force: bool,

    /// Update the installed apps only: don't install the ones that aren't installed yet.
    /// (git-updater's update did both, and so does `molt update` without this flag.)
    #[arg(long = "updates-only", conflicts_with = "force")]
    pub updates_only: bool,
}

#[derive(Debug, Clone, Args)]
pub struct ListAssetsArgs {
    /// The project, as owner/repo.
    #[arg(value_name = "OWNER/REPO")]
    pub repo: String,

    /// Include pre-releases. Already on for an app you track with pre-releases.
    #[arg(long)]
    pub beta: bool,
}

/// What parsing the command line led to.
#[derive(Debug)]
pub enum Parsed {
    Run(Box<Cli>),
    /// `--help` or `--version`: print this to stdout and exit 0.
    Info(String),
    /// A usage error: print this to stderr and exit 2.
    Usage(String),
}

/// The line `--version` prints.
pub fn version_text() -> String {
    format!(
        "molt {} (event protocol {})",
        env!("CARGO_PKG_VERSION"),
        PROTOCOL_VERSION
    )
}

/// Parse `args` (including the program name). Never exits and never prints.
pub fn parse<I, T>(args: I) -> Parsed
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let command = Cli::command().version(version_text().trim_start_matches("molt ").to_owned());
    let matches = match command.try_get_matches_from(args) {
        Ok(m) => m,
        Err(e) => {
            let text = e.render().to_string();
            return if e.use_stderr() {
                Parsed::Usage(text)
            } else {
                Parsed::Info(text)
            };
        }
    };
    match Cli::from_arg_matches(&matches) {
        Ok(cli) => Parsed::Run(Box::new(cli)),
        Err(e) => Parsed::Usage(e.render().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Box<Cli> {
        let mut full = vec!["molt"];
        full.extend_from_slice(args);
        match parse(full) {
            Parsed::Run(cli) => cli,
            other => panic!("expected a run for {args:?}, got {other:?}"),
        }
    }

    fn usage(args: &[&str]) -> String {
        let mut full = vec!["molt"];
        full.extend_from_slice(args);
        match parse(full) {
            Parsed::Usage(text) => text,
            other => panic!("expected a usage error for {args:?}, got {other:?}"),
        }
    }

    #[test]
    fn watch_js_forms_parse() {
        // `watch check [--config p] [--only owner/repo] [--state p]`
        let cli = run(&["check", "--config", "c.json", "--only", "o/r"]);
        assert_eq!(cli.config.as_deref(), Some("c.json".as_ref()));
        let Verb::Check(check) = cli.verb else {
            panic!()
        };
        assert_eq!(check.only.as_deref(), Some("o/r"));

        // `watch update ... --dry-run --force`
        let cli = run(&["update", "--dry-run", "--force", "--only", "o/r#portable"]);
        let Verb::Update(update) = cli.verb else {
            panic!()
        };
        assert!(update.dry_run && update.force && !update.updates_only);
        assert_eq!(update.only.as_deref(), Some("o/r#portable"));

        // `watch list-assets owner/repo`
        let cli = run(&["list-assets", "o/r"]);
        let Verb::ListAssets(list) = cli.verb else {
            panic!()
        };
        assert_eq!(list.repo, "o/r");
        assert!(!list.beta);
    }

    #[test]
    fn flags_may_come_before_or_after_the_verb() {
        assert!(run(&["--json", "check"]).json);
        assert!(run(&["check", "--json"]).json);
        let cli = run(&["--config", "c.json", "update", "--dry-run"]);
        assert_eq!(cli.config.as_deref(), Some("c.json".as_ref()));
        // `--only=value` works as well as `--only value`.
        let Verb::Check(c) = run(&["check", "--only=o/r"]).verb else {
            panic!()
        };
        assert_eq!(c.only.as_deref(), Some("o/r"));
    }

    #[test]
    fn check_accepts_the_flags_watch_js_ignored_there() {
        let Verb::Check(c) = run(&["check", "--dry-run", "--force"]).verb else {
            panic!()
        };
        assert!(c.dry_run && c.force);
    }

    #[test]
    fn usage_errors() {
        for bad in [
            &[][..],
            &["frobnicate"],
            &["list-assets"],
            &["check", "--nope"],
            &["check", "--only"],
            &["update", "--force", "--updates-only"],
        ] {
            let text = usage(bad);
            assert!(!text.is_empty(), "{bad:?}");
        }
    }

    #[test]
    fn help_and_version_are_info() {
        for flags in [&["--help"][..], &["-h"], &["check", "--help"]] {
            let mut full = vec!["molt"];
            full.extend_from_slice(flags);
            let Parsed::Info(text) = parse(full) else {
                panic!("{flags:?}")
            };
            assert!(text.contains("Usage:"), "{text}");
        }
        for flag in ["--version", "-V"] {
            let Parsed::Info(text) = parse(["molt", flag]) else {
                panic!()
            };
            assert_eq!(
                text.trim_end(),
                format!(
                    "molt {} (event protocol {})",
                    env!("CARGO_PKG_VERSION"),
                    PROTOCOL_VERSION
                )
            );
        }
    }
}
