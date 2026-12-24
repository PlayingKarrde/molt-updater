//! Per-app results, the retype decision and the run summary.
//!
//! git-updater: the `{ repo, id, status, from, to, reason, note, retyped, chooseAsset,
//! stopRun }` result objects from `src/runner.js`, `retypeIfUnavailable`, and
//! `core.buildSummary`.

use serde::{Deserialize, Serialize};

use crate::host::HostInfo;
use crate::ids::AppType;
use crate::release::{Release, Verification};
use crate::{AppKey, MoltError};

/// A type correction found by a check: the project publishes only the other type. Always
/// reported, never silent (PLAN §2). The note's wording differs by direction, which the
/// consumer derives from `to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetypeNotice {
    pub from: AppType,
    pub to: AppType,
    /// The portable folder it will use (to portable), or the kept `dir` (to installer).
    pub dir: Option<String>,
}

impl RetypeNotice {
    /// The one-line disclosure for the CLI summary: the spec's toast wording
    /// (`toast.retype.*` in `docs/ux/copy.md`) without the app names and final full stop.
    /// git-updater's note read "switched to Portable — this app publishes no installer, so
    /// ..."; the meaning is the same. The GUI uses its own notice copy, which names the
    /// platform.
    pub fn note(&self) -> &'static str {
        match self.to {
            AppType::Portable => {
                "switched to Portable: no installer is published, so the portable copy installs alongside any existing one"
            }
            AppType::Installer => {
                "switched to Installer: no portable build is published, so updates install system-wide and will ask for authorization"
            }
        }
    }
}

/// The pure half of git-updater's `retypeIfUnavailable`: should this app switch type, given
/// the release? `None` when it has a pinned `asset`, when its type is published, when
/// nothing usable is published at all, or (to portable) when there is no folder.
/// `portable_dir` is the folder the app would use as portable. Persisting the change
/// (`applyRetypes`) is the engine's, and skips it when the target key already exists.
pub fn retype_decision(
    app: &crate::config::AppDef,
    release: &Release,
    host: &HostInfo,
    portable_dir: Option<&str>,
) -> Option<RetypeNotice> {
    // A hand-pinned asset pattern means the user has already said exactly what they want.
    // (An empty pattern is falsy in git-updater, so it does not count.)
    if app.asset.as_ref().is_some_and(|p| !p.as_str().is_empty()) {
        return None;
    }
    // Only the specific "ships the OTHER type" case retypes. "No <platform> <type> asset"
    // means the release has nothing usable at all, which stays an error the user should see.
    match crate::assets::pick_asset(&release.assets, app.app_type, host, None) {
        Err(crate::MoltError::OnlyShipsOtherType { .. }) => {}
        _ => return None,
    }
    let from = app.app_type;
    let to = from.other();
    let pinned = app.dir.as_deref().filter(|d| !d.is_empty());
    if to == AppType::Portable {
        let dir = pinned.or(portable_dir.filter(|d| !d.is_empty()))?;
        return Some(RetypeNotice {
            from,
            to,
            dir: Some(dir.to_owned()),
        });
    }
    // `dir` is kept rather than dropped: it is unused while the entry is an installer, and
    // it means switching back by hand does not lose the chosen folder.
    Some(RetypeNotice {
        from,
        to,
        dir: pinned.map(str::to_owned),
    })
}

/// Why an app was left out of a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SkipReason {
    Paused,
    SkippedVersion,
    /// The run stopped early (rate limit, bad token) before reaching it.
    RunStopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "outcome",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Outcome {
    /// Up to date.
    Current,
    /// Check found a newer release (git-updater reports this as `updated` in check mode).
    Available,
    Updated,
    Installed,
    /// `--dry-run`: what would happen ("extract X -> dir", "install X silently").
    DryRun {
        plan: String,
        /// The app isn't present, so this would be an install rather than an update.
        #[serde(default)]
        install: bool,
    },
    /// The installer's own window was opened; the row refreshes when it finishes.
    WaitingForInstaller,
    Skipped {
        reason: SkipReason,
    },
    Failed {
        error: MoltError,
    },
    Cancelled,
}

/// One app's result from a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppResult {
    pub key: AppKey,
    #[serde(flatten)]
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification: Option<Verification>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retyped: Option<RetypeNotice>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryCounts {
    pub current: u32,
    pub available: u32,
    pub updated: u32,
    pub installed: u32,
    pub waiting: u32,
    pub skipped: u32,
    pub failed: u32,
    pub cancelled: u32,
    /// Dry run: apps a real run would update or install. They are not in `updated` or
    /// `installed`, because nothing changed (D8-F23). Left out of the JSON when zero.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub would_update: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub would_install: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A batch result: counts for the toast, text for the CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub counts: SummaryCounts,
    /// The error that stopped the run early, if any (`stops_run`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<MoltError>,
    /// The CLI's text summary; `molt check` without `--json` prints it. Its format follows
    /// git-updater's `buildSummary` (header line, then `✓`/`·`/`✗` lines).
    pub text: String,
}

