# Dialogs, banners and toasts

PLAN principle 5: **undo over confirm.** Reversible actions happen at once and offer
Undo. Confirmation dialogs remain only where the action can lose something the user
can't get back. This file lists every remaining dialog (D), the banners (B) and the
toast system (T).

git-updater used `confirm()` for: stop tracking, remove category, force reinstall,
close-and-update, force-close, remove token. The table at the end says where each went.

---

## Dialogs

All dialogs: modal over the main window, centred, width 440, title + body + buttons
right-aligned (on Windows and Linux: primary right; on macOS: primary right and Cancel
to its left, which is the same order). `Esc` = Cancel. Focus starts on the **safe**
button (Cancel) for destructive dialogs, on the primary button otherwise. Focus returns
to the control that opened the dialog. Dialogs never block jobs.

### D1 Close the app and update

Opened by **Close & retry** (`app-running`) or **Close {name} and update** (menu).

```
Close ShareX and update it?
ShareX will be asked to close. Unsaved work in ShareX may be lost.
                                   [Cancel]  [Close and update]
```

- Primary: **Close and update** (danger role). Focus: Cancel.
- On confirm: row → `closing-app`; Molt asks the app to close (Windows: WM_CLOSE;
  macOS/Linux: SIGTERM) and waits up to 10 s.
  - Closed → row → `queued` → update proceeds.
  - Still running → D2.
- Multi-selection: not offered (one app at a time).

### D2 Force-close

```
ShareX didn't close
Force-closing it ends it immediately. Unsaved work in ShareX will be lost.
                                   [Keep it open]  [Force-close]
```

- Primary: **Force-close** (danger). Focus: Keep it open.
- Keep it open → row → `app-running`, toast "ShareX is still running. Close it yourself,
  then retry."
- Force-close → still running after 5 s → same toast with "Molt couldn't close it."
  prefixed; row → `app-running`.

### D3 Quit while jobs are running

Opened by closing the window or Quit when any job is running or queued.

```
Quit while 3 updates are running?
2 downloads will be cancelled; nothing is installed from them.
1 install is in progress and will finish before Molt quits.
                [Keep Molt open]  [Quit when installs finish]
```

- Not shown when only checks are running: stopping a check loses nothing, so Molt just
  quits.
