# Activity

The persistent history of what Molt did and why. Replaces git-updater's single
overwritten status line (`#msg`, U1) as the place for full errors, and "Open log" as the
place users go to find out what happened. (The technical log file still exists for bug
reports: Settings › Advanced › Open log folder.)

- Opens from the sidebar item **Activity**, the status bar link, `Ctrl+L` (`Cmd+L`),
  toast **View** buttons, a row's **View in Activity**, and the details pane's **Show all
  in Activity**.
- A view in the centre region: the sidebar stays (Activity is shown selected in it), the
  table and details pane are replaced, the toolbar shows the Activity toolbar. Selecting
  any scope in the sidebar returns to the apps view. `Esc` returns too.
- Persisted: the last **500 entries** (PLAN §4.4). Older entries drop off silently.

```
┌───────────────┬──────────────────────────────────────────────────────────────────────┐
│ APPS          │ [⌕ Search activity ] (All)(Problems 2)(Updates)(Checks)  App:[Any ▾]    │
│ ● All apps 23 │                                              [Copy all]  [Clear…]    │
│ CATEGORIES    ├──────────────────────────────────────────────────────────────────────┤
│   …           │ TODAY                                                                │
│               │ 14:02  ✕ rusty-psn   Update failed: download didn't match its checksum ▸│
│               │ 14:01  ✓ ShareX      Updated 16.1.0 → 17.0.0                       ▾│
│               │        Downloaded ShareX-17.0.0-portable.zip (12.4 MB) in 4 s.        │
│               │        Verified with GitHub's SHA-256 digest.                         │
│               │        Installed to C:\PortableApps\ShareX. 3 settings files kept.    │
│               │        [Copy]  [Show app]                                             │
│               │ 14:00  ⟳ Check all   Checked 23 apps: 4 updates, 1 failed          ▸│
│               │ 13:58  ⓘ SWMM        Switched to Installer                         ▸│
│               │ YESTERDAY                                                            │
│ ───────────── │ 09:14  ✓ Molt        Molt Updater 0.4.0 is up to date               │
│ ☰ Activity  ● │ …                                                                    │
└───────────────┴──────────────────────────────────────────────────────────────────────┘
```

---

## 1. Entry model

Every entry has: time, kind, role (success / info / warning / danger), app (or "Molt"
or a batch), one-line summary, and an expandable detail. Batch-related entries share a
**batch id** so a toast's **View** can filter to them.

| Kind | Logged when | Summary (examples; exact strings in `copy.md` §Activity) | Detail includes |
|---|---|---|---|
| Check batch | A Check of 2+ apps finishes or is cancelled | "Checked 23 apps: 4 updates, 1 failed" | Per-app list of only what changed or failed: new updates, failures (reason), retypes. Duration. Quota used. |
| Check (single) | A single-app check finishes **and** its result changed or failed | "Update available: 16.1.0 → 17.0.0" / "Check failed: repository not found" | Release tag, published date, chosen asset, full error. |
| Update / install | Every update or install job ends (success, failure, cancel) | "Updated 16.1.0 → 17.0.0" / "Installed 2.1.0" / "Update failed: {short reason}" / "Update cancelled" | Asset name and size, download time, **verification method** (digest / checksums file / none — warning), install method (portable swap / silent {kind} installer / installer window), folder, files carried over count, full error text, rollback performed (yes/no). |
| Update batch | An Update N / Install N finishes | "4 updated, 1 failed" | Per-app outcome list. |
| Retype | A check switches an app's type | "Switched to Installer" | The consequence sentence (`copy.md` §Retype). |
| Waiting for installer | An installer window opened; later when it finished or timed out | "Opened the installer window" / "Installer finished: 2.1.0" / "Installer not finished after 10 minutes" | Installer file path (kept in Molt's data folder). |
| Moved | Files moved after a category/folder change, or undone | "Moved to D:\Games\SWMM" | From/to paths for each app, notes ("already had files"). |
| Settings changed (app) | Download pattern, type, repository, skip, pause, stop tracking, undo of any of these | "Will download `ShareX-*-portable.zip` from now on" / "Stopped tracking" / "Undid: stop tracking" | Old and new value. |
| Rate limit | Quota exhausted; resumed | "GitHub rate limit reached; checks paused until 14:32" / "Resumed checks" | Remaining/limit, token used yes/no. |
| Token | Token saved, removed, rejected | "GitHub token saved" / "GitHub rejected the token" | — (never the token) |
| Molt self-update | Check result, download, apply, mismatch on start | "Molt Updater 0.4.1 is available" / "Updated Molt to 0.4.1" / "Molt didn't start the expected version" | Versions, channel (stable/beta), error. |
| Import | An import completes | "Imported 23 apps and 3 categories from git-updater" | Source path; skipped entries with reasons. |
| Config | Config reloaded after a hand edit; config error | "Reloaded config.json" / "config.json has a mistake: {error}" | Full validation error. |

Not logged: individual checks whose result is unchanged and successful (they would flood
the 500-entry history; the batch entry counts them), progress ticks, UI navigation.

## 2. List

- Newest first, grouped under day headers: "Today", "Yesterday", then "Mon 8 Dec",
  then "8 Dec 2025" for other years.
- Row: time (`HH:mm`, 24-hour or 12-hour following the OS setting), role icon, app name
  (or "Check all" / "Update 4" / "Molt"), summary (ellipsized), disclosure ▸.
- `Enter`/`Space`/click expands the detail in place (one or many open at once). Detail:
  wrapped text, monospace for paths, file names and error text; buttons **Copy**
  (copies the entry as plain text: time, app key, summary, detail, Molt version) and
  **Show app** (returns to the apps view with that app selected; hidden if no longer
  tracked).
- Virtualized. New entries arrive at the top without moving the user's scroll position
  if they have scrolled down (a "{n} new" pill at the top scrolls back up when pressed).

## 3. Toolbar

| Element | Spec |
|---|---|
| Search | Matches summary, detail and app name. |
| Kind chips | **All** · **Problems {n}** (danger + warning entries) · **Updates** (update/install/batch) · **Checks**. |
| App filter | Dropdown: "Any app", each tracked app, "Molt itself". Set automatically by "Show all in Activity" from the details pane. |
| Batch filter | Not a control: when opened from a toast **View**, a removable filter pill "This batch ×" appears after the chips. |
| Copy all | Copies every entry that passes the filters, as plain text, newest first. |
| Clear… | Removes all entries. Immediate, with undo toast "Cleared the activity history. — Undo" (restorable until the next undoable action). |

The sidebar's Activity badge ("new problems") clears when the Activity view is opened.

## 4. States

| State | Shows |
|---|---|
| Empty (new install) | "Nothing has happened yet. Checks, updates and changes will appear here." |
| Filter empty | "No entries match." + [Clear filters] |
| Entry for an app no longer tracked | Shown normally; app name in muted role; **Show app** hidden. |
| Very long error text | Wraps; detail area scrolls inside the list item after 20 lines. |
