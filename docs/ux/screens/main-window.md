# Main window

The only window Molt has (apart from native file pickers). Settings and Activity open
**inside** it as views; the Add sheet, the download chooser and dialogs open **over** it.
Jobs keep running whatever is open.

Wireframe: [`main-window.svg`](main-window.svg) (low fidelity). ASCII version below.
Window sizing and how the layout adapts: [`../window-sizing.md`](../window-sizing.md).

```
┌──────────────────────────────────────────────────────────────────────────────────────────────┐
│ [⌕ Search apps…      Ctrl+F] (All 23)(Updates 4)(Failed 1)(Not installed 2)  [⟳ Check all]      │
│                                                              [⬆ Update 4]  [Install 2]  [⚙]  │ toolbar
├──────────────────────────────────────────────────────────────────────────────────────────────┤
│ ⚠ GitHub rate limit reached. Checks resume at 14:32.          [Add a token]                  │ banners
├───────────────┬────────────────────────────────────────────────────────┬─────────────────────┤
│ APPS          │ ☐ App            Owner    Current Avail.  Status        │ ShareX            ✕ │
│ ● All apps 23 │ ▾ APPS  4 apps · 1 update                C:\Portable…   │ ShareX/ShareX ↗     │
│ CATEGORIES    │ ☐ ShareX Portable ShareX  16.1.0  17.0.0  ⬆ Update avai…│ Portable · Apps     │
│   Apps   4 ⬆1 │                                  [Update] ⋯             │                     │
│   Games  3    │ ☐ Cartwrite Beta  Playin… 0.9.2   0.9.2   ✓ Up to date  │ ⬆ Update available  │
│   Artcraft 16 │                                  [Check]  ⋯             │ 16.1.0 → 17.0.0     │
│          ⬆3   │ ▾ GAMES  3 apps                          D:\Games       │ [Update] Skip 17.0.0│
│ + New category│ ☐ rusty-psn      Rainbo…  0.6.1   0.7.0   ▰▰▰▱▱ 62%     │                     │
│               │                                  [Cancel] ⋯             │ ── What's new ───── │
│               │ ☐ SWMM Beta      ustruct  Unknown 2.1.0   ⚠ SWMM is run…│ • Added …           │
│               │                                  [Close & retry] ⋯      │ ── Download ─────── │
│               │ ▾ ARTCRAFT  16 apps · 3 updates          C:\Art         │ ShareX-17.0.0-po…zip│
│               │ ☐ photocraft Beta storyt… 1.4.0   1.5.0   ◌ Checking…   │ Automatic [Change…] │
│───────────────│   … virtualized …                                       │ ── Settings ─────── │
│ ☰ Activity ⚠2 │                                                         │ …                   │
│ [+ Add app]   │                                                         │                     │
├───────────────┴────────────────────────────────────────────────────────┴─────────────────────┤
│ Updating · 2 running · 1 queued  [Cancel all]   GitHub: 4,812 of 5,000 left   Checked 2 min ago│ status bar
└──────────────────────────────────────────────────────────────────────────────────────────────┘
```
(The Action and Released columns are drawn this way only for space; in the build Action is the
row's last column on the same line, and Released sits between Available and Status.)

Regions, top to bottom: **toolbar**, **banner area** (zero or more banners), then three
columns (**sidebar**, **table**, **details pane**), then the **status bar**. Toasts float
above the status bar at the bottom-right of the table region (`dialogs-and-toasts.md`).

---

## 1. Scope, filters and batch targets (read this first)

The table shows the apps that pass three filters, applied in this order:

1. **Scope**: the sidebar selection: *All apps*, one category, or *No category*.
2. **Status filter**: one toolbar chip: All, Updates, Failed, Not installed, Paused &
   skipped. (PLAN §4.2 called these *smart views* and put them in both the sidebar and
   the toolbar. Molt has them once, in the toolbar, so they combine with a category:
   "Updates in Games". See README §Changes.)
3. **Search**: text in the search field.

The result is the **visible set**. Batch buttons act on the visible set, or on the
selection when 2+ rows are selected:

| Button | Acts on (no multi-selection) | Acts on (2+ selected) | Label |
|---|---|---|---|
| Check | every visible app not already busy | selected apps not busy | "Check all" when no filter is active (scope = All apps, chip = All, search empty); otherwise "Check {n}"; with a selection "Check {n} selected" |
| Update | visible apps in `update-available` (paused and skipped excluded) | selected apps in `update-available`, `paused`, `skipped` | "Update {n}"; with a selection "Update {n} selected" |
| Install | visible apps not present, not paused, not busy | selected apps not present and not busy | "Install {n}"; with a selection "Install {n} selected" |

The count in every label is live. A button whose count is 0 is **disabled** (Check, Update)
or **hidden** (Install). Each button's tooltip spells out the target, for example
"Updates the 4 apps with an update in Games. Paused and skipped apps are left out."

This fixes U8: Update never installs something that isn't installed.

---

## 2. Toolbar

Height 48. Left to right:

| # | Element | Spec |
|---|---|---|
| T1 | Sidebar toggle `[≡]` | Icon button, accessible name "Show sidebar"/"Hide sidebar". Only shown when the window is narrow enough that the sidebar is hidden or overlaid (`window-sizing.md`). |
| T2 | Search field | Placeholder "Search apps". Shortcut hint "Ctrl+F" (macOS "⌘F") shown inside the field at the right while it is empty and unfocused. Matches, case-insensitively, against name, owner, `owner/repo`, category name. Filters as you type (no debounce needed below 1,000 rows; 150 ms debounce above). Clear button (×) when non-empty. `Esc` clears; a second `Esc` returns focus to the table. Width: flexible, 180–320. |
| T3 | Status filter chips | Single-select toggle group, accessible name "Show". Chips: **All {n}**, **Updates {n}**, **Failed {n}**, **Not installed {n}**, **Paused & skipped {n}**. Counts are within the current scope, ignoring search. The Failed chip counts every state in `row-states.md` §2.4. A chip with count 0 stays visible and selectable (shows the empty state) except *Paused & skipped*, which is hidden at 0 unless selected. Below the width threshold the chips collapse to a dropdown "Show: Updates (4) ▾" (`window-sizing.md`). |
| — | flexible space | |
| T4 | Check button | Secondary button, icon `refresh`, label per §1. Shortcut `Ctrl+R` / `F5` (`Cmd+R`). Also checks Molt's own release (as git-updater's Check all did) when the label is "Check all". |
| T5 | Update button | **Primary** (accent) button, icon `update`, label per §1. Shortcut `Ctrl+U` (`Cmd+U`). Disabled at 0 with label "Update" and tooltip "No updates to install. Check for updates first." |
| T6 | Install button | Secondary button, label per §1. Hidden when its count is 0. No shortcut (rare, deliberate). |
| T7 | Settings | Icon button `⚙`, accessible name "Settings". Shortcut `Ctrl+,` (`Cmd+,`). |

