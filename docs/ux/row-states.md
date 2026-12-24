# Row state machine

Every app row in the main table is in exactly one **row state** at a time. This file is
the single source of truth for what each state looks like, what the user can do in it,
and how it changes. The table (`screens/main-window.md`), the details pane
(`screens/details-pane.md`) and the context menu all read from it.

Strings shown here are the canonical text; `copy.md` repeats them under keys with
plural and variable rules. If they ever disagree, `copy.md` wins for wording and this
file wins for behaviour.

Started from `main` @ `f58c3c6`. Reference implementation: git-updater @ `e91c02d`
(`statusView()` and `primaryAction()` in `ui/index.html`).

---

## 1. Concepts used in this file

- **Result state**: what Molt last learned about the app (up to date, update available,
  failed…). Result states survive restarts through the check cache (`check-cache.json`).
- **Working state**: a job is running for the app (checking, downloading…). Working states
  never survive a restart. When a job ends, is cancelled or the app restarts, the row
  returns to a result state.
- **Previous result**: the result state the row was in before the current job started.
  Cancelling a job, or stopping a wait, returns the row to its previous result.
- **Flags** are shown *alongside* a state, not instead of it: `beta`, `paused`, `notice`
  (an unread retype or relocation notice), `stale` (the result comes from the cache and
  has not been confirmed this session). Flags are described in §6.
