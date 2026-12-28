//! What the window says: the wording of `docs/ux/copy.md` for states, failures and ages.

use molt_core::error::{
    ChooseAssetReason, InstallerExit, MoltError, NoReleasesReason, RateLimitKind, TokenSource,
    WindowReason,
};
use molt_core::status::{AppSnapshot, BusyLabel, Notice, PrimaryAction, QueueReason, RowState};
use molt_core::{AppType, Timestamp};

pub fn type_name(t: AppType) -> &'static str {
    match t {
        AppType::Portable => "Portable",
        AppType::Installer => "Installer",
    }
}

pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "3 days ago", or the date once it is more than a month old.
pub fn ago(then: Timestamp, now: Timestamp) -> String {
    let mins = (now.0 - then.0).max(0) / 60_000;
    match mins {
        0 => "just now".into(),
        1..60 => format!("{mins} min ago"),
        60..1440 => format!("{} h ago", mins / 60),
        1440..2880 => "yesterday".into(),
        2880..43_200 => format!("{} days ago", mins / 1440),
        _ => date(then),
    }
}

/// "12 Nov 2024" (UTC).
fn date(t: Timestamp) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // Days since 0000-03-01, in 400-year eras (Howard Hinnant's civil_from_days).
    let z = t.0.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{day} {} {year}", MONTHS[(month - 1) as usize])
}

