# Accessibility requirements

Target: **WCAG 2.2 level AA** on Windows (Narrator, NVDA), macOS (VoiceOver) and Linux
(Orca), through the toolkit's accessibility tree (AccessKit for both Slint and iced).
Fixes U13. Roles below use AccessKit role names; where the toolkit can't express one,
the builder stops and reports (PLAN §8.1 escalation), rather than substituting a
generic container.

U4 (the accessibility audit) verifies this file against the built UI.

---

## 1. Roles and accessible names

### 1.1 Main window

| Element | Role | Name | Other properties |
|---|---|---|---|
| Window | `Window` | "Molt Updater" (with the scope: "Molt Updater — Games") | |
| Toolbar | `Toolbar` | "Apps toolbar" | |
| Search | `SearchInput` | "Search apps" | `keyboard_shortcut` "Ctrl+F" / "⌘F" |
| Status chips | `RadioGroup` of `RadioButton`s (or `TabList` if the toolkit only supports that, but **not** buttons) | "Show"; each chip: "Updates, 4" | checked state |
| Check / Update / Install | `Button` | Their visible label ("Update 4 selected") | `description` = tooltip text; `keyboard_shortcut` |
| Settings | `Button` | "Settings" | |
| Banner | `Alert` for danger/warning, `Status` for info/accent | The message | Buttons inside; dismiss button "Dismiss" |
| Sidebar | `Navigation` landmark containing a `List`/`Tree` | "Library" | |
| Scope item | `ListItem` (selectable) | "Games, 3 apps, 1 update" | `selected` |
| Group heading ("CATEGORIES") | `Heading` level 2 | | not focusable |
| Activity item | `ListItem` | "Activity, 2 new problems" | |
| Add app | `Button` | "Add app" | |
| Table | `TreeGrid` when grouped, `Grid` when not | "Apps" (with scope: "Apps in Games") | `row_count`, `column_count`; `multiselectable` |
| Column header | `ColumnHeader` | "App", "Owner", … | `sort_direction` ascending/descending/none |
| Group header row | `Row` with `expanded` state, level 1 | "Games, 3 apps, 1 update, folder D:\Games" | not selectable |
| App row | `Row` (level 2 when grouped) | "{name}, {type}, {status text}" | `selected`; `row_index`; `description` = "{owner}/{repo}" |
| Select cell | `CheckBox` | "Select {name}" | mirrors `selected` |
| Status cell | `Cell` containing text; while downloading a `ProgressIndicator` | Progress: "Downloading {name}" | `numeric_value` 0–100, `min` 0, `max` 100; indeterminate: no value |
| Primary row button | `Button` | "{label} {name}" e.g. "Update ShareX" | disabled + `description` reason when locked |
| ⋯ button | `Button` (`has_popup` menu) | "More actions for {name}" | |
| Context menu | `Menu` / `MenuItem` | Item label | disabled items keep their reason as `description` |
| Details pane | `Complementary` landmark (`Region`) | "Details" ("Details for ShareX") | |
| Status block | `Group` | "Status" | |
| Release notes | `Document`/`Article` | "What's new in 17.0.0" | headings inside map to `Heading` levels 3–4; links are `Link` |
| Advanced disclosure | `Button` | "Advanced" | `expanded` |
| Status bar | `Status` landmark (live region polite) | "Status" | |
| Toast stack | `Region` "Notifications" containing `Status`/`Alert` items | | |

### 1.2 Sheets, dialogs, views

| Element | Role | Name |
|---|---|---|
| Add sheet | `Dialog` (modal) | "Add apps" |
| Add sheet tabs | `TabList`, `Tab`, `TabPanel` | "From URL", "Known apps", "Scan this PC" |
| Preview card | `Status` (polite live region) | "Preview" |
| Type options | `RadioGroup` "Type"; each `RadioButton` "Portable" with `description` = file name and size or "No portable build for Windows x64" |
| Known apps list | `Grid` with `multiselectable` | "Known apps" |
| Download chooser | `Dialog` (modal) "Choose the download"; list = `RadioGroup` "Files"; each option's `description` = its status line + tags + size |
| Pattern field | `TextInput` "Remember as"; validation message linked as `described_by`, and `invalid` when danger |
| Confirmation dialogs | `AlertDialog` | Title text; `described_by` body |
| Settings view | `Main`; section list `TabList` (vertical) or `List` + `Region` per section |
| Activity view | `Main`; list `Feed`/`List`; entries `ListItem` with `expanded` |
| First-run steps | `Main` with a `Heading` level 1 per step; step indicator text "Step 2 of 3" exposed as part of the heading description |