Batch buttons stay enabled while other jobs run (never block). Pressing Check while some
visible apps are already checking checks the rest; apps already busy are skipped and
the tooltip says so.

---

## 3. Banner area

Zero to two banners stacked between the toolbar and the columns, full window width.
Each banner: role icon, one-sentence message, up to two action buttons, optional
dismiss ✕. If more than two are active, the second shows "+{n} more" which expands
the stack. Order by priority:

| Priority | Banner | Role | Dismissable | Clears when |
|---|---|---|---|---|
| 1 | Config error (Molt is using the last good config) | danger | no | config fixed or reloaded |
| 2 | Self-update result mismatch ("Updated to X but running Y") | danger | yes | dismissed |
| 3 | GitHub token rejected | danger | yes (for the session) | token replaced/removed |
| 4 | GitHub rate limit reached | warning | no while waiting; yes after | quota resets |
| 5 | Portable apps folder not set (only if at least one portable app needs it) | warning | no | folder set |
| 6 | Another Molt process is updating (CLI holds the lock) | info | no | lock released |
| 7 | Molt update available / downloading / restarting / failed | accent | yes for the session (not while downloading) | applied or dismissed |
| 8 | First run: "Check all {n} apps now?" | info | yes | Check or dismiss |

Exact copy and actions: `copy.md` §Banners. Banners never animate under reduced motion.
A banner appearing is announced politely to screen readers once.

