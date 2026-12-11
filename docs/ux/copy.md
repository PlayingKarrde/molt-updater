# Feedback and copy

Every user-facing string, grouped by where it appears. Builders use these verbatim.
WP-U3 (the copy pass) edits this file, not the code.

## 0. Voice and rules

git-updater's voice, kept: **plain, specific, and says the consequence**. It tells the
user what happened, what it means for them, and what to do next.

| Rule | Example |
|---|---|
| Say what happened in the user's terms, then the consequence. | "Switched to Installer. This app publishes no portable build for Windows, so updates install system-wide and will ask for authorization." |
| Name the thing. Never "the app", "an error". | "ShareX is running." |
| Give the recovery as an action the user can take, ideally a button. | "Close it, then retry." + **Close & retry** |
| Say when nothing changed. Users worry about half-done installs. | "Nothing was installed." |
| Short in rows and toasts, full in the details pane and Activity. | Row: "Checksum didn't match". Details: the full sentence. |
| Sentence case everywhere. No exclamation marks. No "please", no "oops", no "successfully". | "Updated", not "Successfully updated!" |
| Buttons are verbs; they say what happens. | **Close and update**, not **OK** |
| Ellipsis (…) on a button or menu item only when more input follows. | "Choose download…", "Change folder…" |
| Use "Molt" in running text; "Molt Updater" in titles, About and the window title. | |
| Versions are shown as Molt normalises them (no leading `v`), tags as-is when non-numeric. | |
| Numbers: thousands separators; sizes "12.4 MB", "830 KB"; durations "4 s", "2 min". | |
| Ages: "just now" (< 1 min), "{n} min ago", "{n} h ago", "yesterday", "{n} days ago" (< 7), then "12 Nov", then "12 Nov 2024". Exact time in tooltips. | |
| Times of day follow the OS 12/24-hour setting. | |
| Plurals: every `{n}` string has singular and plural forms. Listed as `one / other`. | |
| Paths are shown with the OS separator. Example paths in this spec use Windows. | |

Placeholders: `{name}` app display name (the repo name), `{owner}`, `{repo}`, `{v}`/`{new}`
latest version, `{cur}` installed version, `{n}` counts, `{category}`, `{path}`,
`{platform}` (e.g. "Windows x64", "macOS arm64", "Linux x64"), `{time}` time of day,
`{age}` relative age.

Em dashes in examples below ("— Undo") show where a toast's action button sits; they are
not part of the text.

---

## 1. Toolbar, chips, sidebar, status bar

| Key | String |
|---|---|
| toolbar.search.placeholder | Search apps |
| toolbar.search.hint | Ctrl+F / ⌘F |
| toolbar.search.clear | Clear search |
| toolbar.check.all | Check all |
| toolbar.check.n | Check {n} |
| toolbar.check.selected | Check {n} selected |
| toolbar.check.tooltip.all | Checks every app for a newer release, and checks for a Molt update. |
| toolbar.check.tooltip.n | Checks the {n} apps shown. |
| toolbar.check.tooltip.busy | {b} of these are already being checked or updated and will be left alone. |
| toolbar.update.n | Update {n} |
| toolbar.update.selected | Update {n} selected |
| toolbar.update.zero | Update |
| toolbar.update.tooltip | Updates the {n} apps shown that have an update. Paused and skipped apps are left out. |
| toolbar.update.tooltip.selected | Updates the {n} selected apps that have an update, including paused or skipped ones. |
| toolbar.update.tooltip.zero | No updates to install. Check for updates first. |
| toolbar.install.n | Install {n} |
| toolbar.install.selected | Install {n} selected |
| toolbar.install.tooltip | Installs the {n} apps shown that aren't installed on this computer yet. |
| toolbar.settings | Settings |
| chips.label | Show |
| chips.all | All {n} |
| chips.updates | Updates {n} |
| chips.failed | Failed {n} |
| chips.notInstalled | Not installed {n} |
| chips.pausedSkipped | Paused & skipped {n} |
| chips.dropdown | Show: {filter} ({n}) |
| sidebar.apps | Apps |
| sidebar.allApps | All apps |
| sidebar.categories | Categories |
| sidebar.noCategory | No category |
| sidebar.newCategory | New category |
| sidebar.activity | Activity |
| sidebar.activity.badge.a11y | {n} new problem / {n} new problems |
| sidebar.addApp | Add app |
| sidebar.category.tooltip | {category} · {path} |
| sidebar.category.updates.a11y | {n} update / {n} updates |
| sidebar.category.menu.rename | Rename… |
| sidebar.category.menu.changeFolder | Change folder… |
| sidebar.category.menu.openFolder | Open folder |
| sidebar.category.menu.moveUp | Move up |
| sidebar.category.menu.moveDown | Move down |
| sidebar.category.menu.check | Check {n} |
| sidebar.category.menu.update | Update {n} |
| sidebar.category.menu.remove | Remove category |
| sidebar.category.remove.disabled | Move its {n} app to another category first. / Move its {n} apps to another category first. |
| sidebar.category.changeFolder.locked | Wait for {name} to finish updating, then change the folder. |
| sidebar.category.picker.title | Select the folder for {category} |
| status.jobs.checking | Checking {done} of {n} |
| status.jobs.updating | Updating · {r} running · {q} queued |
| status.jobs.both | Checking {done} of {n} · Updating {r} running · {q} queued |
| status.jobs.rateWait | Waiting for GitHub · resumes in {mm:ss} |
| status.jobs.lock | Waiting for the molt command to finish |
| status.jobs.finishing | Finishing {n} install before quitting… / Finishing {n} installs before quitting… |
| status.jobs.cancelAll | Cancel all |
| status.jobs.popover.title | Running and queued |
| status.quota | GitHub: {r} of {limit} left |
| status.quota.noToken | GitHub: {r} of 60 left · Add token |
| status.quota.unknown | GitHub: not checked yet |
| status.quota.zero | GitHub: 0 left · resets {time} |
| status.quota.tooltip | Resets at {time}. With a token the limit is 5,000 an hour. |
| status.checked | Checked {age} |
| status.checked.never | Not checked yet |
| status.activity | Activity |

## 2. Table