### 1.3 Naming rules

- Every icon-only button has a name. Every icon that carries meaning (state icons) is
  exposed through the row/cell name, not as a separate image; decorative icons are
  hidden from the tree.
- Badges ("Portable", "Beta", "Paused") are text, and they are part of the row name.
- Versions are read as text ("16.1.0"); no special formatting.
- Disabled controls stay in the tree and keep focusability where the platform allows
  (menus, buttons with reasons), so the reason can be discovered.

## 2. Focus order and visibility

- Focus order follows `interactions.md` §5.1. `F6` cycles regions.
- **Focus indicator**: every focusable element shows a focus ring of at least 2 px, with
  ≥ 3:1 contrast against both the element and its background (WCAG 2.4.7, 2.4.13 is AAA
  but U2 should meet it where cheap). Rows show it inside their bounds so it isn't
  clipped by the virtualized viewport.
- **Not obscured** (2.4.11): toasts, sticky headers and overlay panes never cover the
  focused element; the table scrolls the focused row clear of the sticky header and
  group header; toasts move (`dialogs-and-toasts.md` T1).
- Opening sheets/dialogs moves focus in; closing returns it (`interactions.md` §5.2).
- No focus traps outside modal sheets/dialogs.

## 3. Contrast (U2 must verify in both themes)