---

## 4. Sidebar

Width 200 (resizable 160–320 by dragging its edge; persisted in window state).
A vertical list with two groups and two footer items.

```
APPS
● All apps          23
CATEGORIES
  Apps          4  ⬆1
  Games         3
  Artcraft     16  ⬆3
  No category   2
  + New category
──────────────────────
☰ Activity       ⚠ 2
[ + Add app ]
```

| # | Element | Spec |
|---|---|---|
| S1 | "APPS" heading | Group label (not focusable). |
| S2 | All apps | Scope item. Count = total tracked apps. `Ctrl+0` (`Cmd+0`). |
| S3 | "CATEGORIES" heading | Shown when at least one category exists. |
| S4 | Category item | Name (ellipsized), app count, and an update badge when > 0: upward-arrow icon + number, accessible text "{n} updates". Tooltip: "{name} · {folder}". Order = config order. `Ctrl+1…9` (`Cmd+1…9`) selects the first nine. |
| S5 | No category | Scope item for apps without a category. Shown when categories exist **and** (at least one app has no category **or** a drag is in progress). Its folder is the portable apps folder. Dropping apps here removes them from their category. |
| S6 | + New category | Text button. Opens the New category dialog (`dialogs-and-toasts.md` §D5). Shown even when no categories exist (then directly under APPS). |
| S7 | Activity | Switches the centre region to the Activity view (`activity.md`). Badge: warning icon + count of failures since the user last opened Activity; accessible text "{n} new problems". `Ctrl+L` (`Cmd+L`). |
| S8 | + Add app | Button (secondary style; the toolbar holds the primary). Opens the Add sheet. `Ctrl+N` (`Cmd+N`). |

**Category item context menu** (right-click, `Shift+F10`, or the ⋯ button that appears on
hover/focus):

| Item | Effect |
|---|---|
| Rename… | Inline edit of the name (`F2` also starts it). `Enter` commits, `Esc` cancels. Validation: not empty; not a case-insensitive duplicate ("There is already a Games category."). No files move. |
| Change folder… | Native folder picker opening at the current folder. On confirm: every portable app in the category moves (all or nothing); apps go to `moving`; result toast with Undo. Disabled if any portable app in the category has locked install fields ("Wait for {name} to finish updating"). |
| Open folder | Opens the category folder in the file manager. |
| Move up / Move down | Reorders categories (`Alt+↑/↓` on the focused item). |
| Check {n} / Update {n} | Same as the toolbar buttons scoped to this category. |
| Remove category | Only when it has no apps: removes immediately, toast "Removed the Games category. — Undo". With apps: disabled, reason "Move its {n} apps to another category first." (parity with git-updater). |

**Drag and drop** onto the sidebar: dropping rows on a category or *No category* moves
them (see `interactions.md` §4). Categories can be dragged to reorder.

**Selection**: exactly one scope item is selected at a time. Changing scope keeps the
status filter and the search text, and keeps the row selection only for rows still
visible.

---

## 5. Table

A virtualized list with table semantics (`accessibility.md`). Must stay smooth at 500
rows with 10 Hz progress on several rows (O2 spike target).

### 5.1 Columns