| Key | String |
|---|---|
| table.col.select.a11y | Select |
| table.col.app | App |
| table.col.owner | Owner |
| table.col.current | Current |
| table.col.available | Available |
| table.col.version | Version |
| table.col.released | Released |
| table.col.status | Status |
| table.col.action.a11y | Actions |
| table.selectAll.a11y | Select all shown apps |
| table.group | {CATEGORY} · {n} app / {n} apps · {u} update / {u} updates |
| table.group.collapse.tooltip | Hide these apps / Show these apps |
| table.badge.portable | Portable |
| table.badge.installer | Installer |
| table.badge.beta | Beta |
| table.badge.paused | Paused |
| table.badge.notice.a11y | Has a notice |
| table.name.tooltip | {owner}/{repo} · {path} (installer apps: {owner}/{repo} · Installer) |
| table.version.unknown | Unknown |
| table.version.unknown.tooltip | Installed, but Molt couldn't detect which version. |
| table.version.notInstalled | Not installed |
| table.version.none | — |
| table.version.loading | … |
| table.more.a11y | More actions for {name} |
| table.sortOutdated | Sort outdated · Re-sort |
| table.locked.tooltip | Locked while {name} is updating. You can change this when it finishes. |

### 2.1 Row status text

(Same as `row-states.md` §2; listed here for completeness.)

| Key | String |
|---|---|
| state.loading | Loading… |
| state.notChecked | Not checked |
| state.notInstalled | Not installed |
| state.checking | Checking… |
| state.waitingGithub | Waiting for GitHub · {mm:ss} |
| state.queued | Queued |
| state.closingApp | Closing {name}… |
| state.downloading | Downloading {pct}% |
| state.downloading.unknownSize | Downloading {mb} MB |
| state.verifying | Verifying… |
| state.installing | Installing… |
| state.waitingInstaller | Waiting for installer… |
| state.moving | Moving files… |
| state.current | Up to date |
| state.updateAvailable | Update available |
| state.availableToInstall | Available to install |
| state.updated | Updated |
| state.installed | Installed |
| state.skipped | Skipped {v} |
| state.paused | Update paused |
| state.appRunning | {name} is running |
| state.chooseDownload | Choose a download |
| state.rateLimited | Rate limited |
| state.badToken | GitHub token rejected |
| state.repoMissing | Repository not found |
| state.noReleases | No releases |
| state.typeUnavailable | Only {portable/installer} builds |
| state.installerUnfinished | Installer not finished |
| state.finishByHand | Finish in the disk image |
| state.stale.tooltip | Last checked {age} |

### 2.2 Row actions and context menu

| Key | String |
|---|---|
| action.check | Check |
| action.update | Update |
| action.install | Install |
| action.retry | Retry |
| action.retryInstall | Retry install |
| action.cancel | Cancel |
| action.open | Open |
| action.choose | Choose… |
| action.closeRetry | Close & retry |
| action.fixToken | Fix token… |
| action.changeRepo | Change repo… |
| action.switchType | Switch to {Portable/Installer} |
| action.closing | Closing… |
| action.installing | Installing… |
| action.installing.tooltip | Installing can't be stopped part-way. It takes a moment. |
| action.moving | Moving… |
| action.stopWaiting | Stop waiting |
| action.openInstallerAgain | Open installer again |
| action.openDiskImageAgain | Open disk image again |
| action.updateAnyway | Update anyway |
| action.reinstall | Reinstall {cur} |
| action.skip | Skip {v} |
| action.stopSkipping | Stop skipping |
| action.pause | Pause updates |
| action.resume | Resume updates |
| action.turnOnBeta | Include beta versions |
| action.editTagPrefix | Edit tag prefix |
| action.addToken | Add a token… |
| action.copyError | Copy error |
| action.viewInActivity | View in Activity |
| action.viewOnGithub | View on GitHub |
| menu.open | Open {name} |
| menu.openFolder | Open folder |
| menu.openFolder.disabled | Not installed yet |
| menu.checkNow | Check now |
| menu.checkNow.disabled.checking | Already checking |
| menu.checkNow.disabled.updating | Updating |
| menu.updateTo | Update to {v} |
| menu.installV | Install {v} |
| menu.install | Install |
| menu.retry | Retry |
| menu.cancel | Cancel |
| menu.closeAndUpdate | Close {name} and update |
| menu.closeAndUpdate.disabled | Wait for the current job |
| menu.reinstall | Reinstall {cur} |
| menu.chooseDownload | Choose download… |
| menu.changeDownload | Change download… |
| menu.skip | Skip {v} |
| menu.stopSkipping | Stop skipping {v} |
| menu.pause | Pause updates |
| menu.resume | Resume updates |
| menu.moveTo | Move to category |
| menu.moveTo.none | No category |
| menu.moveTo.locked | {name} is updating |
| menu.moveUp | Move up |
| menu.moveDown | Move down |
| menu.move.top | Already at the top |
| menu.move.bottom | Already at the bottom |
| menu.move.sorted | Sort by Manual order to reorder |
| menu.viewRelease | View release on GitHub |
| menu.showDetails | Show details |
| menu.stopTracking | Stop tracking {name} |
| menu.stopTracking.disabled.download | Cancel the update first |
| menu.stopTracking.disabled.install | Wait for it to finish |
| menu.stopTracking.disabled.waiting | Stop waiting first |
| menu.multi.check | Check {n} |
| menu.multi.update | Update {n} |
| menu.multi.install | Install {n} |
| menu.multi.stopTracking | Stop tracking {n} apps |

### 2.3 Row failure reasons

Short = the row's status text and the toast. Long = the details pane, Activity, and the
status-block text. Recovery = the buttons offered (`row-states.md` §3). `{detail}` is the
engine's technical text, shown in Activity's detail only.

