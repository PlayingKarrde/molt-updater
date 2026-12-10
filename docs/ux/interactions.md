# Interaction rules

Cross-cutting behaviour that every screen follows. Screen files say *what* is on screen;
this file says how input, focus, selection, jobs and progress behave.

---

## 1. Selection model

One model: **row selection**. The checkbox column is a visible, clickable mirror of it,
not a second "checked" state (git-updater had checkboxes separate from anything else;
Molt has one selection that drives both the details pane and batch actions).

| Input | Effect |
|---|---|
| Click a row (not on a control) | Select only that row; focus it; anchor = it. |
| Double-click a row | As click, then open the details pane if it is hidden or in overlay mode, and move focus into it (never runs an action). |
| `Ctrl`+click (`Cmd`+click) | Toggle that row in the selection; focus it; anchor = it. |
| `Shift`+click | Select the range from anchor to it (within visible rows, across group headers; headers themselves are not selected). |
| Click a row's checkbox | Same as `Ctrl`+click (toggle without clearing others). |
| Header checkbox | Unchecked/mixed → select all visible rows; checked → clear selection. |
| `↑`/`↓` | 0–1 selected: move focus and select only the focused row (selection follows focus). 2+ selected: move focus only (see below). |
| `Shift+↑`/`Shift+↓` | Extend the range from the anchor. |
| `Space` | Toggle the focused row in the selection. |
| `Home`/`End` | First/last visible row (selects it). `Shift` extends. |
| `PageUp`/`PageDown` | Move one page. `Shift` extends. |
| `Ctrl+A` (`Cmd+A`) | Select all visible rows. |
| `Esc` (focus in the table, 2+ selected) | Reduce selection to the focused row. |
| Clicking empty space below the last row | Clear the selection. |
| Type-ahead | Typing letters (focus in the table, no modifier) moves focus to the next row whose name starts with the typed prefix (prefix resets after 1 s). |

**Sparse keyboard selection.** Many list views use `Ctrl+↑/↓` to move focus without
selecting; Molt doesn't, because `Ctrl`+arrows belong to Mission Control on macOS and
`Alt`/`Option`+arrows are reorder. Instead: **while 2+ rows are selected, plain `↑`/`↓`
move focus only** and leave the selection alone; `Space` toggles the focused row; `Esc`
collapses the selection to the focused row, after which arrows select again. To start a
sparse selection from one row, press `Space` on a second row reached with
`Shift+↓`/`Shift+↑`, or use `Space` after `Ctrl+A`.

**What the selection drives**

- 0 selected: details pane shows the scope summary; batch buttons act on the visible set.
- 1 selected: details pane shows that app; batch buttons act on the visible set (a
  single selection does **not** narrow batch actions, so clicking a row to read its notes
  never changes what "Update 4" does).
- 2+ selected: details pane shows the multi-selection summary; batch buttons act on the
  selection and say "selected".

**Selection persistence**: selection is by app key. It survives sorting, filtering (rows
that leave the visible set are deselected), state changes and key changes (type/repo
edits). Removing an app removes it from the selection; focus moves to the next row (or
the previous if it was last).

## 2. Keyboard map

Every action reachable by mouse is reachable by keyboard. Shortcuts that would fire while
typing in a text field are suppressed there unless listed as "global".