| # | Column | Width | Content | Sort |
|---|---|---|---|---|
| C1 | Select | 32 fixed | Checkbox mirroring row selection (`interactions.md` §1). Header checkbox: select all visible / none; mixed state when partial. | — |
| C2 | App | flexible, min 160 | Name (the repo name, as in git-updater; ellipsized at the end), then badges: type ("Portable"/"Installer", muted pill), "Beta", "Paused", notice dot. Two rows tracking the same repo both ways are told apart by the type badge. Tooltip: "{owner}/{repo} · {folder or "Installer"}". | Name A→Z |
| C3 | Owner | 120 | GitHub owner, muted, ellipsized. | Owner A→Z |
| C4 | Current | 96 | Per `row-states.md` §2. Tabular numerals. Ellipsize long tags in the middle (`2025.1.…-beta.3`), full value in tooltip. | — |
| C5 | Available | 96 | Same rules. Info role when newer than Current. | — |
| C6 | Released | 96 | Date of the latest release: "3 days ago", "12 Nov", "12 Nov 2024" (other year). Tooltip: full date and time. — when unknown. | Newest first |
| C7 | Status | 168 | Icon + status text, or a determinate bar + "62%" while downloading. Text ellipsized; tooltip has the full text. | By state family: needs attention, updates, working, up to date, idle |
| C8 | Action | 124 fixed | Primary row button (`row-states.md` §3) + ⋯ menu button (accessible name "More actions for {name}"). Right-aligned. | — |

Header: column labels as buttons when sortable. Default sort: **Manual order** (config
order). Clicking a sortable header sorts by it; clicking again reverses; a third click
returns to Manual order. The current sort is shown as ▴/▾ on the header and announced.
Sort persists in window state. Column widths C3–C7 are resizable by dragging header
edges and persist.

### 5.2 Group headers

When scope is *All apps* and at least one category exists, rows are grouped under a
header per category, in category order, with *No category* first (as git-updater).
Empty groups are not shown. Group header row:

```
▾ GAMES   3 apps · 1 update                                          D:\Games
```

- Chevron + name (uppercase label style) + "{n} apps" + " · {u} updates" when u > 0 +
  the folder right-aligned, ellipsized at the start (`…\Games`), full path in tooltip.
- Click or `←`/`→` on the focused header collapses/expands. Collapsed state is a view
  preference kept in window state, not config (parity).
- Sorting by a column sorts **within** each group. Groups stay in category order.
- In a category scope or *No category* scope, there are no group headers.
- Headers are not selectable rows; `Ctrl+A` skips them.

### 5.3 Row

Height 40. Hover: subtle background (muted role). Selected: selection background
(accent role, low emphasis) plus the checkbox ticked. Focused: 2 px focus ring inside the
row bounds (`accessibility.md`).

The row updates **in place** when its state changes; never rebuild the list (P5). An
open context menu stays open while its row changes; its items re-evaluate.

During `downloading` the Status cell shows a determinate bar (min 64 wide) followed by
"{pct}%". When the total size is unknown the bar is indeterminate and the text is
"{MB} MB". Progress coalescing: `interactions.md` §8.

### 5.4 Table states

| State | What shows |
|---|---|
| **No apps tracked** (first run skipped, or everything removed) | Centred empty state: heading "No apps yet", body "Add an app from its GitHub page, pick from apps Molt knows, or import your list from git-updater.", buttons [Add app] (primary) and [Import from git-updater…] (secondary, always shown; it opens the import wizard, which finds the config or lets the user pick it). The toolbar's Check/Update are disabled; chips hidden. |
| **Scope empty** (a category with no apps) | "No apps in {category}." + "Drag apps here, or choose Move to category on an app." + [Add app] which preselects this category in the Add sheet. |
| **Filter empty** (chip/search excludes everything) | Per chip: Updates → "Everything here is up to date." (+ "Last checked {age}." + [Check {n}]); Failed → "Nothing has failed."; Not installed → "Every app here is installed."; Paused & skipped → "No paused or skipped apps."; Search → "No apps match "{query}"." + [Clear search]. |
| **Loading** (launch, inventory running, no cache at all) | Rows render immediately from config in `loading` state. No spinner overlay. |
| **Config could not be read at launch** | The table region is replaced by the config error panel: `dialogs-and-toasts.md` §D8. |
| **Many apps** (100+) | Virtualized; group headers keep the list scannable; search and chips are the way to narrow. Header row is sticky; group header of the current group is sticky under it. |
| **Long names** | Name ellipsized at the end; owner ellipsized; badges never wrap and are dropped right-to-left when the cell is too narrow (notice dot last to go). Full name always in the tooltip and details pane. |