| Engine error | Short | Long |
|---|---|---|
| Network error | Couldn't reach GitHub | Molt couldn't reach {host}. Check your internet connection, then retry. ({detail}) |
| Network error, untrusted TLS certificate | Connection not trusted | The network's security certificate isn't trusted. This is common on a corporate VPN or proxy: try again off it, or ask your IT team. ({detail}) |
| Unexpected GitHub HTTP status | GitHub error {status} | GitHub answered with an error ({status}). It's usually temporary; retry in a minute. |
| Rate limited (after cancel) | Rate limited | GitHub's rate limit was used up, so this check didn't run. It resets at {time}. A token raises the limit from 60 to 5,000 an hour. |
| Throttled (secondary limit, after cancel) | Rate limited | GitHub asked Molt to slow down, so this check didn't run. Retry in a minute. |
| Bad token | GitHub token rejected | GitHub rejected your token. It may have expired or been revoked. Replace or remove it in Settings. |
| Bad token (env var) | GitHub token rejected | GitHub rejected the token in the GITHUB_TOKEN environment variable. It may have expired or been revoked. |
| Repo missing | Repository not found | {owner}/{repo} wasn't found on GitHub. It may have been deleted, renamed or made private. If it moved, change the repository. |
| No releases | No releases | {owner}/{repo} has no releases yet, so there's nothing to install. |
| No releases with tag prefix | No releases | {owner}/{repo} has no releases whose tag starts with "{prefix}". Check the tag prefix in Advanced. |
| Only pre-releases, beta off | No releases | {owner}/{repo} has only beta (pre-release) versions. Include beta versions to follow them. |
| chooseAsset: nothing fits | Choose a download | No file in {v} is clearly a {platform} {type} build, so Molt won't guess. Choose the right file and Molt will remember it. |
| chooseAsset: saved pattern matches nothing | Choose a download | Your saved choice ({pattern}) matches no file in {v}. The project may have renamed its files. Choose again. |
| chooseAsset: saved pattern matches several | Choose a download | Your saved choice ({pattern}) matches {n} files in {v}. Choose the right one to make it specific. |
| Type unavailable (portable app, installer only) | Only installer builds | {owner}/{repo} publishes only an installer for {platform}. Switch to Installer to update it. |
| Type unavailable (installer app, portable only) | Only portable builds | {owner}/{repo} publishes only portable builds for {platform}. Switch to Portable to update it. |
| App running (pre-download or pre-swap) | {name} is running | {name} is running, so Molt didn't update it. Close it, then retry, or let Molt close it. |
| Files in use (Windows swap) | {name} is running | Some of {name}'s files are in use, so Molt put everything back as it was. Close {name}, then retry. |
| Download HTTP error | Download failed | The download failed ({status}). Nothing was installed. Retry. |
| Download over size cap | Download too large | {file} is larger than {cap}, Molt's safety limit, so it wasn't downloaded. |
| Checksum mismatch | Checksum didn't match | The download didn't match the checksum the release publishes, so Molt didn't install it. Retry; if it happens again, the release itself may be broken. |
| Archive has no files / corrupt | Couldn't extract | {file} couldn't be extracted. It may be damaged or not the kind of archive its name says. Nothing was changed. |
| Installer cancelled (Windows 1602) | Installer cancelled | The installer was cancelled. Nothing changed. Retry to run it again. |
| Needs admin and no window could open (1603, elevation) | Needs administrator rights | The installer needs administrator rights and couldn't ask for them. Run the installer yourself from the release page, or run Molt as administrator. |
| Another installer running (1618) | Another installer is running | Another installer is already running. Wait for it to finish, then retry. |
| Installer can't be opened (1619) | Installer couldn't open | The installer file couldn't be opened. Retry to download it again. |
| Installer invalid (1620) | Installer is invalid | The installer file is invalid. Retry; if it happens again, choose a different download. |
| Other installer exit | Installer failed ({code}) | The installer stopped with an error (exit code {code}). If {name} is open, close it and retry. |
| Unknown installer kind, no window possible | Unknown installer type | Molt couldn't tell what kind of installer {file} is. Set the installer type in Advanced, or install it yourself from the release page. |
| Linux package needs root, no installer app to hand it to | Needs administrator rights | Installing a system package needs administrator rights. Open {file} with your software installer, or install it from a terminal. |
| macOS signature rollback | Signature check failed | The updated app failed macOS's signature check ({reason}), so Molt put the previous version back. Nothing changed. |
| macOS dmg contains a .pkg | Disk image holds an installer | This disk image contains an installer package (.pkg) rather than an app, which Molt can't install as a portable app. Install it yourself from the disk image. |
| macOS dmg mount failed | Disk image couldn't open | The disk image couldn't be opened: {reason}. |
| macOS dmg mount timed out | Disk image timed out | Opening the disk image timed out. The file may be on slow or failing storage. Retry. |
| macOS copy failed / timed out | Copy failed | Copying {file} out of the disk image failed: {reason}. Nothing changed. |
| macOS extraction timed out | Couldn't extract | Extracting the archive timed out. Retry. |
| Licence dmg | Finish in the disk image | This disk image asks you to accept a licence, and Molt won't accept one for you. Molt opened it: accept the licence, then drag the app into {path}. Press Check when you're done. |
| Installer window timeout | Installer not finished | Molt watched for 10 minutes and the installer hasn't finished. When it's done, press Check. |
| Anything else | Failed | Something went wrong: {detail}. Nothing was changed. Retry, and if it keeps happening, copy the error into a bug report. |

### 2.4 Waiting and working detail lines (details pane)

| Key | String |
|---|---|
| work.queued.slot | Waiting for a download slot. |
| work.queued.lane | Waiting for another installer to finish. |
| work.queued.lock | Waiting for the molt command to finish updating. |
| work.download.progress | {done} of {total} MB · {rate}/s |
| work.download.eta | About {eta} left |
| work.download.unknown | {done} MB so far |
| work.verify.digest | Checking GitHub's SHA-256 digest. |
| work.verify.digest512 | Checking GitHub's SHA-512 digest. |
| work.verify.file | Checking the release's {file} file. |
| work.verify.none | The release publishes no checksum, so there's nothing to check against. |
| work.install.silent | Installing silently with the {kind} installer. |
| work.install.swap | Putting the new version in place. If anything fails, the previous version stays. |
| work.waitingInstaller.win | Finish the installer window and approve the Windows prompt. Molt will notice when it's done. |
| work.waitingInstaller.mac | Finish the installer and enter your password when macOS asks. Molt will notice when it's done. |
| work.waitingInstaller.linux | Finish installing in your software installer. Molt will notice when it's done. |
| work.waitingGithub | GitHub's rate limit is used up. This resumes at {time}. |
| work.closing | Asking {name} to close… |
| work.moving | Moving {name}'s files to {path}… |

## 3. Retype and other notices