| Action | Windows / Linux | macOS | Scope |
|---|---|---|---|
| Search apps (focus the search field, select its text) | `Ctrl+F` | `Cmd+F` | global |
| Add apps | `Ctrl+N` | `Cmd+N` | global |
| Check (visible set / selection) | `Ctrl+R`, `F5` | `Cmd+R` | global |
| Update {n} | `Ctrl+U` | `Cmd+U` | global |
| Install {n} | — | — | toolbar button only |
| Settings | `Ctrl+,` | `Cmd+,` | global |
| Activity | `Ctrl+L` | `Cmd+L` | global |
| All apps | `Ctrl+0` | `Cmd+0` | global |
| Category 1–9 (sidebar order) | `Ctrl+1` … `Ctrl+9` | `Cmd+1` … `Cmd+9` | global |
| Show/hide details pane | `Ctrl+I` | `Cmd+I` | global |
| Show/hide sidebar | `Ctrl+Shift+B` | `Ctrl+Cmd+S` | global |
| Keyboard shortcuts | `Ctrl+/` | `Cmd+/` | global |
| Undo last action | `Ctrl+Z` | `Cmd+Z` | global (text fields: text undo) |
| Paste a GitHub link to add it | `Ctrl+V` | `Cmd+V` | outside text fields |
| Move focus between regions (sidebar → table → details → toasts → toolbar) | `F6` / `Shift+F6` | `F6` / `Shift+F6` (also `Ctrl+F6`) | global |
| Open details / move focus into the details pane | `Enter` | `Return` | table |
| Run the focused row's primary action | `Ctrl+Enter` | `Cmd+Return` | table |
| Context menu | `Shift+F10`, `Menu` key | `Shift+F10`, `Ctrl+Return` | table, sidebar |
| Select / extend / toggle | see §1 | see §1 | table |
| Stop tracking (undoable) | `Delete` | `Cmd+Backspace`, `Delete` (fn+Backspace) | table |
| Move up / down in manual order | `Alt+↑` / `Alt+↓` | `Option+↑` / `Option+↓` | table, sidebar categories |
| Move to category… (opens the category menu at the row) | `Ctrl+Shift+M` | `Cmd+Shift+M` | table |
| Collapse / expand a group header | `←` / `→` on the header | same | table |
| Rename category | `F2` | `F2`, or `Return` on the focused sidebar category | sidebar |
| Close sheet / dialog / menu / overlay pane; clear search; leave Settings/Activity | `Esc` | `Esc`, `Cmd+.` | see §5.4 |
| Switch tabs in the Add sheet | `Ctrl+Tab` / `Ctrl+Shift+Tab` | same, and `Cmd+Shift+]` / `[` | sheet |
| Quit | `Alt+F4` (Windows), `Ctrl+Q` (Linux) | `Cmd+Q` | global |
| Close window (= quit) | `Ctrl+W` (Linux), `Alt+F4` | `Cmd+W` | global |

**Conflict check** (why these keys):

- `Ctrl+Shift+U` was avoided: it starts Unicode input in GTK/IBus on Linux. Install N
  has no shortcut.
- `Ctrl+B` was avoided for the sidebar: some Linux IMEs and screen readers use it;
  `Ctrl+Shift+B` is free in NVDA, Narrator and Orca defaults. macOS uses the system
  standard `Ctrl+Cmd+S`.
- `Ctrl+.` (cancel) was avoided: IBus uses it for emoji on some distributions. Cancel is
  on the row button, the context menu and the jobs popover.
- `Alt+↑/↓` has no NVDA/Narrator/Orca default binding in browse-less applications;
  `Option+↑/↓` doesn't collide with VoiceOver (which uses `Ctrl+Option`).
- `Ctrl+L` / `Cmd+L` have no system meaning outside browsers.
- `Cmd+H`, `Cmd+M`, `Cmd+Q`, `Cmd+W`, `Cmd+,` follow macOS conventions; `Cmd+I` matches
  Finder's Get Info.
- `F6` region cycling is the Windows and GTK convention.
- No single-letter shortcuts (WCAG 2.1.4), except type-ahead, which only moves focus.

Shortcut hints appear in tooltips ("Check all (Ctrl+R)"), menus, and the shortcuts sheet,
always with the current OS's notation (⌘ ⌥ ⇧ ⌃ on macOS).

## 3. Locking while jobs run

PLAN §5.3, principle 1. Exact field rules: `row-states.md` §5. Summary for builders:

- **Nothing is global.** No control anywhere is disabled because *some* job is running.
  The only locks are per app, on that app's install fields, from the start of its
  download until the job ends (and during `moving` and `closing-app`).