| What | Minimum |
|---|---|
| Body text, status text, table text, muted text that conveys information (owner, ages, help text) | 4.5:1 |
| Text ≥ 18.66 px bold or ≥ 24 px | 3:1 |
| Placeholder text | 4.5:1 (it's used for defaults like "Default silent arguments for NSIS", which convey information) |
| Icons that convey state, focus rings, input borders, checkbox/radio outlines, progress bar fill vs track, selected-row indication | 3:1 against adjacent colours (1.4.11) |
| Disabled controls | exempt, but their reason text is normal text and must meet 4.5:1 |
| Colour-coded roles (success/info/warning/danger) | always paired with an icon shape and text; never colour alone (1.4.1) |

## 4. Motion

- Respect the OS reduced-motion setting (Windows "Animation effects" off, macOS "Reduce
  motion", GNOME/KDE "reduced animations" where exposed).
- Under reduced motion: spinners become a static icon (the `spinner` family's static
  form); no slide-in for toasts, sheets, overlay panes (appear/disappear instantly or
  ≤ 100 ms fade); no pulsing (git-updater's pulsing status dot is not carried over at
  all); progress bars update without easing.
- Nothing flashes more than 3 times a second (2.3.1).
- Auto-updating content (countdown, progress, "Checked 2 min ago") can't be paused, but
  it's essential status and doesn't move layout (2.2.2 exempts essential).

## 5. Screen-reader announcements

Through live regions (status bar = polite; toasts = polite, danger toasts = assertive).
Rules: announce **starts, ends and problems**, not ticks.

| Event | Announcement | Politeness | Frequency limit |
|---|---|---|---|
| Check batch starts | "Checking {n} apps." | polite | once |
| Check batch ends | The toast text ("Checked 23 apps: 4 updates, 1 failed.") | polite | once |
| Single-app check ends (user-initiated) | "{name}: {status text}." | polite | once |
| Update batch starts | "Updating {n} apps." | polite | once |
| An app finishes updating/installing | "{name} updated to {v}." / "{name} installed." | polite | coalesced: completions within 2 s are combined ("ShareX and 2 others updated.") |
| An app fails | "{name}: {status text}." | assertive | coalesced as above |
| Aggregate progress during a long batch | "{done} of {n} done." | polite | at most every 30 s, only while the batch runs longer than 30 s |
| Download percentage | **not announced**; available on demand from the focused row's progress value | — | — |
| Rate-limit pause | "GitHub rate limit reached. Checks resume at {time}." | assertive | once per pause |
| Resume after pause | "Resumed checking." | polite | once |
| Countdown | not announced | — | — |
| Banner appears | Banner message | per banner role | once |
| Undo toast | Its text, including "Undo available: press Ctrl+Z" | polite | once |
| Add sheet lookup result | "Found {owner}/{repo}, latest {v}." or the error | polite | once per result |
| Chooser pattern validation | The validation message | polite | after 500 ms idle typing |
| Filter/scope change | "{n} apps shown." | polite | once per change |
| Sort change | "Sorted by {column}, {direction}." | polite | once |
| Row moves (reorder) | "{name} moved to position {i} of {n}." | polite | once per move |
| Lock refused | The reason text | polite | once per attempt |

## 6. Target sizes (2.5.8)

- Every pointer target is at least **24 × 24** (with spacing such that a 24 px circle
  centred on it doesn't overlap another target).
- Row buttons: height 28, min width 64 (primary), ⋯ 28 × 28. Checkboxes: hit area 24 ×
  24 around a 16 px box. Chips: height 28. Sidebar items: height 28, full-width hit area.
  Toolbar buttons: height 32. Dismiss ✕: 24 × 24 minimum.
- Drag handles in Settings' category list: 24 × 24.

## 7. Other WCAG 2.2 AA criteria that apply

| Criterion | How Molt meets it |
|---|---|
| 1.3.1 Info and relationships | Real table/treegrid semantics; headings; label/field associations; help text as `described_by` |
| 1.3.4 Orientation / 1.4.10 Reflow | Adaptive layout down to 720 wide (desktop); text scaling per `window-sizing.md` §5 |
| 1.4.4 Resize text | Follows OS text scale up to 200% without loss |
| 1.4.12 Text spacing | No fixed-height text containers that clip when spacing grows (rows grow if needed at large text) |
| 1.4.13 Content on hover/focus | Tooltips are dismissable (`Esc`), hoverable, persistent until moved away; never the only place information lives |
| 2.1.1 / 2.1.2 Keyboard, no trap | `interactions.md` §2, §5 |
| 2.1.4 Character key shortcuts | None (type-ahead only moves focus) |
| 2.2.1 Timing adjustable | Toasts pause on hover/focus/unfocused window; undo is also available through `Ctrl+Z` after the toast is gone |
| 2.4.3 Focus order | §2 |
| 2.4.6 Headings and labels | Every section and field labelled |
| 2.5.7 Dragging movements | Every drag has a menu/keyboard alternative (`interactions.md` §4) |
| 3.2.1/3.2.2 On focus/input | Focus never triggers an action; changing a dropdown/toggle saves but never navigates or opens anything (except "New category…" which is an explicit item) |
| 3.3.1/3.3.3 Error identification and suggestion | Inline field errors say what's wrong and how to fix it (`copy.md`) |
| 3.3.4 Error prevention | File-moving and type changes are undoable; force-close and token removal confirm |
| 3.3.7 Redundant entry | The Add sheet carries the URL into the details pane's repository; first-run token step reuses Settings' state |
| 3.3.8 Accessible authentication | Token field allows paste; no cognitive test |
| 4.1.2 Name, role, value | §1 |
| 4.1.3 Status messages | §5 |

## 8. Manual test script (for S13–S17 builders and U4)

1. Unplug the mouse. Add an app by URL, update it, choose a download, move it to another
   category, reorder it, skip a version, pause it, stop tracking it and undo, open
   Settings and change the token, open Activity and copy an entry. All without a pointer.
2. With NVDA (Windows), VoiceOver (macOS) and Orca (Linux): run Check all on 23 apps and
   confirm the announcements in §5 occur, and nothing else is announced repeatedly.
3. Turn on reduced motion and confirm §4.
4. Set text scale to 200% and walk the main window, Add sheet and Settings.
5. Run the contrast checker over both themes' token set (U2).