| Key | String |
|---|---|
| notice.retype.portable.title | Switched to Portable |
| notice.retype.portable.body | This app publishes no installer for {platform}, so the portable copy installs alongside any existing one. |
| notice.retype.installer.title | Switched to Installer |
| notice.retype.installer.body | This app publishes no portable build for {platform}, so updates install system-wide and will ask for authorization. |
| notice.relocation.title | Used the files already there |
| notice.relocation.body | {path} already had files, so Molt is using those. The old copy is still in {old}. |
| notice.relocation.copyNotDeleted | Copied to {path}, but the old copy in {old} couldn't be deleted: {reason}. |
| notice.unverified.title | Last install wasn't verified |
| notice.unverified.body | The release publishes no checksum, so Molt couldn't check the download. It installed it anyway, as git-updater did. |
| notice.dismiss | Dismiss |
| toast.retype.portable | {names} switched to Portable: no installer is published, so the portable copy installs alongside any existing one. |
| toast.retype.installer | {names} switched to Installer: no portable build is published, so updates install system-wide and will ask for authorization. |

(`{names}`: up to 3 names joined with ", " and " and ", then "and {n} others".)

## 4. Details pane

| Key | String |
|---|---|
| details.hide | Hide details |
| details.versions.update | {cur} → {new} |
| details.versions.notInstalled | Not installed · latest {new} |
| details.released | released {age} |
| details.checked | Checked {age} |
| details.checked.never | Not checked yet |
| details.checked.stale | Last checked {age} (before Molt was restarted) |
| details.notes.heading | What's new in {v} |
| details.notes.heading.current | Release notes for {v} |
| details.notes.showMore | Show more |
| details.notes.showLess | Show less |
| details.notes.viewOnGithub | View on GitHub |
| details.notes.behind | You're {n} release behind. Show all notes / You're {n} releases behind. Show all notes |
| details.notes.notChecked | Check this app to see its release notes. |
| details.notes.empty | This release has no notes. |
| details.notes.error | Couldn't load the notes. |
| details.notes.retry | Retry |
| details.notes.image | [Image: {alt}] |
| details.download.heading | Download |
| details.download.file | {file} · {size} |
| details.download.unknown | Check this app to see which file it will download. |
| details.download.auto | Picked automatically |
| details.download.pattern | Your choice: {pattern} |
| details.download.close | Several files looked equally right. Check this is the one you want. |
| details.download.change | Change… |
| details.download.verified.digest | Last install verified with GitHub's {algo} digest. |
| details.download.verified.file | Last install verified with the release's {file} file. |
| details.download.unverified | Last install wasn't verified: the release publishes no checksum. |
| details.download.flavour | Matches your installed {flavour} version. |
| details.settings.heading | Settings |
| details.type | Type |
| details.type.portable | Portable |
| details.type.installer | Installer |
| details.type.unavailable | {owner}/{repo} publishes no {type} build for {platform}. |
| details.type.duplicate | You already track {owner}/{repo} as {Type}. |
| details.category | Category |
| details.category.none | No category |
| details.category.new | New category… |
| details.category.create | Create a category… |
| details.folder | Folder |
| details.folder.default | {path} (default) |
| details.folder.change | Change… |
| details.folder.open | Open |
| details.folder.useDefault | Use default |
| details.folder.subfolder | Put it in a subfolder named {repo} (installs to {path}) |
| details.folder.moveHere | Move here |
| details.folder.picker.title | Select the folder for {name} |
| details.beta | Include beta versions |
| details.beta.help | Follow pre-releases as well as stable releases. |
| details.pause | Pause updates |
| details.pause.help | Molt still checks it, but leaves it out of Update {n}. |
| details.skipping | Skipping {v}. |
| details.stopSkipping | Stop skipping |
| details.repo | Repository |
| details.repo.change | Change… |
| details.repo.found | Found {owner}/{repo} · latest {v} |
| details.repo.save | Save |
| details.repo.cancel | Cancel |
| details.advanced | Advanced |
| details.adv.tagPrefix | Release tag prefix |
| details.adv.tagPrefix.placeholder | Any tag |
| details.adv.tagPrefix.help | Only follow releases whose tag starts with this, for projects that publish several products in one repository (for example desktop-v). |
| details.adv.kind | Installer type |
| details.adv.kind.detect | Detect from the file (recommended) |
| details.adv.kind.help | Molt reads the installer's bytes to tell what kind it is. Set this only if detection fails. |
| details.adv.kind.msi / nsis / inno / pkg / deb / rpm | MSI / NSIS / Inno Setup / macOS package (.pkg) / Debian package (.deb) / RPM package (.rpm) |
| details.adv.args | Installer arguments |
| details.adv.args.placeholder | Default silent arguments for {kind} |
| details.adv.args.help | Replaces the silent-install arguments. One argument per line; no quoting needed. |
| details.adv.args.defaults | Defaults: {args} |
| details.adv.detect | Installed name to look for |
| details.adv.detect.help | The name Molt looks for in the list of installed apps, if it differs from the repository name. |
| details.adv.process | Process name |
| details.adv.process.help | The program name Molt checks to see whether the app is running. |
| details.adv.empty | Must contain something other than spaces. |
| details.locked | Some settings are locked while {name} is updating. You can change them when it finishes. |
| details.history | History |
| details.history.empty | Nothing yet. |
| details.history.showAll | Show all in Activity |
| details.stopTracking | Stop tracking {name} |
| details.multi.heading | {n} apps selected |
| details.multi.more | and {n} more |
| details.multi.summary | {u} updates · {f} failed · {w} working · {c} up to date |
| details.multi.moveTo | Move to |
| details.multi.stopTracking | Stop tracking {n} apps |
| details.none.heading | Library |
| details.none.summary | {n} apps · {u} updates · {f} failed |
| details.none.checked | Last checked {age} |
| details.none.hint | Select an app to see its details, release notes and settings. |
| details.saveFailed | Couldn't save {field}: {reason}. |

### 4.1 Download chooser