- A locked control is visible, read-only, with a lock glyph and a reason. Never hidden.
- Category-wide operations (change a category's folder, remove a category) are refused
  only if one of *that category's* apps is locked, naming it.
- Reordering is never locked.
- Edits to install fields while an app is `checking` restart its check; while `queued`,
  they apply to the job when it starts.
- Stop tracking a busy app: allowed while `checking`/`waiting-github`/`queued` (cancels
  the job, undo restores the app but not the job); refused while downloading or later.

## 4. Drag and drop

| Drag | Drop target | Result | Keyboard / menu equivalent |
|---|---|---|---|
| Row(s) | Between rows in the same group (manual order only) | Reorder. Insertion line shown between rows (2 px, accent role). | `Alt+↑/↓` (`Option+↑/↓`); context menu Move up / Move down |
| Row(s) | A sidebar category | Move to that category (files move for portable apps). Target highlights. | `Ctrl+Shift+M` (`Cmd+Shift+M`); context menu Move to category ▸ |
| Row(s) | Sidebar *No category* | Remove from category | same menu, "No category" |
| Row(s) | Another group in the table | Not a drop target (moving between categories is done on the sidebar, so a slightly-off reorder never moves files). No-drop cursor. | — |
| Sidebar category | Between categories | Reorder categories | `Alt+↑/↓` on the sidebar item; Settings list |
| URL from a browser | Anywhere in the window | Add sheet with the URL (`add-sheet.md` §5) | Paste |

Rules:

- Dragging starts after 4 px of movement with the primary button held on a row (not on
  its buttons or checkbox). Dragging a selected row drags the whole selection; dragging
  an unselected row drags only it (and selects it).
- Drag preview: "{name}" or "{n} apps".
- Rows with locked install fields can still be reordered, but dropping them on a
  category is refused: the target shows no-drop and a tooltip "{name} is updating".
- Reordering across a multi-selection keeps the selected rows' relative order and
  places them as a block.
- When the table is sorted by a column, row drag-to-reorder is disabled (drop on the
  sidebar still works) and a tooltip on drag start says "Sort by Manual order to
  reorder."
- `Esc` during a drag cancels it.
- Auto-scroll when dragging within 32 px of the table's top/bottom edge.
- WCAG 2.5.7: every drag has the single-pointer alternatives listed above (context menu
  items are clickable).
- Reorder saves immediately (no toast; Activity does not log reorders).

## 5. Focus management

### 5.1 Regions and order

Tab order within the apps view: toolbar (search → chips → Check → Update → Install →
Settings) → banner buttons → sidebar (one tab stop; arrows move within) → table (one tab
stop: the focused row; arrows move; `Tab` from a row goes to that row's primary button,
then ⋯, then leaves the table) → details pane (its controls in visual order) → status
bar controls. `F6` jumps between regions; Molt remembers the last focused element of each
region and restores it.

### 5.2 Sheets and dialogs

- Opening: focus moves into the sheet/dialog (first field, or the element named in its
  spec). Background is inert (not focusable, hidden from the accessibility tree) except
  the status bar's live region, which keeps announcing.
- Focus is trapped (`Tab` cycles inside).
- Closing: focus returns to the element that opened it; if that element no longer exists
  (e.g. the row was removed), to the table's focused row, else the table.
- A sheet opened from paste/drop returns focus to the table on close.

### 5.3 Details pane

- `Enter` on a row moves focus to the pane's first focusable control (the status block's
  primary button, else the first field). `Esc` in the pane (focus not in an editing text
  field) returns focus to the row.
- Selecting rows with the keyboard updates the pane **without** moving focus into it.
- Updates to the pane while the user is in it (state changes, progress) never move focus
  or reset the scroll position. If the focused control disappears (e.g. Cancel after the
  job ended), focus moves to the status block's new primary button.

### 5.4 `Esc` precedence

Handled by the innermost thing open, first match wins:

1. Open menu or dropdown → close it.
2. Text field in edit with a changed, unsaved value → revert it.
3. Dialog → Cancel.
4. Sheet → close.
5. Drag in progress → cancel.
6. Overlay details pane or overlay sidebar (narrow windows) → close.
7. Focus in the search field with text → clear it; again → focus the table.
8. Focus in the details pane → focus the row.
9. Settings or Activity view → back to apps.
10. Table with 2+ selected → reduce to the focused row.

## 6. Batch behaviour