- Body lines adapt to what is running: downloads/queued ("{n} downloads will be
  cancelled; nothing is installed from them."), installs ("{n} installs are in progress
  and will finish before Molt quits."), an installer window being watched ("Molt will
  stop watching the {name} installer. Check {name} when you next open Molt.").
- **Quit when installs finish** (primary): cancels queued jobs, downloads and checks
  immediately; disables the window; shows "Finishing 1 install…" in the status bar;
  quits when done. If installs are not running (only downloads/queued), the button
  reads **Quit**.
- Focus: Keep Molt open.

### D4 Remove the GitHub token

```
Remove the saved GitHub token?
Molt will make requests without it (60 an hour instead of 5,000).
To use it again you'll need to paste it again.
                                        [Cancel]  [Remove]
```

Primary **Remove** (danger). Focus: Cancel.

### D5 New category

Opened from the sidebar, Settings, or "New category…" in a Category dropdown.

```
New category
Name    [ Games                             ]
Folder  [ D:\Games                          ] [Choose…]
Portable apps in this category go in <folder>\<app>.
                                       [Cancel]  [Create]
```

- Name: required; trimmed; case-insensitive unique ("There is already a Games
  category."). Folder: required ("Choose a folder for Games."); absolute path; the field
  accepts typing; **Choose…** opens a folder picker. Errors appear on Create or blur.
- Create: appends to the category list; selects nothing else. If opened from a
  dropdown, the app being edited is assigned to it (moving files if portable). Toast
  "Added the {name} category."
- Focus starts on Name.

### D6 Change the portable apps folder (when apps use it)

Shown only when changing the portable apps folder would change the folder of apps that
are installed in the default place. (If no installed app uses it, the change is
silent.) See `open-questions.md` Q9.

```
Move 4 apps to the new folder?
4 installed portable apps are in C:\PortableApps. Molt can move them to
E:\Portable, or leave them where they are. If you leave them, Molt will
look for them in E:\Portable, show them as not installed, and install
fresh copies there when you next update.
                   [Cancel]  [Leave them]  [Move 4 apps]
```

- **Move {n} apps** (primary): changes the folder and moves the apps (all or nothing,
  like a category folder change); rows → `moving`; undo toast.
- **Leave them**: changes the folder only (git-updater's behaviour).
- Cancel: no change.

### D7 Keyboard shortcuts

`Ctrl+/` (`Cmd+/`), or Help › Keyboard Shortcuts (macOS). A sheet listing the shortcut
map from `interactions.md` §2 for the current OS, grouped (Apps, Navigation, Selection,
Editing). **Close**.

### D8 Config can't be read at launch

Not a dialog over the table but a panel in place of the table (sidebar shows only
Activity; toolbar disabled except Settings).

```
Molt couldn't read its settings
config.json has a mistake: repos[4]: category "Tools" is not defined in "categories".
Molt hasn't changed the file. Fix it and press Try again, or restore the last backup.
[Open config file]  [Open config folder]  [Restore last backup]  [Try again]
```

- **Restore last backup**: see `open-questions.md` Q14 (recommended). It replaces
  `config.json` with the newest backup that parses (the broken file is kept beside it as
  `config.broken-{timestamp}.json`) and reloads.
- **Try again** reloads. The file is also watched; saving a fixed file reloads on its own.

### D9 Molt needs to restart to update itself

Opened by **Update** on the self-update banner when jobs are running.

```
Restart Molt to finish updating?
Molt needs to restart. 2 updates are running.
                [Later]  [Restart when they finish]
```

- Without running jobs, no dialog: the update proceeds and Molt restarts.

### D10 Open-source licences

A sheet with a scrollable plain-text list of third-party licences and **Close**.

---

## Banners

Placement and priority: `main-window.md` §3. Structure: role icon · message · up to
two buttons · optional ✕ (accessible name "Dismiss"). Exact strings in `copy.md`
§Banners.

| ID | Trigger | Message (summary) | Buttons | ✕ |
|---|---|---|---|---|
| B1 | config.json changed on disk and is invalid | "config.json has a mistake, so Molt is using the last good version: {error}" | Open config file | no |
| B2 | After a self-update, the running version isn't the one expected (`last-apply.json`) | "Molt tried to update to {expected} but is running {actual}." | View in Activity · Open log folder | yes |
| B3 | Token rejected (401) during a run | "GitHub rejected your token, so Molt stopped checking. Replace or remove it." | Fix token… | yes (session) |
| B4 | Quota exhausted | "GitHub's rate limit is used up. Checks resume at {time} (in {mm:ss})." + if no token " Add a token to raise the limit from 60 to 5,000 an hour." | Add a token… (if none) · Cancel waiting | after reset |
| B5 | Portable apps folder unset and ≥1 portable app has no category or own folder | "Choose a folder for portable apps. {n} apps can't be installed or updated until you do." | Choose folder… | no |
| B6 | The `molt` command holds the update lock | "The molt command is updating apps. Updates here will start when it finishes." | — | no |
| B7a | Molt update available | "Molt Updater {v} is available." | Update (or Download when this build can't replace itself) · What's new | yes (session) |
| B7b | Downloading | "Downloading Molt Updater {v}… {pct}%" | — | no |
| B7c | Restarting | "Restarting into {v}…" | — | no |
| B7d | Self-update failed | "Couldn't update Molt: {reason}. The current version is untouched." | Try again · View in Activity | yes |
| B8 | First run / after import, apps not checked | "Check all {n} apps for updates now?" | Check all | yes |

git-updater showed "git-updater {v} is up to date." as a banner after every Check all.
Molt puts that in Settings › Updates and Activity instead: banners are only for things
needing action (PLAN §4.4).

---

## Toasts (T)

### T1 Behaviour

- Stack at the **bottom-right of the table region**, above the status bar, newest at
  the bottom. Max 3 visible; a 4th removes the oldest.
- If the stack would cover the focused element, it moves to the top-right of the table
  region until focus moves (WCAG 2.4.11).
- Width 360. Content: role icon, text (up to 3 lines), up to two buttons (**Undo**,
  **View**, **Retry**, **Show**), ✕.
- Lifetime: **info/success 6 s**, **undo toasts 10 s**, **error toasts 10 s**. Timers
  pause while the pointer is over the stack or focus is inside it, and while the window
  is not focused. `F6` cycles focus regions and includes the toast stack (`interactions.md`).
- Announced politely to screen readers (errors: assertively), once.
- Toasts never contain the only copy of information: everything is in the row, details
  pane or Activity too (PLAN §4.4).

### T2 Undo

- **Single-level undo**: the most recent undoable action. **Undo** on its toast, `Ctrl+Z`
  (`Cmd+Z`, Edit › Undo {action} on macOS) — available until another undoable action
  happens, even after the toast has gone. Text fields keep their own `Ctrl+Z` while
  focused. See `open-questions.md` Q13.
- Undo of a file move moves the files back (row → `moving`). If undo can't be done
  (the app is now locked, or the move back fails), an error toast explains and nothing
  changes.
- After undo: toast "Undone." is **not** shown; the result is visible in the row. An
  Activity entry "Undid: {action}" is written.

| Action | Toast | Undo restores |
|---|---|---|
| Stop tracking (1) | "Stopped tracking {name}. Its files are still installed. — Undo" | Entry, position, flags, cached result |
| Stop tracking (n) | "Stopped tracking {n} apps. Their files are still installed. — Undo" | All |
| Move to category (portable) | "Moved {name} to {category}. Its files are now in {path}. — Undo" | Category and files |
| Move to category (installer) | "{name} is now in {category}. — Undo" | Category |
| Move several | "Moved {n} apps to {category}. — Undo" | All |
| Remove from category | "{name} is no longer in a category. Its files are now in {path}. — Undo" | Category and files |
| Change app folder | "Moved {name} to {path}. — Undo" | Folder and files |
| Change category folder | "Moved {n} {category} apps to {path}. — Undo" (0 apps: "{category} now uses {path}. — Undo") | Folder and files |
| Rename category | "Renamed {old} to {new}. — Undo" | Name |
| Remove category | "Removed the {name} category. — Undo" | Category at its position |
| Change type | "{name} is now tracked as {Type}. {consequence}. — Undo" | Type, re-check |
| Change repository | "{name} now follows {owner}/{repo}. — Undo" | Repo, re-check |
| Save download choice | "{name} will download {pattern} from now on. — Undo" | Previous pattern or automatic |
| Go back to automatic | "{name} picks its download automatically again. — Undo" | Previous pattern |
| Skip version | "Skipping {name} {v}. It'll come back when a newer version is out. — Undo" | No skip |
| Pause updates | "Paused updates for {name}. Molt still checks it. — Undo" | Not paused |
| Pause (n) | "Paused updates for {n} apps. — Undo" | |
| Clear activity | "Cleared the activity history. — Undo" | Entries |

Not undoable (and why): updates and installs (use the app's own rollback; Molt keeps no
old copy after a successful swap), token removal (D4 instead), import (see
`first-run-and-import.md` §3), reorder (cheap to redo by hand; `Alt+↑/↓`). Actions with
no toast at all: reorder, beta toggle (the row re-checks visibly), Advanced fields.

### T3 Batch and result toasts

Exact strings in `copy.md` §Toasts. Summary:

| When | Toast | Buttons |
|---|---|---|
| Check of 2+ apps finishes | "Checked {n} apps: {u} updates, {f} failed." (zero parts omitted; all good: "Checked {n} apps. Everything is up to date.") | View |
| Check found retypes / choose-download | Appended as separate sentences: "{a, b} switched to Installer." "{c} needs you to choose a download." | View |
| Update batch finishes | "{u} updated, {i} installed, {w} waiting for their installer, {f} failed." | View |
| Single update finishes | none for success (row shows it); failure: "{name} didn't update: {short reason}." | Retry · View |
| Run stopped by bad token | none (banner B3) | — |
| Add | "Added {name}." / "Added {n} apps. Checking them now." | Show |
| Open app fails | "Couldn't find {name}'s program to open. Try Open folder." | Open folder |
| Paste not a repo | "To add an app, paste a link to its GitHub page." | — |
| Relocation failed | "Couldn't move {name} to {path}: is it running? Close it and try again. Nothing was moved." | — |
| Relocation note | "{name}: {path} already had files, so Molt is using those. The old copy is still in {old}." | Open folder |

---

## Where git-updater's confirmations went

| git-updater `confirm()` | Molt |
|---|---|
| "Stop tracking {repo} ({type})? This does not uninstall it." | No confirm; undo toast |
| "Remove the {name} category?" | No confirm; undo toast (only empty categories can be removed, as before) |
| "Reinstall {repo} even if it's up to date?" | No confirm: **Reinstall {cur}** is an explicit menu item; nothing is lost (the swap is transactional and keeps user files); the download can be cancelled. See `open-questions.md` Q11 |
| "Close {repo} and update it? Unsaved work… may be lost." | D1, kept (real loss) |
| "{repo} did not close. Force-close it? Unsaved work WILL be lost." | D2, kept (real loss) |
| "Remove the saved GitHub token?" | D4, kept (can't be recovered from Molt) |