| Key | String |
|---|---|
| chooser.title | Choose the download |
| chooser.subtitle | {owner}/{repo} · {tag} · {Portable/Installer} on {platform} |
| chooser.loading | Loading the files in {owner}/{repo}'s latest release… |
| chooser.note.patternStale | Your saved choice ({pattern}) matches nothing in this release. The project may have renamed its files. Pick again. |
| chooser.note.noAuto | Nothing in this release is clearly a {platform} {type} build, so Molt won't guess. If one of these is right, pick it. |
| chooser.note.close | Several files look equally right for this computer, so the automatic pick is close to a guess. Check it's the one you want. |
| chooser.tag.auto | Automatic pick |
| chooser.tag.saved | Your choice |
| chooser.why.unknown | Nothing in the name says it's a {platform} {type} build. Choose it only if you know it is. |
| chooser.why.rejected | Looks like a build for another platform, source code or debug files, not {platform}. |
| chooser.why.otherType.portable | A portable build. To use it, change this app's type to Portable. |
| chooser.why.otherType.installer | An installer build. To use it, change this app's type to Installer. |
| chooser.empty | This release has no downloadable files. |
| chooser.pattern.label | Remember as |
| chooser.pattern.empty | Pick a file above, or type a pattern. |
| chooser.pattern.invalid | Not a valid pattern: {error} |
| chooser.pattern.none | Matches no file in this release. |
| chooser.pattern.many | Matches {n} files ({names}). Make it more specific. |
| chooser.pattern.otherType | Matches {file}, which is {a portable / an installer} build. Change the app's type to use it. |
| chooser.pattern.ok | Matches {file}. |
| chooser.pattern.help | The version number is replaced with * so future releases pick the same kind of file. * matches anything; wrap a regular expression in /…/. |
| chooser.auto | Go back to automatic |
| chooser.cancel | Cancel |
| chooser.save | Save |
| chooser.error.rate | GitHub's rate limit is used up. Try again after {time}. |
| chooser.error.retry | Retry |
| chooser.error.close | Close |

## 5. Add sheet

| Key | String |
|---|---|
| add.title | Add apps |
| add.tab.url | From URL |
| add.tab.known | Known apps |
| add.tab.scan | Scan this PC (macOS: Scan this Mac) |
| add.url.label | GitHub repository |
| add.url.placeholder | github.com/owner/repo |
| add.url.help | Paste a link to the project's GitHub page or its releases, or type owner/repo. |
| add.url.unparsed | That doesn't look like a GitHub repository. Paste a link like github.com/owner/repo. |
| add.preview.looking | Looking up {owner}/{repo}… |
| add.preview.header | {owner}/{repo} · latest {v} · released {age} |
| add.preview.prerelease | pre-release |
| add.preview.type | Type |
| add.preview.noBuild | No {type} build for {platform} |
| add.preview.noAuto | No automatic pick |
| add.preview.noAutoNote | Nothing in this release is clearly a {platform} build. You can add it and choose the download yourself. |
| add.preview.installedHere | Installed on this computer ({cur}). Installer keeps it in place. |
| add.preview.onlyPre | {owner}/{repo} has no stable releases yet. |
| add.preview.onlyPre.action | Include beta versions |
| add.preview.noReleases | {owner}/{repo} exists but has no releases, so there's nothing to install. |
| add.preview.missing | Couldn't find {owner}/{repo}. It may have been deleted, renamed or made private. Check the spelling. |
| add.preview.tracked | You already track {owner}/{repo} as {Type}. |
| add.preview.tracked.show | Show it |
| add.preview.network | Couldn't reach GitHub: {reason}. |
| add.preview.network.retry | Try again |
| add.preview.rate | GitHub's rate limit is used up until {time}, so Molt can't preview this. You can still add it; Molt checks it when the limit resets. |
| add.preview.badToken | GitHub rejected your token. Fix it in Settings › GitHub access. |
| add.category | Category |
| add.folder | Folder |
| add.folder.default | {path} (default) |
| add.folder.change | Change… |
| add.folder.useDefault | Use default |
| add.folder.subfolder | Put it in a subfolder named {repo} |
| add.folder.installsTo | Installs to {path} |
| add.folder.missing | Choose where portable apps go. |
| add.folder.choose | Choose folder… |
| add.folder.setRoot | Use this as the folder for all portable apps |
| add.folder.missing.tooltip | Choose a folder first. |
| add.beta | Include beta (pre-release) versions |
| add.cancel | Cancel |
| add.add | Add |
| add.addInstall | Add & install |
| add.addUpdate | Add & update |
| add.known.search | Search known apps |
| add.known.show | Show |
| add.known.show.all | All |
| add.known.show.untracked | Not tracked yet |
| add.known.col.name | Name |
| add.known.col.repo | Repository |
| add.known.col.type | Type |
| add.known.col.installed | Installed |
| add.known.tracked | Tracked |
| add.known.folderLine | Portable apps go in {path} |
| add.known.count | {n} selected |
| add.known.add | Add {n} app / Add {n} apps |
| add.known.empty | No known apps match "{query}". You can add any GitHub project from the From URL tab. |
| add.scan.running | Scanning this PC for apps Molt knows… (macOS: Scanning this Mac for apps Molt knows…) |
| add.scan.result | Found {n} known app installed. {m} isn't tracked yet. / Found {n} known apps installed. {m} aren't tracked yet. |
| add.scan.none | Molt didn't find any apps it knows on this computer. |
| add.scan.browse | Browse known apps |
| add.scan.error | The scan didn't finish: {reason}. |
| add.scan.again | Scan again |
| add.scan.age | Scanned {age}. |
| add.paste.notRepo | To add an app, paste a link to its GitHub page. |
| add.drop.overlay | Drop to add this app |

## 6. Settings