### 6.1 Check

- Pressing Check marks every targeted app `checking` at once (PLAN §4.3); they resolve
  independently as results arrive (engine: 8 concurrent API calls, one inventory scan).
- Apps already busy are skipped, not restarted.
- Check all (no filters) also checks Molt's own release.
- While a check batch runs, pressing Check again targets only apps not already
  checking.
- End: one toast and one Activity entry for the batch (`dialogs-and-toasts.md` T3).
- The status bar's "Checked {age}" updates when the batch ends.

### 6.2 Update N and Install N

- Every target goes to `queued` immediately, in visible order. The engine then runs up to
  3 downloads in parallel and installs through its lanes (§5.3 of PLAN). Rows advance
  independently.
- Targets are fixed when the button is pressed. Apps that become updatable later aren't
  added; pressing the button again adds them (already-queued apps are ignored).
- An app in the batch that is also selected for editing stays editable until its
  download starts.
- Cancel all (status bar) cancels every queued/downloading/verifying job in all batches.
- Per-app failures don't stop the batch, except: bad token (remaining API-needing jobs
  return to their previous result, banner B3) and rate limit (remaining API-needing jobs
  wait, banner B4). Downloads already in progress continue in both cases.
- End: one toast + Activity entry with counts; `choose-download` and `app-running` rows
  stay highlighted by their state; the toast's View filters Activity to the batch.

### 6.3 Interaction with filters

The visible set can change while a batch runs (e.g. Updates filter: rows that finish
updating leave the "Updates" view). Rows with a running job **stay visible** in a status
filter they no longer match until the job ends plus 3 s, so progress doesn't vanish
mid-download. Then they leave the filtered list.

## 7. Rate-limit pause and countdown

- The engine reports quota on every response. At 0 remaining, it pauses API-needing jobs
  (`waiting-github`) instead of failing them.
- Banner B4 appears with the reset time and a live countdown; the status bar's jobs zone
  shows "Waiting for GitHub · resumes in {mm:ss}"; each waiting row shows "Waiting for
  GitHub · {mm:ss}".
- Countdown text updates once per second visually; screen readers are **not** sent the
  ticking value (see `accessibility.md` §5).
- **Cancel waiting** (banner) or **Cancel all** (status bar) returns waiting rows to
  their previous results.
- At reset, jobs resume automatically in their original order; the banner disappears
  with a polite announcement "Resumed checking."
- If the user adds a token while waiting, jobs resume immediately if the new quota
  allows.
- Secondary limit ("slow down", `Retry-After`): same mechanism with the server's wait,
  usually under a minute; banner text "GitHub asked Molt to slow down. Continuing in
  {s} s."
- Quota warning before exhaustion: when a Check is pressed and remaining quota is lower
  than the number of apps to check, the status bar quota turns warning role and a toast
  says "GitHub has {r} requests left this hour, so some checks will wait until {time}.
  A token raises the limit." [Add a token]. The check still starts (ETag-cached checks
  that return 304 don't count, so many apps may still get through).

## 8. Progress coalescing

- The engine sends `Progress` at most ~10 Hz per row (PLAN §5.3). The GUI applies each
  as a property change on that row only (no list rebuild).
- **Bar**: updates on every event (up to 10 Hz). Under reduced motion it still updates
  (it's information, not decoration) but without easing animation.
- **Percent text**: integer; changes only when the integer changes; at most 4 Hz.
- **Bytes and rate** (details pane): update at most 2 Hz; rate is a 3 s moving average;
  ETA shown only after 3 s of data and rounded ("about 20 s", "about 2 min").
- **Phase changes** (downloading → verifying → installing) apply immediately.
- **Aggregate** in the status bar: counts update at most 2 Hz.
- A job that finishes in under 300 ms from queued skips showing intermediate phases
  (it goes straight to the result) to avoid flicker. A phase once shown stays at least
  300 ms.
- Sorting by Status does **not** re-sort live while jobs run (rows would jump under the
  pointer); the table re-sorts when the batch ends, or when the user clicks the header
  again. A muted "Sort outdated · Re-sort" pill appears in the Status header meanwhile.