/// Builds the batch summary (git-updater `buildSummary`, extended with Molt's outcomes).
///
/// `text` is the header, then one line per result, in result order:
///
/// ```text
/// updated 1, current 1, failed 1
///   ✓ o/a  1.0.0 → 1.1.0  (note)
///   · o/b  2.0.0 (already current)
///   ✗ o/c  the error's text
/// ```
///
/// The header always has `updated`, `current` and `failed`, in that order, as
/// git-updater's did; `available`, `installed`, `waiting`, `skipped` and `cancelled` follow
/// only when not zero. When a dry run planned something the header starts with
/// `would update N` instead, and `would install N` follows when not zero: git-updater said
/// `updated N` for changes it hadn't made (D8-F23). A missing version prints `—`, never
/// `undefined` (D8-F3), and a failure prints its [`MoltError`]'s text.
pub fn build_summary(results: &[AppResult]) -> Summary {
    let mut counts = SummaryCounts::default();
    let mut stopped_by = None;
    let mut lines = Vec::with_capacity(results.len());
    for r in results {
        let repo = &r.key.repo;
        let to = r.to.as_deref().filter(|v| !v.is_empty()).unwrap_or("—");
        let from = r.from.as_deref().filter(|v| !v.is_empty()).unwrap_or("—");
        let note = |extra: Option<&str>| {
            let mut parts: Vec<&str> = extra.into_iter().collect();
            if let Some(retyped) = &r.retyped {
                parts.push(retyped.note());
            }
            match &r.verification {
                Some(Verification::Skipped { why }) => parts.push(why),
                Some(Verification::ChecksumsFile { .. }) => {
                    parts.push("verified via release checksums file");
                }
                Some(Verification::Digest { .. }) | None => {}
            }
            parts.retain(|p| !p.is_empty());
            if parts.is_empty() {
                String::new()
            } else {
                format!("  ({})", parts.join("; "))
            }
        };
        let line = match &r.outcome {
            Outcome::Updated | Outcome::Installed | Outcome::Available | Outcome::DryRun { .. } => {
                let plan = match &r.outcome {
                    Outcome::DryRun { plan, .. } => Some(plan.as_str()),
                    _ => None,
                };
                match &r.outcome {
                    Outcome::Updated => counts.updated += 1,
                    Outcome::DryRun { install: true, .. } => counts.would_install += 1,
                    Outcome::DryRun { install: false, .. } => counts.would_update += 1,
                    Outcome::Installed => counts.installed += 1,
                    _ => counts.available += 1,
                }
                format!("  ✓ {repo}  {from} → {to}{}", note(plan))
            }
            Outcome::Current => {
                counts.current += 1;
                // A type correction usually lands here (the app turns out to be installed
                // already), so its note must not be dropped.
                format!("  · {repo}  {to} (already current){}", note(None))
            }
            Outcome::WaitingForInstaller => {
                counts.waiting += 1;
                format!(
                    "  … {repo}  waiting for the installer to finish{}",
                    note(None)
                )
            }
            Outcome::Skipped { reason } => {
                counts.skipped += 1;
                // `state.paused` / `state.skipped` in docs/ux/copy.md.
                let why = match reason {
                    SkipReason::Paused => "update paused".to_owned(),
                    SkipReason::SkippedVersion => match r.to.as_deref().filter(|v| !v.is_empty()) {
                        Some(v) => format!("skipped {v}"),
                        None => "skipped version".to_owned(),
                    },
                    SkipReason::RunStopped => "not checked: the run stopped early".to_owned(),
                };
                format!("  · {repo}  {why}")
            }
            Outcome::Cancelled => {
                counts.cancelled += 1;
                format!("  · {repo}  cancelled")
            }
            Outcome::Failed { error } => {
                counts.failed += 1;
                if stopped_by.is_none() && error.stops_run() {
                    stopped_by = Some(error.clone());
                }
                format!("  ✗ {repo}  {error}")
            }
        };
        lines.push(line);
    }
    // D8-F23: a dry run says what would happen.
    let updated = if counts.would_update + counts.would_install > 0 {
        format!("would update {}", counts.would_update)
    } else {
        format!("updated {}", counts.updated)
    };
    let mut header = format!(
        "{updated}, current {}, failed {}",
        counts.current, counts.failed
    );
    for (label, n) in [
        ("would install", counts.would_install),
        ("available", counts.available),
        ("installed", counts.installed),
        ("waiting", counts.waiting),
        ("skipped", counts.skipped),
        ("cancelled", counts.cancelled),
    ] {
        if n > 0 {
            header.push_str(&format!(", {label} {n}"));
        }
    }
    let text = std::iter::once(header)
        .chain(lines)
        .collect::<Vec<_>>()
        .join("\n");
    Summary {
        counts,
        stopped_by,
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{RateLimitKind, TokenSource};
    use crate::ids::RepoRef;
    use crate::release::DigestAlgo;

    fn result(repo: &str, outcome: Outcome) -> AppResult {
        AppResult {
            key: AppKey::new(repo.parse::<RepoRef>().unwrap(), AppType::Portable),
            outcome,
            from: None,
            to: None,
            asset: None,
            verification: None,
            retyped: None,
        }
    }

    #[test]
    fn molt_outcomes_extend_the_header_only_when_present() {
        let mut available = result("o/a", Outcome::Available);
        available.from = Some("1".into());
        available.to = Some("2".into());
        let mut installed = result("o/b", Outcome::Installed);
        installed.to = Some("3".into());
        let mut paused = result(
            "o/c",
            Outcome::Skipped {
                reason: SkipReason::Paused,
            },
        );
        paused.to = Some("4".into());
        let mut skipped = result(
            "o/d",
            Outcome::Skipped {
                reason: SkipReason::SkippedVersion,
            },
        );
        skipped.to = Some("v5".into());
        let s = build_summary(&[
            available,
            installed,
            paused,
            skipped,
            result("o/f", Outcome::WaitingForInstaller),
            result("o/g", Outcome::Cancelled),
        ]);
        assert_eq!(
            s.text,
            "updated 0, current 0, failed 0, available 1, installed 1, waiting 1, skipped 2, cancelled 1\n\
             \x20 ✓ o/a  1 → 2\n\
             \x20 ✓ o/b  — → 3\n\
             \x20 · o/c  update paused\n\
             \x20 · o/d  skipped v5\n\
             \x20 … o/f  waiting for the installer to finish\n\
             \x20 · o/g  cancelled"
        );
        assert_eq!(s.counts.skipped, 2);
    }

    /// D8-F23: git-updater's header said "updated 2" here.
    #[test]
    fn a_dry_run_says_what_would_happen() {
        let dry = |repo: &str, from: Option<&str>, install| AppResult {
            from: from.map(Into::into),
            to: Some("2".into()),
            ..result(
                repo,
                Outcome::DryRun {
                    plan: "extract x.zip -> /apps/x".into(),
                    install,
                },
            )
        };
        let update = dry("o/a", Some("1"), false);
        let install = dry("o/b", None, true);

        let both = build_summary(&[update.clone(), install.clone()]);
        assert_eq!(
            both.text,
            "would update 1, current 0, failed 0, would install 1\n\
             \x20 ✓ o/a  1 → 2  (extract x.zip -> /apps/x)\n\
             \x20 ✓ o/b  — → 2  (extract x.zip -> /apps/x)"
        );
        assert_eq!((both.counts.updated, both.counts.installed), (0, 0));
        assert_eq!(
            (both.counts.would_update, both.counts.would_install),
            (1, 1)
        );

        let header = |r| build_summary(&[r]).text.lines().next().unwrap().to_owned();
        assert_eq!(header(update), "would update 1, current 0, failed 0");
        assert_eq!(
            header(install),
            "would update 0, current 0, failed 0, would install 1"
        );
    }

    #[test]
    fn a_missing_version_is_a_dash_never_undefined() {
        let s = build_summary(&[
            result("o/a", Outcome::Updated),
            result("o/b", Outcome::Current),
        ]);
        assert_eq!(
            s.text,
            "updated 1, current 1, failed 0\n  ✓ o/a  — → —\n  · o/b  — (already current)"
        );
        assert!(!s.text.contains("undefined"));
    }

    #[test]
    fn notes_come_from_the_retype_and_the_verification() {
        let mut r = result("o/a", Outcome::Updated);
        r.from = Some("1".into());
        r.to = Some("2".into());
        r.retyped = Some(RetypeNotice {
            from: AppType::Installer,
            to: AppType::Portable,
            dir: None,
        });
        r.verification = Some(Verification::ChecksumsFile {
            algo: DigestAlgo::Sha256,
            file: "SHA256SUMS".into(),
        });
        let mut quiet = result("o/b", Outcome::Updated);
        quiet.verification = Some(Verification::Digest {
            algo: DigestAlgo::Sha256,
        });
        let s = build_summary(&[r, quiet]);
        let lines: Vec<&str> = s.text.lines().collect();
        assert_eq!(
            lines[1],
            "  ✓ o/a  1 → 2  (switched to Portable: no installer is published, so the portable copy installs alongside any existing one; verified via release checksums file)"
        );
        assert_eq!(lines[2], "  ✓ o/b  — → —");
    }

    #[test]
    fn the_first_run_stopping_error_is_reported() {
        let rate = MoltError::RateLimited {
            limit: RateLimitKind::Secondary {
                retry_after_secs: None,
            },
            authenticated: true,
        };
        let token = MoltError::BadToken {
            token: TokenSource::Saved,
        };
        let failed = |repo: &str, error: &MoltError| {
            result(
                repo,
                Outcome::Failed {
                    error: error.clone(),
                },
            )
        };
        let s = build_summary(&[
            failed("o/a", &MoltError::RepoMissing),
            failed("o/b", &rate),
            failed("o/c", &token),
        ]);
        assert_eq!(s.stopped_by, Some(rate));
        assert_eq!(s.counts.failed, 3);
        assert!(s.text.contains("  ✗ o/a  repository not found"));

        let none = build_summary(&[failed("o/a", &MoltError::RepoMissing)]);
        assert_eq!(none.stopped_by, None);
    }
}