| Key | String |
|---|---|
| settings.title | Settings |
| settings.back | Back to apps |
| settings.section.general | General |
| settings.section.folders | Folders & categories |
| settings.section.github | GitHub access |
| settings.section.updates | Updates |
| settings.section.import | Import |
| settings.section.advanced | Advanced |
| settings.checkOnOpen | Check for updates when Molt opens |
| settings.checkOnOpen.help | Off by default, so Molt stays on-demand. On, opening Molt checks every app. It never updates or installs anything by itself. |
| settings.about.version | Molt Updater {version} |
| settings.about.platform | {os} {arch} |
| settings.about.github | Molt Updater on GitHub |
| settings.about.licence | Licence |
| settings.about.oss | Open-source licences |
| settings.about.copy | Copy version info |
| settings.root.label | Portable apps folder |
| settings.root.unset | Not set |
| settings.root.choose | Choose folder… |
| settings.root.change | Change… |
| settings.root.open | Open |
| settings.root.help | Portable apps go in <folder>\<app> unless their category has its own folder. |
| settings.root.unsetHelp | Choose a folder before adding portable apps without a category. |
| settings.root.picker.title | Select the folder for portable apps |
| settings.cats.label | Categories |
| settings.cats.count | {n} app / {n} apps |
| settings.cats.changeFolder | Change folder… |
| settings.cats.new | New category |
| settings.cats.help | Each category has its own folder: its portable apps go in <category folder>\<app>. Moving an app to another category, or changing a category's folder, moves the app's files too. |
| settings.cats.empty | No categories yet. Categories group apps and give them their own folder. |
| settings.token.label | Token |
| settings.token.placeholder | github_pat_… or ghp_… |
| settings.token.placeholder.saved | Saved — paste a new token to replace it |
| settings.token.save | Save |
| settings.token.remove | Remove |
| settings.token.none | No token. GitHub allows 60 requests an hour per network. |
| settings.token.none.quota | {r} of 60 left this hour. |
| settings.token.checking | Checking the token with GitHub… |
| settings.token.rejected | Token not saved: {reason}. |
| settings.token.rejected.invalid | GitHub says this token is invalid or expired |
| settings.token.saved | Token saved. {r} of {limit} requests left this hour. Resets at {time}. |
| settings.token.unreadable | The saved token couldn't be read on this computer and isn't being used. Paste it again. |
| settings.token.badInUse | GitHub rejected this token (expired or revoked?). Paste a new one or remove it. |
| settings.token.env | Using the GITHUB_TOKEN environment variable. {r} of {limit} left. |
| settings.token.noStore | This computer has no secure credential store to keep a token in. Set the GITHUB_TOKEN environment variable instead. |
| settings.token.help | Optional. Without a token GitHub allows 60 requests an hour per network; with one, 5,000. A fine-grained token with Public repositories (read-only) access and no other permissions is enough. Molt keeps it in {store}, never in its config file. |
| settings.token.store.win / mac / linux | Windows Credential Manager / your macOS Keychain / your system keyring |
| settings.token.create | Create a token on GitHub |
| settings.updates.version | Molt Updater {version} |
| settings.updates.current | Up to date · checked {age} |
| settings.updates.available | Version {v} is available. |
| settings.updates.update | Update |
| settings.updates.download | Download |
| settings.updates.downloading | Downloading {v}… {pct}% |
| settings.updates.restarting | Restarting into {v}… |
| settings.updates.error | Couldn't check: {reason} |
| settings.updates.never | Not checked yet |
| settings.updates.check | Check for Molt updates |
| settings.updates.beta | Update Molt to beta (pre-release) versions |
| settings.updates.beta.help | Off by default: Molt updates itself only to stable releases. This is separate from each app's beta setting. |
| settings.import.text | Bring your apps, categories and folders across from git-updater. Molt only reads git-updater's files; it never changes or moves them. |
| settings.import.found | Found git-updater's settings at {path}. |
| settings.import.notFound | Didn't find git-updater's settings in the usual places. |
| settings.import.run | Import from git-updater… |
| settings.import.choose | Choose a file… |
| settings.import.last | Last imported {date}: {n} apps, {c} categories. |
| settings.adv.files | Files |
| settings.adv.config | Config file |
| settings.adv.configDir | Config folder (backups live here; the last 10 are kept) |
| settings.adv.dataDir | Data folder (downloads and staging) |
| settings.adv.logDir | Log folder |
| settings.adv.override | (set by {VAR}) |
| settings.adv.open | Open |
| settings.adv.copyPath | Copy path |
| settings.adv.openConfig | Open config file |
| settings.adv.openConfig.help | For hand edits. Molt notices changes when you save the file. If the file has a mistake, Molt keeps using the last good version and tells you what's wrong. |
| settings.adv.openLog | Open log folder |
| settings.adv.cli | Molt also has a command-line tool, molt, for checking and updating from scripts. It and this window never update at the same time. |
| settings.saved.root | Portable apps folder set to {path}. |

## 7. Activity

| Key | String |
|---|---|
| activity.title | Activity |
| activity.search | Search activity |
| activity.chip.all | All |
| activity.chip.problems | Problems {n} |
| activity.chip.updates | Updates |
| activity.chip.checks | Checks |
| activity.app.any | Any app |
| activity.app.molt | Molt itself |
| activity.batchFilter | This batch |
| activity.copyAll | Copy all |
| activity.clear | Clear… |
| activity.today / yesterday | Today / Yesterday |
| activity.copy | Copy |
| activity.showApp | Show app |
| activity.newPill | {n} new |
| activity.empty | Nothing has happened yet. Checks, updates and changes will appear here. |
| activity.filterEmpty | No entries match. |
| activity.clearFilters | Clear filters |
| activity.check.batch | Checked {n} apps: {u} updates, {f} failed |
| activity.check.batch.cancelled | Check of {n} apps cancelled after {done} |
| activity.check.update | Update available: {cur} → {new} |
| activity.check.failed | Check failed: {short} |
| activity.update.ok | Updated {cur} → {new} |
| activity.install.ok | Installed {v} |
| activity.update.failed | Update failed: {short} |
| activity.install.failed | Install failed: {short} |
| activity.update.cancelled | Update cancelled |
| activity.batch | {u} updated, {i} installed, {f} failed |
| activity.retype | Switched to {Type} |
| activity.installer.opened | Opened the installer window |
| activity.installer.done | Installer finished: {v} |
| activity.installer.timeout | Installer not finished after 10 minutes |
| activity.moved | Moved to {path} |
| activity.setting.pattern | Will download {pattern} from now on |
| activity.setting.auto | Picks its download automatically again |
| activity.setting.type | Now tracked as {Type} |
| activity.setting.repo | Now follows {owner}/{repo} |
| activity.setting.skip | Skipping {v} |
| activity.setting.pause | Paused updates |
| activity.setting.resume | Resumed updates |
| activity.setting.stop | Stopped tracking |
| activity.undo | Undid: {action} |
| activity.rate | GitHub rate limit reached; checks paused until {time} |
| activity.rate.resumed | Resumed checks |
| activity.token.saved | GitHub token saved |
| activity.token.removed | GitHub token removed |
| activity.token.rejected | GitHub rejected the token |
| activity.self.available | Molt Updater {v} is available |
| activity.self.current | Molt Updater {v} is up to date |
| activity.self.updated | Updated Molt to {v} |
| activity.self.mismatch | Molt didn't start the expected version ({expected}; running {actual}) |
| activity.self.failed | Couldn't update Molt: {reason} |
| activity.import | Imported {n} apps and {c} categories from git-updater |
| activity.config.reloaded | Reloaded config.json |
| activity.config.error | config.json has a mistake: {error} |
| config.problem.invalidOwnerRepo | "owner" and "repo" can't contain "/" or "#". Shown as the {error} of activity.config.error, banner b1 and dialog d8, after the app's position (for example apps[2]). |
| activity.detail.asset | Downloaded {file} ({size}) in {duration}. |
| activity.detail.verify.digest | Verified with GitHub's {algo} digest. |
| activity.detail.verify.file | Verified with the release's {file} file. |
| activity.detail.verify.none | Not verified: the release publishes no checksum. |
| activity.detail.install.portable | Installed to {path}. {n} settings files kept. |
| activity.detail.install.silent | Installed silently with the {kind} installer. |
| activity.detail.install.window | Installed through the installer's own window. |
| activity.detail.rollback | The previous version was restored. |