---

## 6. Details pane

Docked on the right, width 340 (resizable 280–520, persisted). Full spec in
[`details-pane.md`](details-pane.md). Shows the selected app, a multi-selection summary,
or the library summary when nothing is selected. Collapsible with its ✕ button or
`Ctrl+I` (`Cmd+I`); when collapsed, selecting a row does not reopen it, `Enter` does.

---

## 7. Status bar

Height 28. Three zones; always visible (`accessibility.md`: it is a `status` landmark).

| Zone | Content | Interactions |
|---|---|---|
| Left: jobs | Idle: nothing. Checking: "Checking {done} of {n}". Updating: "Updating · {r} running · {q} queued". Both: "Checking {done} of {n} · Updating {r} running · {q} queued". Rate limit: "Waiting for GitHub · resumes in {mm:ss}". CLI lock: "Waiting for the molt command to finish". | [Cancel all] link-button while any cancellable job exists: cancels queued and downloading jobs and rate-limit waits; installs finish. Clicking the jobs text opens the **jobs popover**: a list of running and queued jobs (app name, phase, progress) with a Cancel button per cancellable job; `Esc` closes it. Keyboard: the jobs text is a button. |
| Centre: quota | "GitHub: {remaining} of {limit} left" (thousands separators). With no token: "GitHub: {remaining} of 60 left · Add token". Unknown: "GitHub: not checked yet". Warning role when remaining < 10% of limit or < the number of tracked apps; danger role at 0 with "· resets {time}". | Click → Settings › GitHub access. Tooltip: "Resets at {time}. With a token the limit is 5,000 an hour." |
| Right: freshness + activity | "Checked {age}" (age of the oldest check in the last Check all; updates every minute) or "Not checked yet". Then "Activity" link with the problems badge. | "Checked" has a tooltip with the exact time. "Activity" opens the Activity view. |

---

## 8. Menu bar (macOS only)

macOS shows a global menu bar; Windows and Linux have none (git-updater hid it too).
Every item mirrors a control that exists in the window.

| Menu | Items |
|---|---|
| Molt Updater | About Molt Updater · Check for Molt Updates… · *sep* · Settings… ⌘, · *sep* · Hide ⌘H · Hide Others ⌥⌘H · Show All · *sep* · Quit Molt Updater ⌘Q |
| File | Add App… ⌘N · Import from git-updater… · *sep* · Close Window ⌘W |
| Edit | Undo {action} ⌘Z · *sep* · Cut ⌘X · Copy ⌘C · Paste ⌘V · Select All ⌘A · *sep* · Find ⌘F |
| View | Show/Hide Sidebar ⌃⌘S · Show/Hide Details ⌘I · *sep* · All Apps ⌘0 · {categories} ⌘1…9 · *sep* · Activity ⌘L · *sep* · Sort By ▸ (Manual Order, Name, Owner, Status, Release Date) |
| Apps | Check All / Check {n} ⌘R · Update {n} ⌘U · Install {n} · *sep* · Show Details ↩ · Open App · Open Folder · *sep* · Skip Version · Pause Updates · Move to Category ▸ ⇧⌘M · Move Up ⌥↑ · Move Down ⌥↓ · *sep* · Stop Tracking ⌘⌫ |
| Window | Minimize ⌘M · Zoom · Bring All to Front |
| Help | Keyboard Shortcuts ⌘/ · Molt Updater on GitHub · Open Log Folder |

Apps-menu items act on the selection and follow the same enable rules as the context
menu (`row-states.md` §4).

---

## 9. Window lifecycle

- **Open**: restore size, position, sidebar width, details width/visibility, collapsed
  groups, sort and column widths from window state. If the saved position is off-screen,
  centre on the primary display. First run: 1200 × 760, centred.
- **Close / Quit** while jobs run: dialog §D3 in `dialogs-and-toasts.md`. Molt has no
  background mode, so closing the window quits on every OS.
- **Single instance**: launching Molt again focuses the existing window.