- **Present**: the app is installed on this computer (from the inventory, or for
  portable apps from Molt's install record). Several states differ only by `present`.
- **Field groups** used in the edit rules:
  - **Install fields**: repository, type, category, folder, download pattern, and the
    Advanced overrides (tag prefix, installer kind, installer arguments, detect name,
    process name). Changing any of these can change what gets installed or where.
  - **Preference fields**: beta, pause, skip, position in the list.
  - **Tracking**: stop tracking.

Colour roles are U2's to define: `muted`, `working`, `success`, `info`, `warning`,
`danger`. Icon names are placeholders for U2's icon set; what matters is that each
**family** has its own shape, so state is never conveyed by colour alone (WCAG 1.4.1).

| Icon family | Shape (for U2) | Used by |
|---|---|---|
| `idle` | hollow circle | not checked, not installed |
| `spinner` | indeterminate spinner (static dotted circle under reduced motion) | loading, checking, verifying, installing, moving, closing app |
| `queued` | clock | queued, waiting for GitHub |
| `progress` | inline determinate bar (replaces the icon) | downloading |
| `hourglass` | hourglass | waiting for installer |
| `check` | check mark | up to date, updated, installed |
| `update` | upward arrow | update available |
| `download` | downward arrow into tray | available to install |
| `pause` | two bars | paused |
| `skip` | arrow jumping a bar | skipped |
| `attention` | triangle with ! | choose a download, app is running, rate limited, installer not finished, finish by hand, type not published |
| `error` | circle with × | failed, bad token, repository not found, no releases |

---

## 2. State catalogue

Columns: **Current** and **Available** are what those table cells show.
`{cur}` is the detected installed version, `{new}` the latest release's version
(normalised tag), `{name}` the app's display name (the repo name, as in git-updater).

### 2.1 Idle and loading

| ID | When | Status text | Icon / role | Current | Available |
|---|---|---|---|---|---|
| `loading` | Launch, no cached result for this app, inventory scan not finished | Loading… | `spinner` / muted | … | — |
| `not-checked` | Present, never checked (no cached result) | Not checked | `idle` / muted | `{cur}` or **Unknown** | — |
| `not-installed` | Not present, never checked | Not installed | `idle` / warning | Not installed | — |

**Unknown** means installed but the version could not be detected (git-updater shows the
same). Its tooltip and the details pane say: "Installed, but Molt couldn't detect which
version."

If an app has a cached result, launch never shows `loading`: it shows the cached result
state with the `stale` flag until the inventory scan confirms the Current version
(principle 2, "show what you know, then refresh").

### 2.2 Working

| ID | When | Status text | Icon / role | Current | Available |
|---|---|---|---|---|---|
| `checking` | A check job is running or waiting for a network slot | Checking… | `spinner` / working | unchanged | unchanged |
| `waiting-github` | A check or update needs the GitHub API and the quota is exhausted, or GitHub asked Molt to slow down | Waiting for GitHub · {mm:ss} | `queued` / warning | unchanged | unchanged |
| `queued` | An update or install job is waiting for a download slot, an install lane, or another Molt process's lock | Queued | `queued` / muted | unchanged | `{new}` |
| `closing-app` | Close app & retry is closing the running app | Closing {name}… | `spinner` / working | unchanged | `{new}` |
| `downloading` | Download in progress | Downloading {pct}% (unknown size: Downloading {MB} MB) | `progress` / working | unchanged | `{new}` |
| `verifying` | Checking the download against its digest or checksums file | Verifying… | `spinner` / working | unchanged | `{new}` |
| `installing` | Extracting and swapping, or a silent installer is running | Installing… | `spinner` / working | unchanged | `{new}` |
| `waiting-installer` | An installer opened in its own window (needs authorization or is not silent-capable); Molt watches for it to finish | Waiting for installer… | `hourglass` / working | unchanged | `{new}` |
| `moving` | The app's folder is being moved after a category or folder change | Moving files… | `spinner` / working | unchanged | unchanged |

`queued` has a detail line in the details pane saying *why* it waits: "Waiting for a
download slot", "Waiting for another installer to finish" (install lane), or "Waiting
for the molt command to finish updating" (cross-process lock held by the CLI).

`waiting-github` shows a live countdown to the quota reset (`mm:ss`, or `h:mm:ss` above
an hour). For a secondary limit ("slow down"), it counts down GitHub's `Retry-After`.

### 2.3 Results

| ID | When | Status text | Icon / role | Current | Available |
|---|---|---|---|---|---|
| `current` | Check found the installed version is the latest | Up to date | `check` / success | `{cur}` | `{new}` |
| `update-available` | Present and the latest release is newer | Update available | `update` / info | `{cur}` | `{new}` |
| `available-to-install` | Not present; the latest release has a download for this computer | Available to install | `download` / info | Not installed | `{new}` |
| `updated` | An update job finished this session | Updated | `check` / success | `{new}` | `{new}` |
| `installed` | An install job (app was not present) finished this session | Installed | `check` / success | `{new}` | `{new}` |
| `skipped` | Present, update available, and `{new}` equals the app's skipped version | Skipped {new} | `skip` / muted | `{cur}` | `{new}` |
| `paused` | The app is paused and the check found an update | Update paused | `pause` / muted | `{cur}` | `{new}` |

`updated` and `installed` last for the session. On the next launch the row shows
`current` from the cache.

A paused app that is up to date shows `current` with the `paused` flag. A paused app
that is not installed shows `available-to-install` or `not-installed` with the flag.

### 2.4 Failures and states needing the user

| ID | When (engine error) | Status text | Icon / role |
|---|---|---|---|
| `failed` | Any failure without a more specific state below: network, TLS, checksum mismatch, corrupt archive, installer exit code, macOS signature rollback, refused `.pkg`-in-dmg, size cap, unidentifiable installer with no window to open | Short reason from `copy.md` §Row failure reasons, e.g. "Download failed" | `error` / danger |
| `app-running` | The app is running, before the download or just before the swap; or Windows reports its files in use | {name} is running | `attention` / warning |
| `choose-download` | No file fits automatically, or the saved pattern matches nothing or several files (`chooseAsset`) | Choose a download | `attention` / warning |
| `rate-limited` | The user cancelled a `waiting-github` wait, or the wait could not be resumed (see §4.6) | Rate limited | `attention` / warning |
| `bad-token` | GitHub rejected the token (401) | GitHub token rejected | `error` / danger |
| `repo-missing` | 404 and the repository does not exist (deleted, renamed or private) | Repository not found | `error` / danger |
| `no-releases` | The repository exists but has no releases (or none with the tag prefix, or only pre-releases while beta is off) | No releases | `error` / danger |
| `type-unavailable` | The release publishes only the other type, and the automatic retype did not apply (for example an update forced with an explicit type) | Only {otherType} builds | `attention` / warning |
| `installer-unfinished` | `waiting-installer` timed out after 10 minutes without a version change | Installer not finished | `attention` / warning |
| `finish-by-hand` | macOS: the disk image needs a licence accepted; Molt opened it and will not accept a licence for the user | Finish in the disk image | `attention` / warning |

Failure rows keep their Current and Available values from before the failure (git-updater
keeps `to` as well). If the failure happened during a check and no version was learned,
Available shows —.

---

## 3. Actions per state

**Primary action** is the one button in the row's Action column; `Ctrl+Enter`
(`Cmd+Return`) runs it on the focused row. The details pane's status block shows the
same primary action plus the **extra actions** listed here.

| State | Primary action (label → effect) | Extra actions in the details pane |
|---|---|---|
| `loading` | *(none; the button cell is empty)* | — |
| `not-checked` | **Check** → check | Update anyway (runs an update, which checks first) |
| `not-installed` | **Install** → install | Check |
| `checking` | **Cancel** → cancel the check | — |
| `waiting-github` | **Cancel** → cancel this job | Add a token… (if none saved) |
| `queued` | **Cancel** → remove from queue | — |
| `closing-app` | *(disabled button: "Closing…")* | — |
| `downloading` | **Cancel** → cancel; staged files are discarded | — |
| `verifying` | **Cancel** → cancel; staged files are discarded | — |
| `installing` | *(disabled button: "Installing…", tooltip: "Installing can't be stopped part-way. It takes a moment.")* | — |
| `waiting-installer` | **Check** → check now (otherwise Molt keeps watching) | Stop waiting |
| `moving` | *(disabled button: "Moving…")* | — |
| `current` | **Check** → check | Reinstall |
| `update-available` | **Update** → update | Skip {new}; Pause updates |
| `available-to-install` | **Install** → install | Check |
| `updated` / `installed` | **Open** → open the app (if Molt can find its program; else **Check**) | Check; Open folder (portable) |
| `skipped` | **Update** → update to {new} anyway | Stop skipping |
| `paused` | **Update** → update anyway | Resume updates |
| `failed` | **Retry** → repeat the job that failed (check or update) | Copy error; View in Activity |
| `app-running` | **Close & retry** → close-app flow (`screens/dialogs-and-toasts.md` §D1) | Retry (if the user closed it themselves) |
| `choose-download` | **Choose…** → open the download chooser | — |
| `rate-limited` | **Retry** → re-queue; waits again if the quota is still empty | Add a token… (if none saved) |
| `bad-token` | **Fix token…** → Settings › GitHub access, token field focused | Retry |
| `repo-missing` | **Change repo…** → details pane, repository field in edit mode | View on GitHub; Stop tracking |
| `no-releases` | **Check** → check again | Turn on beta (if the repo has only pre-releases); Edit tag prefix (if one is set) |
| `type-unavailable` | **Switch to {otherType}** → change type, then check | — |
| `installer-unfinished` | **Check** → check now | Open installer again (re-opens the kept installer file) |
| `finish-by-hand` | **Check** → check now | Open disk image again |

Notes:

- git-updater's rule "not installed → Install, never Update" is kept: whenever `present`
  is false, the label is **Install**, including Retry after a failed install (the
  details pane says "Retry install").
- The primary button is never shown for a hidden column layout; at narrow widths the
  Action column stays and Owner/Released hide first (`window-sizing.md`).
- With 2+ rows selected, row buttons still act on their own row only.

---

## 4. Context menu

### 4.1 Single row

One menu for every state. Items are **shown** or **hidden** by the rules below; items
that exist but cannot run now are **disabled with a reason** in their tooltip (and in
their accessible description). Never hide an item only because the app is busy: hiding
makes things vanish, disabling explains.

| # | Item | Shown when | Disabled when (reason text) | Shortcut |
|---|---|---|---|---|
| 1 | Open {name} | `present` | — (failure to find the program → toast) | — |
| 2 | Open folder | type is portable | folder does not exist yet ("Not installed yet") | — |
| — | *separator* | | | |
| 3 | Check now | always | a check or update job is running for this app ("Already checking" / "Updating") | — |
| 4 | Update to {new} / Install {new} / Install / Retry | not in a working state | — | `Ctrl+Enter` |
| 5 | Cancel | `checking`, `waiting-github`, `queued`, `downloading`, `verifying` | — | — |
| 6 | Close {name} and update | `present` and type supports it (all) | a job is running ("Wait for the current job") | — |
| 7 | Reinstall {cur} | `present` and the latest release is known | a job is running | — |
| — | *separator* | | | |
| 8 | Choose download… / Change download… | always ("Change…" when a pattern is saved) | install fields locked ("{name} is updating") | — |
| 9 | Skip {new} / Stop skipping {v} | an update is known, or a skip is set | — | — |
| 10 | Pause updates / Resume updates | always | — | — |
| — | *separator* | | | |
| 11 | Move to category ▸ (submenu: each category except the current one, then "No category") | at least one category exists | install fields locked ("{name} is updating") | `Ctrl+Shift+M` |
| 12 | Move up / Move down | list is in manual order | first/last in its group ("Already at the top/bottom"); list sorted by a column ("Sort by Manual order to reorder") | `Alt+↑` / `Alt+↓` |
| — | *separator* | | | |
| 13 | View release on GitHub | always | — | — |
| 14 | Show details | always | — | `Enter` |
| — | *separator* | | | |
| 15 | Stop tracking {name} (danger role) | always | `downloading`, `verifying`, `installing`, `waiting-installer`, `moving`, `closing-app` ("Cancel the update first" / "Wait for it to finish") | `Delete` (`Cmd+Backspace`) |

Labels for item 4: present with update → "Update to {new}"; not present with a known
release → "Install {new}"; not present, nothing known → "Install"; failed → "Retry".
Item 4 is hidden in working states (Cancel takes its place).

macOS-specific: shortcuts are shown with ⌘/⌥ glyphs.

### 4.2 Multi-selection (2+ rows)

| Item | Acts on | Disabled when |
|---|---|---|
| Check {n} | all selected | every selected app is busy |
| Update {n} | selected apps in `update-available`, `skipped`, `paused` (explicit selection overrides skip and pause) | n = 0 |
| Install {n} | selected apps not present and not busy | n = 0 |
| Pause updates / Resume updates | all selected (label follows the majority; mixed → "Pause updates") | — |
| Move to category ▸ | all selected | any selected app has locked install fields (reason names the first one) |
| Stop tracking {n} apps | all selected | any selected app is in a state where single-row Stop tracking is disabled |

Counts in labels are computed from the selection at the moment the menu opens.

---

## 5. Edits allowed per state

| State(s) | Install fields | Preference fields | Stop tracking | Notes |
|---|---|---|---|---|
| idle, result and failure states | ✓ | ✓ | ✓ | An install-field or beta change starts a check of this app. |
| `loading` | ✓ | ✓ | ✓ | |
| `checking`, `waiting-github` | ✓ (restarts the check) | ✓ | ✓ (cancels the check) | |
| `queued` | ✓ | ✓ | ✓ (removes from queue) | The job snapshots the config when it starts, so edits made while queued apply to it. |
| `closing-app` | locked | ✓ | locked | |
| `downloading`, `verifying` | locked | ✓ | locked ("Cancel the update first") | Beta/skip/pause apply to the *next* check; the running update finishes. |
| `installing` | locked | ✓ | locked ("Wait for it to finish") | |
| `waiting-installer` | locked | ✓ | locked ("Stop waiting first") | |
| `moving` | locked | ✓ except reorder across groups | locked | |

"Locked" means the control is shown read-only with a lock affordance and the text
"Locked while {name} is updating. You can change this when it finishes." Reordering
within a group is never locked (it changes display order only, P3). Every other app is
unaffected.

Drag-and-drop of a locked row onto a category shows the no-drop cursor and the same
reason as a tooltip at the drop target.

---

## 6. Flags

| Flag | Where shown | Meaning / clears when |
|---|---|---|
| `beta` | "Beta" badge after the name | The app follows pre-releases. Cleared by turning beta off. |
| `paused` | "Paused" badge after the name (except in the `paused` state, where the status says it) | Excluded from **Update N** and **Install N**. Cleared by Resume. |
| `notice` | Info dot after the name, with accessible name "Has a notice" | An unread retype, relocation or verification notice. Clears when the user opens the details pane for this app and the notice has been on screen, or presses Dismiss. |
| `stale` | Status text in muted role with the age in the tooltip: "Last checked 3 h ago" | Result comes from the cache. Clears when this session checks the app. |
| `locked` | Small lock glyph in the Action column next to the disabled button | Install fields are locked (§5). |

---

## 7. Transitions

### 7.1 Launch

| From | Event | To |
|---|---|---|
| *(none)* | Molt starts, cached result exists | cached result state + `stale` |
| *(none)* | Molt starts, no cached result | `loading` |
| `loading` | Inventory done, present | `not-checked` |
| `loading` | Inventory done, not present | `not-installed` |
| cached result + `stale` | Inventory done | same state, Current refreshed; a state whose meaning depends on `present` is recomputed (for example `update-available` → `available-to-install` if the app was uninstalled) |
| any | Check on open is on | `checking` (after the first frame) |

### 7.2 Checking

| From | Event | To |
|---|---|---|
| any non-working state | Check (row, Check all, edit of an install field or beta) | `checking` |
| `checking` | Latest = installed | `current` |
| `checking` | Newer release, present, not paused, not skipped | `update-available` |
| `checking` | Newer release equals skipped version | `skipped` |
| `checking` | Newer release, paused | `paused` |
| `checking` | Not present, download available | `available-to-install` |
| `checking` | Retype applied | the resulting state above + `notice` flag; toast and Activity (see `copy.md` §Retype) |
| `checking` | `chooseAsset` | `choose-download` |
| `checking` | 404, repo missing | `repo-missing` |
| `checking` | 404, no releases | `no-releases` |
| `checking` | Quota exhausted / secondary limit | `waiting-github` |
| `checking` | Token rejected | `bad-token`; every other queued check returns to its previous result (not failed) and the GitHub token banner appears |
| `checking` | Other error | `failed` |
| `checking` | Cancel | previous result |
| `skipped` | A check finds a release newer than the skipped one | `update-available`; the skip is cleared |

### 7.3 Updating and installing

| From | Event | To |
|---|---|---|
| any non-working state | Update / Install / Retry / Reinstall | `queued` |
| `queued` | Slot free; release resolved; app not running | `downloading` |
| `queued` | App is running (pre-download check) | `app-running` |
| `queued` | Release already current and not a reinstall | `current` (no download) |
| `queued` | `chooseAsset` | `choose-download` |
| `queued` | Quota exhausted while resolving the release | `waiting-github` |
| `downloading` | Complete | `verifying` |
| `downloading` | Network error after automatic retries | `failed` ("Download failed") |
| `verifying` | Verified, or no checksum available (warning noted) | `installing` |
| `verifying` | Verified, but Molt can't identify the installer, so its own window opens (no silent install runs, so no `installing`) | `waiting-installer` |
| `verifying` | Mismatch | `failed` ("Download didn't match its checksum") |
| `installing` | Portable: app started during the download (second running check) | `app-running` |
| `installing` | Success, was present | `updated` |
| `installing` | Success, was not present | `installed` |
| `installing` | Silent install refused; the installer needs its own window to ask for authorization | `waiting-installer` |
| `installing` | macOS licence dmg | `finish-by-hand` |
| `installing` | Failure (rolled back) | `failed` |
| `waiting-installer` | Watcher sees the installed version change | `checking` → result |
| `waiting-installer` | 10 minutes pass with no change | `installer-unfinished` |
| `waiting-installer` | Stop waiting | previous result |
| `queued`, `downloading`, `verifying` | Cancel | previous result |
| `app-running` | Close & retry, close succeeded | `closing-app` → `queued` |
| `closing-app` | App still running after graceful close, user declines force-close | `app-running` (toast: "{name} is still running. Close it yourself, then retry.") |

### 7.4 Rate limit

| From | Event | To |
|---|---|---|
| `checking` / `queued` | Quota exhausted | `waiting-github`; every other job that needs the API also moves to `waiting-github` |
| `waiting-github` | Countdown reaches 0 | back to the job it was in (`checking` or `queued`) |
| `waiting-github` | Cancel (row) | previous result |
| `waiting-github` | Cancel all (status bar) | every waiting row → previous result |
| `waiting-github` | Molt is closed during the wait | not persisted; next launch shows the cached result |
| `rate-limited` | Retry | `checking` / `queued` (→ `waiting-github` again if still empty) |

Downloads of release files do not use the API quota, so a `downloading` job continues
through a rate-limit wait.

`rate-limited` appears only when a `waiting-github` job could not be resumed — for example
the reset time passed but GitHub still refuses — so the user always has a visible
"Retry" rather than an endless countdown.

### 7.5 User preferences and organisation

| From | Event | To |
|---|---|---|
| `update-available` | Skip {new} | `skipped` (undo toast) |
| `skipped` | Stop skipping | `update-available` |
| any | Pause updates | same state + `paused` flag; `update-available` → `paused` |
| `paused` | Resume updates | `update-available` |
| any unlocked | Category or folder change on a portable app | `moving` → previous state (success, undo toast) or previous state with the field reverted (failure, error toast) |
| any unlocked installer app | Category change | no state change (installer apps have no folder to move) |
| any | Type changed | `checking` (key changes; the row keeps its position) |
| any allowed | Stop tracking | row removed (undo toast restores it in the same position with its previous result) |
| `choose-download` | Download saved, or Go back to automatic | `checking` |
| `type-unavailable` | Switch to {otherType} | `checking` |
| `repo-missing` | Repository changed | `checking` |

---

## 8. What git-updater did and why this differs

| git-updater | Molt | Why |
|---|---|---|
| Failure text is the whole status ("Failed: no ... — click Choose…") in a 130 px cell | Short status in the row, full reason in the details pane and Activity | U1: truncated reasons |
| Rate limit or bad token marks every remaining app *failed* with the same reason | Remaining jobs wait (rate limit) or return to their previous result (bad token) | §5.3: pause, don't mass-fail |
| "Waiting for installer…" times out into a failure with reason "installer not finished — Retry when done" | Own state `installer-unfinished` with **Check** | The user is not failing anything; they are mid-install |
| Licence dmg is a failure | Own state `finish-by-hand` | Same reason |
| `Verifying SHA-256` | `Verifying…` (method in the details pane) | Releases may carry sha512 or a checksums file |
| Global `busy` disables every row button | Only that app's install fields lock | P3, principle 1 |