## 8. First run and import

| Key | String |
|---|---|
| first.step | Step {i} of {n} |
| first.welcome.title | Welcome to Molt Updater |
| first.welcome.body | Molt keeps apps up to date from their GitHub releases. It checks when you ask, shows you what changed, and installs updates safely: if anything goes wrong, the previous version stays. |
| first.welcome.start | Get started |
| first.back / skip / continue | Back / Skip / Continue |
| import.title.first | Import your {n} apps from git-updater? |
| import.title.later | Import from git-updater |
| import.found | Found git-updater's settings at {path}. |
| import.group | {CATEGORY} → {path} · {n} app / {n} apps |
| import.showAll | show all |
| import.root | Portable apps folder: {path} |
| import.versions | Installed versions found for {k} portable apps. |
| import.versions.missing | git-updater's install records weren't found, so portable apps will show their version as Unknown until they're next updated. |
| import.skipped.heading | Won't be imported ({n}) |
| import.skip.category | its category "{category}" isn't defined |
| import.skip.pattern | its download pattern isn't valid ({error}), so Molt will pick the download itself |
| import.skip.ownerRepo | it has no owner or repository |
| import.skip.type | its type isn't portable or installer |
| import.skip.duplicate | it's listed twice |
| import.skip.notAnObject | the entry is empty or isn't an app |
| import.skip.invalidOwnerRepo | its owner or repository name contains "/" or "#" |
| import.skip.fieldType | its "{field}" setting has the wrong kind of value |
| import.skip.installerKind | its installer kind "{kind}" isn't one Molt knows (msi, nsis, inno, pkg, deb, rpm) |
| import.skip.tagPrefix | its tag prefix is empty |
| import.skip.badCategory | category {category}: {detail} |
| import.cleared.heading | Imported without their download pattern ({n}) |
| import.already.heading | Already in Molt ({n}) |
| import.carried | Also brings across: Check for updates when Molt opens ({on/off}). |
| import.info.files | Molt only reads git-updater's files and doesn't move any app. Your apps stay where they are, and Molt manages them in place. |
| import.warn.both | Don't run git-updater and Molt for the same apps. If both update the same folder, the last one to update wins and the other shows the wrong version. Once you've imported, you can uninstall git-updater. |
| import.token | Your GitHub token can't be carried across; you can add it next. |
| import.choose | Choose a different file… |
| import.button | Import {n} app / Import {n} apps |
| import.button.none | Nothing new to import |
| import.badFile | That file isn't a git-updater config: {error} |
| import.unreadable | git-updater's settings couldn't be read: {error}. |
| import.merge.category | {category}: Molt keeps its folder {molt} (git-updater used {gu}). Apps imported into {category} will be looked for in {molt}. |
| import.merge.root | Molt keeps its portable apps folder ({molt}); git-updater's was {gu}. |
| import.result | Imported {n} apps and {c} categories. |
| import.result.skipped | {s} skipped |
| import.result.undo | To undo, select the imported apps and choose Stop tracking. |
| import.result.done | Done |
| first.folder.title | Where should portable apps go? |
| first.folder.body | Molt puts each portable app in its own folder inside this one, for example {example}. You can change this later, and give categories their own folders. |
| first.folder.choose | Choose… |
| first.folder.importLink | Have git-updater settings somewhere else? Import from a file… |
| first.folder.notAbsolute | Enter a full path, starting from a drive or /. |
| first.folder.isFile | That's a file, not a folder. |
| first.token.title | Add a GitHub token? (optional) |
| first.token.body | Without one, GitHub allows 60 requests an hour per network. Checking {n} apps uses about {n}, so you could run out after a couple of checks. With a token, it's 5,000 an hour. |
| first.token.body.short | Without one, GitHub allows 60 requests an hour per network. With a token, it's 5,000 an hour. |
| first.token.gu | git-updater's token can't be imported: it was encrypted in a way only git-updater can read. |
| first.token.env | Molt will use your GITHUB_TOKEN environment variable. You can still save a token here. |
| first.token.save | Save token |

## 9. Dialogs