/// "04:12", or "1:04:12" above an hour.
pub fn countdown(until: Timestamp, now: Timestamp) -> String {
    let s = ((until.0 - now.0).max(0) + 999) / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Download progress of one row: bytes so far and the size, when known.
pub type Progress = (u64, Option<u64>);

pub fn status(app: &AppSnapshot, progress: Option<Progress>, now: Timestamp) -> String {
    let name = &app.key.repo.repo;
    match &app.state {
        RowState::Loading => "Loading…".into(),
        RowState::NotChecked => "Not checked".into(),
        RowState::NotInstalled => "Not installed".into(),
        RowState::Checking => "Checking…".into(),
        RowState::WaitingGithub { resume_at, .. } => match resume_at {
            Some(t) => format!("Waiting for GitHub · {}", countdown(*t, now)),
            None => "Waiting for GitHub".into(),
        },
        RowState::Queued { .. } => "Queued".into(),
        RowState::ClosingApp => format!("Closing {name}…"),
        RowState::Downloading => match progress {
            Some((done, Some(total))) if total > 0 => format!("{}%", done * 100 / total),
            Some((done, _)) => format!("{} MB", done / 1_048_576),
            None => "0%".into(),
        },
        RowState::Verifying { .. } => "Verifying…".into(),
        RowState::Installing { .. } => "Installing…".into(),
        RowState::WaitingInstaller { .. } => "Waiting for installer…".into(),
        RowState::Moving { .. } => "Moving files…".into(),
        RowState::Current => "Up to date".into(),
        RowState::UpdateAvailable => "Update available".into(),
        RowState::AvailableToInstall => "Available to install".into(),
        RowState::Updated => "Updated".into(),
        RowState::Installed => "Installed".into(),
        RowState::Skipped => match &app.latest {
            Some(l) => format!("Skipped {}", l.version),
            None => "Skipped".into(),
        },
        RowState::Paused => "Update paused".into(),
        RowState::Failed { error } => short(error),
        RowState::AppRunning { .. } => format!("{name} is running"),
        RowState::ChooseDownload { .. } => "Choose a download".into(),
        RowState::RateLimited { .. } => "Rate limited".into(),
        RowState::BadToken { .. } => "GitHub token rejected".into(),
        RowState::RepoMissing => "Repository not found".into(),
        RowState::NoReleases { .. } => "No releases".into(),
        RowState::TypeUnavailable { ships } => format!("Only {} builds", ships.as_str()),
        RowState::InstallerUnfinished => "Installer not finished".into(),
        RowState::FinishByHand => "Finish in the disk image".into(),
    }
}

/// A failure in a few words, for the row and the toast (copy.md §2.3, "Short").
pub fn short(e: &MoltError) -> String {
    use MoltError as E;
    match e {
        E::Network {
            tls_untrusted: true,
            ..
        } => "Connection not trusted".into(),
        E::Network { .. } => "Couldn't reach GitHub".into(),
        E::Http { status, .. } => format!("GitHub error {status}"),
        E::DownloadFailed { .. } => "Download failed".into(),
        E::AssetTooLarge { .. } => "Download too large".into(),
        E::VerificationFailed { .. } => "Checksum didn't match".into(),
        E::Extract { .. } => "Couldn't extract".into(),
        E::SignatureBroken { .. } => "Signature check failed".into(),
        E::DmgContainsPkg => "Disk image holds an installer".into(),
        E::DiskImage { .. } => "Disk image couldn't open".into(),
        E::InstallerFailed {
            exit, exit_code, ..
        } => match exit {
            InstallerExit::Cancelled => "Installer cancelled".into(),
            InstallerExit::AnotherRunning => "Another installer is running".into(),
            InstallerExit::CantOpen => "Installer couldn't open".into(),
            InstallerExit::Invalid => "Installer is invalid".into(),
            InstallerExit::Other => match exit_code {
                Some(c) => format!("Installer failed ({c})"),
                None => "Installer failed".into(),
            },
        },
        E::InstallerNeedsWindow {
            why: WindowReason::NeedsElevation,
            ..
        } => "Needs administrator rights".into(),
        E::InstallerNeedsWindow { .. } => "Unknown installer type".into(),
        E::PortableFolderUnset => "Folder not set".into(),
        _ => "Failed".into(),
    }
}

/// A failure as the app's row would put it, and whether it waits for the user rather than
/// being an error.
pub fn failure(e: &MoltError) -> (String, bool) {
    let state = match RowState::for_failure(e) {
        None | Some(RowState::Failed { .. }) => return (short(e), false),
        Some(state) => state,
    };
    let words = match &state {
        RowState::AppRunning { .. } => "The app is running".into(),
        RowState::ChooseDownload { .. } => "Choose a download".into(),
        RowState::RateLimited { .. } => "Rate limited".into(),
        RowState::BadToken { .. } => "GitHub token rejected".into(),
        RowState::RepoMissing => "Repository not found".into(),
        RowState::NoReleases { .. } => "No releases".into(),
        RowState::TypeUnavailable { ships } => format!("Only {} builds", ships.as_str()),
        RowState::InstallerUnfinished => "Installer not finished".into(),
        RowState::FinishByHand => "Finish in the disk image".into(),
        _ => short(e),
    };
    let error = matches!(
        state,
        RowState::BadToken { .. } | RowState::RepoMissing | RowState::NoReleases { .. }
    );
    (words, !error)
}

/// The details pane's sentence about the state: what happened and what to do.
pub fn reason(app: &AppSnapshot, now: Timestamp) -> String {
    let repo = &app.key.repo;
    let name = &repo.repo;
    let latest = app.latest.as_ref().map_or("this release", |l| &l.version);
    match &app.state {
        RowState::Queued { reason, .. } => match reason {
            QueueReason::DownloadSlot => "Waiting for a download slot.".into(),
            QueueReason::InstallLane => "Waiting for another installer to finish.".into(),
            QueueReason::UpdateLock => "Waiting for the molt command to finish updating.".into(),
        },
        RowState::WaitingGithub { throttled: true, .. } => {
            "GitHub asked Molt to slow down. This resumes by itself.".into()
        }
        RowState::WaitingGithub { .. } => {
            "GitHub's rate limit is used up. This resumes by itself.".into()
        }
        RowState::WaitingInstaller { .. } => {
            "Finish the installer window. Molt will notice when it's done.".into()
        }
        RowState::Failed { error } => long(error),
        RowState::AppRunning { error: MoltError::FilesInUse } => format!(
            "Some of {name}'s files are in use, so Molt put everything back as it was. Close {name}, then retry."
        ),
        RowState::AppRunning { .. } => format!(
            "{name} is running, so Molt didn't update it. Close it, then retry, or let Molt close it."
        ),
        RowState::ChooseDownload { reason } => match reason {
            ChooseAssetReason::NothingForPlatform { platform, app_type } => format!(
                "No file in {latest} is clearly a {platform} {app_type} build, so Molt won't guess. Choose the right file and Molt will remember it."
            ),
            ChooseAssetReason::PatternMatchesNothing { pattern } => format!(
                "Your saved choice ({pattern}) matches no file in {latest}. The project may have renamed its files. Choose again."
            ),
            ChooseAssetReason::PatternAmbiguous { pattern, count } => format!(
                "Your saved choice ({pattern}) matches {count} files in {latest}. Choose the right one to make it specific."
            ),
        },
        RowState::RateLimited {
            limit: RateLimitKind::Primary { reset: Some(t) },
        } => format!(
            "GitHub's rate limit was used up, so this check didn't run. It resets in {}. A token raises the limit from 60 to 5,000 an hour.",
            countdown(*t, now)
        ),
        RowState::RateLimited { .. } => {
            "GitHub's rate limit was used up, so this check didn't run. Retry in a while.".into()
        }
        RowState::BadToken {
            error: MoltError::BadToken {
                token: TokenSource::Env,
            },
        } => "GitHub rejected the token in the GITHUB_TOKEN environment variable. It may have expired or been revoked.".into(),
        RowState::BadToken { .. } => {
            "GitHub rejected your token. It may have expired or been revoked. Replace it.".into()
        }
        RowState::RepoMissing => format!(
            "{repo} wasn't found on GitHub. It may have been deleted, renamed or made private."
        ),
        RowState::NoReleases {
            error: MoltError::NoReleases { why },
        } => match why {
            NoReleasesReason::None => {
                format!("{repo} has no releases yet, so there's nothing to install.")
            }
            NoReleasesReason::NoneWithPrefix { prefix } => {
                format!("{repo} has no releases whose tag starts with \"{prefix}\".")
            }
            NoReleasesReason::OnlyPrereleases => format!(
                "{repo} has only beta (pre-release) versions. Include beta versions to follow them."
            ),
        },
        RowState::TypeUnavailable { ships } => format!(
            "{repo} publishes only {} builds for this computer. Switch to {} to update it.",
            ships.as_str(),
            type_name(*ships)
        ),
        RowState::InstallerUnfinished => {
            "Molt watched for 10 minutes and the installer hasn't finished. When it's done, press Check.".into()
        }
        RowState::FinishByHand => {
            "This disk image asks you to accept a licence, and Molt won't accept one for you. Accept it, copy the app into its folder, then press Check.".into()
        }
        _ => String::new(),
    }
}

/// A failure in full (copy.md §2.3, "Long").
pub fn long(e: &MoltError) -> String {
    use MoltError as E;
    match e {
        E::Network {
            tls_untrusted: true,
            detail,
            ..
        } => format!(
            "The network's security certificate isn't trusted. This is common on a corporate VPN or proxy: try again off it, or ask your IT team. ({detail})"
        ),
        E::Network { host, detail, .. } => format!(
            "Molt couldn't reach {host}. Check your internet connection, then retry. ({detail})"
        ),
        E::Http { status, .. } => format!(
            "GitHub answered with an error ({status}). It's usually temporary; retry in a minute."
        ),
        E::DownloadFailed { detail, .. } => {
            format!("The download failed: {detail}. Nothing was installed.")
        }
        E::VerificationFailed { .. } => "The download didn't match the checksum the release publishes, so Molt didn't install it. Retry; if it happens again, the release itself may be broken.".into(),
        E::Extract { file, .. } => {
            format!("{file} couldn't be extracted. It may be damaged. Nothing was changed.")
        }
        E::SignatureBroken { reason } => format!(
            "The updated app failed macOS's signature check ({reason}), so Molt put the previous version back. Nothing changed."
        ),
        E::PortableFolderUnset => {
            "Choose a folder for portable apps. This app can't be installed or updated until you do.".into()
        }
        other => {
            let mut s = other.to_string();
            if let Some(c) = s.get(..1) {
                s = c.to_uppercase() + &s[1..];
            }
            s + "."
        }
    }
}

pub fn action(a: &PrimaryAction, present: bool) -> String {
    match a {
        PrimaryAction::Check | PrimaryAction::ChangeRepo => "Check".into(),
        PrimaryAction::Install => "Install".into(),
        PrimaryAction::Update => "Update".into(),
        PrimaryAction::Cancel => "Cancel".into(),
        PrimaryAction::Open => "Open".into(),
        PrimaryAction::Retry if !present => "Retry install".into(),
        PrimaryAction::Retry => "Retry".into(),
        PrimaryAction::CloseAndRetry => "Close & retry".into(),
        PrimaryAction::Choose => "Choose…".into(),
        PrimaryAction::FixToken => "Fix token…".into(),
        PrimaryAction::SwitchType { .. } => "Switch type".into(),
        PrimaryAction::Busy { label } => match label {
            BusyLabel::Closing => "Closing…",
            BusyLabel::Installing => "Installing…",
            BusyLabel::Moving => "Moving…",
        }
        .into(),
    }
}

pub fn notice(n: &Notice) -> (String, String) {
    match n {
        Notice::Retyped { notice } => match notice.to {
            AppType::Portable => (
                "Switched to Portable".into(),
                "This app publishes no installer for this computer, so the portable copy installs alongside any existing one.".into(),
            ),
            AppType::Installer => (
                "Switched to Installer".into(),
                "This app publishes no portable build for this computer, so updates install system-wide and will ask for authorization.".into(),
            ),
        },
        Notice::RelocationUsedExisting { path, old } => (
            "Used the files already there".into(),
            format!("{path} already had files, so Molt is using those. The old copy is still in {old}."),
        ),
        Notice::RelocationCopyNotDeleted { path, old, reason } => (
            "The old copy is still there".into(),
            format!("Copied to {path}, but the old copy in {old} couldn't be deleted: {reason}."),
        ),
        Notice::Unverified => (
            "Last install wasn't verified".into(),
            "The release publishes no checksum, so Molt couldn't check the download. It installed it anyway, as git-updater did.".into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_ages() {
        let day = 86_400_000;
        assert_eq!(date(Timestamp(0)), "1 Jan 1970");
        assert_eq!(date(Timestamp(19_782 * day)), "29 Feb 2024");
        assert_eq!(date(Timestamp(20_088 * day - 1)), "30 Dec 2024");
        let now = Timestamp(100 * day);
        assert_eq!(ago(Timestamp(now.0 + 5), now), "just now");
        assert_eq!(ago(Timestamp(now.0 - 3 * day), now), "3 days ago");
        assert_eq!(countdown(Timestamp(now.0 + 252_000), now), "04:12");
    }
}