| Key | String |
|---|---|
| d1.title | Close {name} and update it? |
| d1.body | {name} will be asked to close. Unsaved work in {name} may be lost. |
| d1.cancel / confirm | Cancel / Close and update |
| d2.title | {name} didn't close |
| d2.body | Force-closing it ends it immediately. Unsaved work in {name} will be lost. |
| d2.cancel / confirm | Keep it open / Force-close |
| d2.stillRunning | {name} is still running. Close it yourself, then retry. |
| d2.couldNot | Molt couldn't close {name}. Close it yourself, then retry. |
| d3.title | Quit while {n} update is running? / Quit while {n} updates are running? |
| d3.downloads | {n} download will be cancelled; nothing is installed from it. / {n} downloads will be cancelled; nothing is installed from them. |
| d3.installs | {n} install is in progress and will finish before Molt quits. / {n} installs are in progress and will finish before Molt quits. |
| d3.watching | Molt will stop watching the {name} installer. Check {name} when you next open Molt. |
| d3.cancel | Keep Molt open |
| d3.confirm | Quit when installs finish |
| d3.confirm.noInstalls | Quit |
| d4.title | Remove the saved GitHub token? |
| d4.body | Molt will make requests without it (60 an hour instead of 5,000). To use it again you'll need to paste it again. |
| d4.cancel / confirm | Cancel / Remove |
| d5.title | New category |
| d5.name | Name |
| d5.name.placeholder | Games |
| d5.folder | Folder |
| d5.folder.placeholder | D:\Games |
| d5.folder.choose | Choose… |
| d5.help | Portable apps in this category go in <folder>\<app>. |
| d5.err.name | Give the category a name. |
| d5.err.dup | There is already a {category} category. |
| d5.err.folder | Choose a folder for {name}. |
| d5.err.notAbsolute | Enter a full path, starting from a drive or /. |
| d5.cancel / confirm | Cancel / Create |
| d6.title | Move {n} app to the new folder? / Move {n} apps to the new folder? |
| d6.body | {n} installed portable apps are in {old}. Molt can move them to {new}, or leave them where they are. If you leave them, Molt will look for them in {new}, show them as not installed, and install fresh copies there when you next update. |
| d6.cancel / leave / move | Cancel / Leave them / Move {n} apps |
| d7.title | Keyboard shortcuts |
| d7.close | Close |
| d8.title | Molt couldn't read its settings |
| d8.body | {file} has a mistake: {error}. Molt hasn't changed the file. Fix it and press Try again, or restore the last backup. |
| d8.openFile / openFolder / restore / retry | Open config file / Open config folder / Restore last backup / Try again |
| d9.title | Restart Molt to finish updating? |
| d9.body | Molt needs to restart. {n} update is running. / Molt needs to restart. {n} updates are running. |
| d9.cancel / confirm | Later / Restart when they finish |
| d10.title | Open-source licences |

## 10. Banners

| Key | String | Buttons |
|---|---|---|
| b1 | config.json has a mistake, so Molt is using the last good version: {error} | Open config file |
| b2 | Molt tried to update to {expected} but is running {actual}. | View in Activity · Open log folder |
| b3 | GitHub rejected your token, so Molt stopped checking. Replace or remove it. | Fix token… |
| b3.env | GitHub rejected the token in GITHUB_TOKEN, so Molt stopped checking. | — |
| b4 | GitHub's rate limit is used up. Checks resume at {time} (in {mm:ss}). | Cancel waiting |
| b4.noToken | GitHub's rate limit is used up. Checks resume at {time} (in {mm:ss}). Add a token to raise the limit from 60 to 5,000 an hour. | Add a token… · Cancel waiting |
| b4.throttle | GitHub asked Molt to slow down. Continuing in {s} s. | — |
| b5 | Choose a folder for portable apps. {n} app can't be installed or updated until you do. / … {n} apps can't … | Choose folder… |
| b6 | The molt command is updating apps. Updates here will start when it finishes. | — |
| b7a | Molt Updater {v} is available. | Update (or Download) · What's new |
| b7b | Downloading Molt Updater {v}… {pct}% | — |
| b7c | Restarting into {v}… | — |
| b7d | Couldn't update Molt: {reason}. The current version is untouched. | Try again · View in Activity |
| b7.noApply.tooltip | This copy of Molt can't replace itself. Download the new version from the release page. | |
| b8 | Check all {n} apps for updates now? | Check all |
| b8.import | Check the {n} imported apps now? | Check {n} |
| banner.dismiss | Dismiss | |
| banner.more | +{n} more | |

## 11. Toasts

| Key | String | Buttons |
|---|---|---|
| t.check.done | Checked {n} apps: {u} updates, {f} failed. | View |
| t.check.allGood | Checked {n} apps. Everything is up to date. | — |
| t.check.choose | {names} needs you to choose a download. / {names} need you to choose a download. | View |
| t.check.quotaLow | GitHub has {r} requests left this hour, so some checks will wait until {time}. A token raises the limit. | Add a token… |
| t.update.done | {u} updated, {i} installed, {w} waiting for their installer, {f} failed. | View |
| t.update.nothing | Nothing to update. | — |
| t.update.failed | {name} didn't update: {short}. | Retry · View |
| t.install.failed | {name} didn't install: {short}. | Retry · View |
| t.add.one | Added {name}. | Show |
| t.add.many | Added {n} apps. Checking them now. | — |
| t.import | Imported {n} apps and {c} categories. You can uninstall git-updater now. | — |
| t.open.notFound | Couldn't find {name}'s program to open. Try Open folder. | Open folder |
| t.move.failed | Couldn't move {name} to {path}: is it running? Close it and try again. Nothing was moved. | — |
| t.move.failed.other | Couldn't move {name} to {path}: {reason}. Nothing was moved. | — |
| t.move.inside | Couldn't move {name}: the new folder is inside the old one. | — |
| t.move.note | {name}: {path} already had files, so Molt is using those. The old copy is still in {old}. | Open folder |
| t.undo.unavailable | Couldn't undo: {reason}. Nothing changed. | — |
| t.lock.refused | {name} is updating. You can change this when it finishes. | — |
| t.category.added | Added the {category} category. | — |
| t.saved.root | Portable apps folder set to {path}. Apps already installed stay where they are. | — |
| t.root.lookElsewhere | {n} apps are now looked for in the new folder. | — |

Undo toasts: `dialogs-and-toasts.md` T2 (their strings are part of this file by
reference and follow the same rules).

## 12. Empty states

| Key | Heading | Body | Buttons |
|---|---|---|---|
| empty.noApps | No apps yet | Add an app from its GitHub page, pick from apps Molt knows, or import your list from git-updater. | Add app · Import from git-updater… |
| empty.category | No apps in {category} | Drag apps here, or choose Move to category on an app. | Add app |
| empty.updates | Everything here is up to date. | Last checked {age}. | Check {n} |
| empty.failed | Nothing has failed. | — | — |
| empty.notInstalled | Every app here is installed. | — | — |
| empty.pausedSkipped | No paused or skipped apps. | — | — |
| empty.search | No apps match "{query}". | — | Clear search |
