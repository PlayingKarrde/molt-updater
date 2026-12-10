# Molt Updater UX spec (WP-U1)

Screen-by-screen specification of Molt Updater's interface, detailed enough to build
each screen without making design decisions. Toolkit-neutral (Slint or iced, D1).
Visual design (colour, type, icons, motion curves) is WP-U2; this spec names **roles**
(`accent`, `success`, `info`, `warning`, `danger`, `muted`, `working`) and **icon
families** only.

- Started from `main` @ **`f58c3c6`**. Reference implementation: git-updater @
  **`e91c02d`** (`ui/index.html`, `ui/scan.html`, `electron/main.js`, `src/`).
- Direction: `docs/PLAN.md` §4. Changes to it are listed in [§4](#4-changes-from-plan-4).
- Example data comes from a real 23-app, 3-category config (app and category names
  only); every path in this spec is a neutral example.
- Status: **awaiting sign-off.** Decisions needing your call: [open-questions.md](open-questions.md).

## 1. Index

| File | What it specifies |
|---|---|
| [row-states.md](row-states.md) | The row state machine: every state, its text, icon and role, primary action, context menu, details-pane content, allowed edits, transitions |
| [screens/main-window.md](screens/main-window.md) (+ [SVG](screens/main-window.svg)) | Toolbar, filters and batch targets, banners, sidebar, table, status bar, macOS menu bar, window lifecycle |
| [screens/details-pane.md](screens/details-pane.md) | Single app, multi-selection and empty modes; release notes; download section; in-place settings; Advanced overrides; history; the **download chooser** |
| [screens/add-sheet.md](screens/add-sheet.md) | From URL with live preview, Known apps, Scan this PC, paste-anywhere and drop-a-link |
| [screens/settings.md](screens/settings.md) | General, Folders & categories, GitHub access, Updates, Import, Advanced |
| [screens/activity.md](screens/activity.md) | The Activity log view and its entry model |
| [screens/first-run-and-import.md](screens/first-run-and-import.md) | First run and the git-updater import wizard |
| [screens/dialogs-and-toasts.md](screens/dialogs-and-toasts.md) | Remaining dialogs (D1–D10), banners (B1–B8), toasts and undo (T1–T3) |
| [interactions.md](interactions.md) | Selection, keyboard map per OS, drag and drop, focus, locking, batches, rate-limit pause, progress coalescing |
| [copy.md](copy.md) | Every user-facing string, by screen and state |
| [accessibility.md](accessibility.md) | Roles and names, focus, contrast, motion, announcements, target sizes, test script |
| [window-sizing.md](window-sizing.md) | Minimum size, breakpoints, column-hiding order |
| [open-questions.md](open-questions.md) | 18 decisions for sign-off, each with a recommendation |

**Precedence when files disagree:** `row-states.md` for behaviour of a row,
`copy.md` for wording, `interactions.md` for input and focus, the screen file for
layout. A disagreement is a spec bug: builders stop and report it (PLAN §8.1).

## 2. Principles (PLAN §4.1)

1. **Never block.** Every operation is a background job attached to its row. Only the
   app being installed is locked, and only its install fields.
2. **Show what you know, then refresh.** Launch shows the last known state with its age,
   then refreshes in place.
3. **Tell the user before, not after.** Adding an app previews the version, file and
   type. Updates show their release notes.
4. **Every message has a home.** Row status for that row, a toast for a batch result,
   the Activity log for history. Nothing is overwritten.
5. **Undo over confirm.** Reversible actions happen at once and offer Undo.
   Confirmation is kept for real loss.

Plus two rules this spec adds to make them buildable:

6. **Disable with a reason; don't hide.** A control that can't run right now stays
   visible and says why (tooltip and accessible description). Controls are hidden only
   when they can never apply (e.g. Scan this PC on Linux, Folder for installer apps).
7. **Say the consequence.** Any change that moves files, changes what gets installed,
   or changes how it's installed says so in the toast or notice (git-updater's retype
   messages are the model).

## 3. Glossary

| Term | Meaning |
|---|---|
| **App** | One tracked entry: `owner/repo` + type. Its identity (**key**) is `owner/repo#type`; the same repo can be tracked as both types (two rows). Shown by its repo name. |
| **Type** | **Portable** (Molt unpacks it into a folder it manages) or **Installer** (Molt runs the project's installer; the OS owns the install). |
| **Present** | Installed on this computer, per the OS inventory or Molt's install record. |
| **Category** | A named group with its own folder. Portable apps in it live in `<category folder>/<repo>`. Order is display order. |
| **No category** | Apps without a category; their portable folder is the **portable apps folder**. |
| **Scope** | The sidebar selection: All apps, a category, or No category. |
| **Status filter** (chip) | Toolbar filter by state: All, Updates, Failed, Not installed, Paused & skipped. PLAN §4.2's *smart views*. |
| **Visible set** | Apps passing scope, status filter and search. Batch buttons act on it (or on a 2+ selection). |
| **Job** | A background operation on one app: check, update/install, close-app, move. |
| **Batch** | Jobs started together by one button (Check all, Update N, Install N). Has one toast and one Activity entry. |
| **Row state** | The app's current state as shown in its row (`row-states.md`): idle, working, result, or failure. |
| **Result / working state** | Result: what Molt last learned (persists via the check cache). Working: a job is running (never persists). |
| **Flag** | Shown alongside a state: beta, paused, notice, stale, locked. |
| **Primary action** | The one button in a row, chosen by its state. |
| **Install fields** | Settings that change what or where gets installed: repository, type, category, folder, download pattern, Advanced overrides. Locked per app while it installs. |
| **Download pattern** | A saved glob or `/regex/` choosing which release file to download; created by the download chooser with the version replaced by `*`. Without one the pick is **automatic**. |
| **Retype** | A check finding that the project publishes only the other type and switching the app to it. Always reported as a **notice**. |
| **Notice** | An unread message attached to an app (retype, relocation, unverified install), shown in the details pane until dismissed. |
| **Skip** | Ignore one specific version; ends automatically when a newer release appears. |
| **Pause** | Leave the app out of Update N / Install N (still checked). |
| **Quota** | GitHub API requests left this hour (60 without a token, 5,000 with). |
| **Sheet** | A modal panel over the main window (Add apps, download chooser, import wizard). |
| **View** | A full replacement of the centre region (Settings, Activity). |
| **Banner** | A full-width message under the toolbar for state that needs action. |
| **Toast** | A transient message (6–10 s) for a batch result or an undoable change. |
| **Activity** | Persistent history of the last 500 events. |

## 4. Changes from PLAN §4

| # | PLAN §4 said | Spec does | Why |
|---|---|---|---|
| C1 | Smart views in the sidebar **and** filter chips in the toolbar | Status filters only as toolbar chips; sidebar = scope (All apps / categories / No category) | The duplication was two controls for one thing, and neither could combine "Updates" with a category. Now they're orthogonal. (Q1) |
| C2 | "Update N names its count" (scope unstated) | Batch buttons act on the visible set, or the 2+ selection; labels say "Check 5", "Update 2 selected" | Makes "what will this touch" visible and predictable when filtered. (Q2) |
| C3 | "Esc closes sheet or pane" | Full `Esc` precedence list; Esc doesn't close the docked details pane (`Ctrl+I` does) | Esc closing a docked pane would hide information by accident. |
| C4 | Keyboard map: `Ctrl+F/N/R/U`, `Enter`, `Space`, `Del`, `Alt+↑/↓`, `Ctrl+1…9`, `Esc` | Completed per OS: `Ctrl+0` All apps, `Ctrl+L` Activity, `Ctrl+I` details, `Ctrl+,` Settings, `Ctrl+Enter` primary action, `Ctrl+Shift+M` move, `F6` regions, `Cmd+Backspace` on macOS; no Install shortcut (`Ctrl+Shift+U` clashes with GTK Unicode input) | Conflict-free per OS (interactions §2). |
| C5 | Toast lifetime 6 s | 6 s info, 10 s undo and errors, paused on hover/focus/unfocused window; Undo also via `Ctrl+Z` after the toast is gone | WCAG 2.2.1 timing; undo shouldn't depend on reading speed. (Q13) |
| C6 | Rate limit pauses with a countdown | Plus: bad token **returns** remaining jobs to their previous results instead of failing them; downloads continue through a rate-limit pause (they don't use API quota) | Same spirit as §5.3: no mass failure. |
| C7 | Download chooser "in the details pane" | Launched from the details pane but opens as a **sheet** | File names need the width; the 340 px pane would wrap them unreadably. |
| C8 | Activity "a link in the status bar" | A view in the centre region, reachable from the sidebar, status bar, toasts, rows and `Ctrl+L` | It needs space for expandable entries and filters. |
| C9 | Settings "in the sidebar" for categories; Settings unspecified | Category create/rename/folder/remove in the sidebar **and** Settings › Folders & categories (one model); Settings is an in-window view | Discoverability in both places, one behaviour. (Q8) |
| C10 | Banner for Molt's own update | No "Molt is up to date" banner (git-updater showed one after each Check all); it goes to Settings › Updates and Activity | Banners are for action only (§4.4). |
| C11 | Row states listed informally | New states: `closing-app`, `moving`, `waiting-github`, `type-unavailable`, `installer-unfinished` (was a failure), `finish-by-hand` (licence dmg; was a failure), `no-releases` split from repo missing | Each needs different recovery actions; several were dead-end failures. |
| C12 | Force reinstall (git-updater confirmed) | No confirmation | Nothing is lost; cancellable. (Q11) |
| C13 | — (git-updater moved nothing when the portable folder changed) | Dialog D6 asks Move / Leave | Avoids silent "Not installed" and duplicate installs. (Q9) |
| C14 | — | Quit-while-running dialog (D3), restart-for-self-update dialog (D9), config error panel with Restore last backup (D8) | Holes the PLAN didn't cover. (Q6, Q14) |
| C15 | — | Cross-process lock is visible: banner B6 and `queued` detail "Waiting for the molt command to finish" | §2's GUI/CLI lock had no home in the UI. |
| C16 | Paused apps "excluded from Update N" | Also still checked, counted under "Paused & skipped" | Defines what PLAN left open. (Q3) |
| C17 | Type picker disabled for an unpublished type (Add) | Same rule in the details pane's Type control; Add's default type prefers Installer when an installer copy is already present | Prevents creating a duplicate copy at add time. (Q17) |

## 5. Parity table

Every git-updater UI element, state, message and menu action (`ui/index.html`,
`ui/scan.html` @ `e91c02d`), mapped to its Molt home. **Dropped** items give a reason.

### 5.1 Layout and controls

| git-updater | Molt |
|---|---|
| Header logo + "git-updater" + tagline | Window title; first-run Welcome; Settings › General › About |
| `#msg` status line (all feedback) | Split: row status, toasts, Activity, banners (PLAN §4.4) |
| Self-update banner `#selfup` (text, Update/Download button, dismiss ×) | Banner B7a–d; Settings › Updates |
| Toolbar count "N updates available" | Updates chip count and the **Update N** label |
| Check all | Toolbar Check (label "Check all" unfiltered); `Ctrl+R` |
| Update selected | Toolbar Update with a 2+ selection ("Update N selected"); multi-selection menu and details |
| Update all (installs too) | **Update N** (updates only) + separate **Install N** (fixes U8) |
| Select-all checkbox | Table header checkbox; `Ctrl+A` |
| Row checkbox | Select column, mirroring row selection |
| Table columns App, Owner, Type, Current, Available, Status, Actions | App (type as badge), Owner, Current, Available, Released (new), Status, Action |
| Column hiding at 860/720/600 px (container queries) | `window-sizing.md` §3 |
| App name tooltip (owner/repo, beta note, folder) | Row tooltip + details pane header and Folder |
| "β" after the name | "Beta" badge |
| Type badge Portable/Installer | Type badge |
| Current "…" / version / "Unknown" (tooltip) / "Not installed" | Same values and tooltip (row-states §2) |
| Available version / "—" | Same |
| Status dot + text, colour-coded | Icon family + text + role (never colour alone) |
| Primary row button (Check/Update/Install/Retry/Choose…/Retry-close) | row-states §3 |
| ⋯ overflow button | ⋯ button + right-click + `Shift+F10` |
| Category group header (chevron, name, "n apps · u updates", folder; click collapses) | Table group header (main-window §5.2) and sidebar category item |
| Collapsed groups in localStorage | Window state |
| Drag to reorder apps within a group | Drag + `Alt+↑/↓` + menu Move up/down |
| Drag to reorder categories (table headers and Settings list) | Sidebar drag + `Alt+↑/↓`; Settings list drag handle |
| Rows not draggable while busy | Reorder never locked (P3) |
| "No apps tracked yet — add one below." | Empty state "No apps yet" with Add and Import |
| Add form: repo field, Portable/Installer segmented control, Category select, Add app button | Add sheet › From URL, with live preview |
| Include beta checkbox (add form) | Add sheet; details pane |
| Folder field + Browse… + "put it in a subfolder named …" checkbox | Add sheet §2.5; details pane Folder (Change… + subfolder checkbox) |
| Helper text "GitHub releases URL; the right download…" | `add.url.help` |
| Add form in Edit mode (Save/Cancel, "Editing owner/repo — …") | Details pane in-place settings; repository Change… (U2) |
| Known apps row: Scan this PC / Browse all apps buttons | Add sheet tabs; Scan hidden on Linux (same rule) |
| Download chooser modal | Download chooser sheet (details-pane §4), full logic ported |
| Settings: Portable apps folder + Browse + Save | Settings › Folders & categories (saves on change) |
| Settings: categories list (name, folder, count, Change folder…, Remove) + add row | Sidebar + Settings › Folders & categories + New category dialog D5 |
| Settings: GitHub token field, Save, Remove, hint with quota | Settings › GitHub access; quota always in the status bar (U14) |
| Settings: Edit config.json | Settings › Advanced › Open config file |
| Settings: Open log | Settings › Advanced › Open log folder; Activity for the readable history |
| Settings: "Update git-updater to beta" | Settings › Updates › "Update Molt to beta versions" |
| Settings: "Check for updates when git-updater opens" | Settings › General |
| Settings: app version | Settings › General › About; Settings › Updates |
| Settings hint about hand-editing per-app overrides | **Dropped**: every override has a field in Advanced (U5) |

### 5.2 Row states (`statusView`)

| git-updater `ph` | Molt state |
|---|---|
| loading "Loading…" | `loading` (only without a cached result) |
| idle + present "Not checked" | `not-checked` |
| idle + !present "Not installed" | `not-installed` |
| checking "Checking…" | `checking` |
| queued "Queued" | `queued` (with a reason line) |
| downloading "Downloading n%" | `downloading` (bar + %) |
| verifying "Verifying SHA-256" | `verifying` ("Verifying…", method in details) |
| installing "Installing…" | `installing` |
| waiting "Waiting for installer…" (+ 10-min watch, 5 s full-inventory polls) | `waiting-installer` (engine polls one entry, P6); timeout → `installer-unfinished` |
| current "Up to date" | `current` |
| available + present "Update available" | `update-available` |
| available + !present "Available to install" | `available-to-install` |
| installed "Installed" | `installed` |
| updated "Updated" | `updated` |
| failed + chooseAsset "Choose a download" | `choose-download` |
| failed (reason text) | `failed` and the specific states in row-states §2.4 |
| failed "… is running" (Retry → close & retry) | `app-running` with **Close & retry** |
| Remaining apps marked failed after `stopRun` | `waiting-github` (rate limit) or previous result (bad token) — C6 |
| — | New: `closing-app`, `moving`, `skipped`, `paused`, `rate-limited`, `bad-token`, `repo-missing`, `no-releases`, `type-unavailable`, `finish-by-hand` |

### 5.3 Overflow menu actions

| git-updater menu item | Molt |
|---|---|
| Open App | Context menu "Open {name}"; primary action after update |
| Check now | Context menu; row primary |
| Install / Update / Retry | Context menu item 4; row primary |
| View release ↗ | Context menu; details pane "View on GitHub" |
| Preview download (status-line message) | **Moved**: details pane › Download always shows the file |
| Choose download… / Change download… | Context menu; details pane; row **Choose…** |
| Open folder (portable) | Context menu; details pane Folder › Open |
| Edit… | Details pane (Enter / double-click) |
| Move to {category} (one item per category) | Context menu submenu "Move to category ▸"; drag to sidebar; `Ctrl+Shift+M` (U4) |
| Remove from category | "No category" in that submenu; drop on No category |
| Close app & update | Context menu "Close {name} and update"; row **Close & retry** |
| Force reinstall (confirm) | "Reinstall {cur}", no confirm (C12) |
| Stop tracking (confirm) | Context menu + `Delete` + details pane; undo toast (U7) |

### 5.4 Messages (`#msg` and dialogs)

| git-updater message | Molt home |
|---|---|
| "Check complete." / with choose-download and retype parts | Batch toast + Activity entry + row states/notices (copy §3, §11) |
| "{a, b}: no download fits automatically — click Choose…" | `choose-download` rows; toast `t.check.choose` |
| "… switched to Portable — … installs alongside any existing one." | Notice + toast + Activity (consequence kept verbatim in spirit) |
| "… switched to Installer — … will ask for authorization." | Same |
| Rate-limit reason (resets ~time; add a token hint) | Banner B4, `waiting-github`, status bar countdown |
| "GitHub is throttling requests — wait…" | Banner `b4.throttle` |
| "GitHub rejected the access token… replace or remove it in Settings" | `bad-token` + banner B3 |
| Update batch summary "n updated, n installed, n waiting…, n failed, one needs you to choose…" | Toast `t.update.done` + Activity |
| "Nothing to update." | `t.update.nothing` (only when Update is invoked with 0 targets via menu/shortcut) |
| "Paste a GitHub releases URL or owner/repo." | `add.url.unparsed` (inline) |
| "Set the portable apps folder first — see Settings." | Inline in the Add sheet (§2.5) + banner B5 |
| "{owner/repo} ({type}) is already in your list." | `add.preview.tracked`, `details.type.duplicate` |
| "Checking owner/repo…" | Add sheet preview "Looking up…" |
| "Can't add/save owner/repo — {reason}. Check the owner/repo." | Add sheet preview error states |
| "Wait for the current check or update to finish." | **Dropped**: no global busy (P3); per-app lock reasons instead |
| "Moving {repo}…" / "{repo} is now in {cat}." + moved notes | `moving` state; undo toast; relocation notice |
| "couldn't move … — is it running? Close it and try again" | `t.move.failed` |
| "the new folder is inside the old one" | `t.move.inside` |
| "Added {name}. Choose it when adding an app, or use ⋯ → Move to {name}." | `t.category.added` |
| "Give the category a name." / "Choose a folder for X." / "There is already a X category." | D5 field errors |
| "Move the n apps in X to another category first." | Disabled Remove with reason |
| "Saved." | **Dropped**: everything saves as you go; only consequential changes toast |
| "Paste a GitHub token first." / "Checking token with GitHub…" / "Token saved." / "Token not saved — …" / "Token removed." | Settings › GitHub access states |
| Token hint variants (saved/unreadable/env/help) | Settings › GitHub access states |
| No secure store error | `settings.token.noStore` |
| "{repo} will download {pattern} from now on." / "… picks its download automatically again." | Undo toasts |
| "Loading the files in …'s latest release…" | Chooser loading state |
| Chooser notes, statuses, tags, pattern validation messages | details-pane §4, copy §4.1 (ported verbatim in meaning) |
| "Updated to X but is currently running Y — check the log." | Banner B2 |
| "git-updater X is available." / "is up to date." / "Downloading…" / "Restarting into…" | B7a–d; "up to date" → Settings/Activity (C10) |
| "Closing {repo}…" | `closing-app` |
| "{repo} is still running — close it manually, then Retry." | `d2.stillRunning` toast |
| `confirm()` close-and-update, force-close | D1, D2 |
| `confirm()` stop tracking, remove category, force reinstall, remove token | Undo toasts / D4 (dialogs-and-toasts, last table) |
| "installer window opened — approve the UAC prompt…, then Check" | `waiting-installer` + `work.waitingInstaller.*` |
| "installer not finished — Retry when done" | `installer-unfinished` |
| "disk image opened — accept the licence…" | `finish-by-hand` |
| Engine reasons (network, TLS, checksum, 7z, installer exit codes, signature rollback, pkg-in-dmg, size cap, unknown installer kind, repo missing, no releases, tag prefix) | copy §2.3 table, one row each |
| "couldn't find {repo}'s program to open — try Open folder" | `t.open.notFound` |
| Scan window: "Scanning…" / "Found n…; m not yet tracked." / "No known apps found on this PC." / "n apps git-updater knows…" / Add selected / Close / Select all / "(tracked)" ✓ | Add sheet Scan and Known apps tabs (copy §5) |
| Scan window: "set the portable apps folder first…" | Inline folder control in Known apps |
| Edit hint "A new folder moves the app's files there." | Folder control + undo toast states the move |

### 5.5 PLAN §2 behaviours → UI home

| §2 behaviour | Where it lives in the UI |
|---|---|
| `owner/repo` + type; key; same repo both ways | Add sheet (already-tracked rule per type); type badge distinguishes rows |
| Per-app options: prerelease, tagPrefix, asset, install.dir, kind/args, detect, process, category | Details pane: Beta, Advanced (tag prefix, installer type/args, installed name, process name), Download, Folder, Category |
| Categories with folders, case-insensitive; unknown category = config error | Sidebar/Settings; D5 duplicate check; config error banner B1 / panel D8; import skip reason |
| Order = display order | Manual order; drag and `Alt+↑/↓` |
| Category/folder change moves files, all or nothing | `moving` state, undo toast, `t.move.failed` |
| Latest / prerelease / tagPrefix paging | Beta toggle; Advanced tag prefix; `no-releases` variants |
| 404: repo missing vs no releases | `repo-missing`, `no-releases` |
| Asset scoring, universal fallback, rejections | Chooser statuses; Download section |
| Installer flavour match | Download section "Matches your installed … version" |
| chooseAsset → Choose…; `*` patterns | `choose-download`; download chooser |
| Retype reported, never silent | Notice + toast + Activity |
| Version alignment, tag identity | Current/Available values (no UI control needed) |
| Rate limit and bad token stop the run | `waiting-github`, B4; `bad-token`, B3 |
| "Current" from the system | Current column; Advanced › installed name |
| Strict token matching | Advanced › installed name / process name (to correct a mismatch) |
| Running check before download and before swap | `app-running` (both transitions in row-states §7.3) |
| Close app (graceful, then force) and retry | D1, D2, `closing-app` |
| Verify digest / checksums file / warn | `verifying` detail; Download section; Activity; unverified notice |
| Transactional swap, carry-over, rename retry | `installing` detail; Activity detail (files kept, rollback) |
| macOS codesign rollback, pkg-in-dmg refusal, SLA dmgs | copy §2.3; `finish-by-hand` |
| Installer kind from bytes; unknown → own window; "Waiting for installer…" auto-refresh | Advanced installer type; `waiting-installer` |
| Staging under Molt's data dir | Settings › Advanced › Data folder |
| No shell / no self-elevation | `waiting-installer` copy ("approve the Windows prompt") |
| Self-update (launcher, AppImage, macOS swap), last-apply check | B7a–d, D9, B2, Settings › Updates |
| Self-update beta channel | Settings › Updates |
| Known-apps catalog; Scan (Windows/macOS); Browse (all) | Add sheet tabs |
| Token in the OS credential store; quota display | Settings › GitHub access; status bar quota |
| Check on open (off by default) | Settings › General |
| Headless CLI | Not a GUI feature; mentioned in Settings › Advanced |
| Cross-process update lock | B6; `queued` "Waiting for the molt command…" (C15) |
| Config backup on save | Settings › Advanced › Config folder; D8 Restore last backup |
| Window state file | main-window §9 (automatic) |
| `MOLT_*` env overrides | Settings › Advanced "(set by MOLT_CONFIG)" |
| Log file | Settings › Advanced › Open log folder |
| Import from git-updater (§5.4) | First run step 2A; Settings › Import; empty state |
| `skipVersion`, `paused` (§5.4) | Skip/pause actions, states, flags |

### 5.6 Parity gaps found

None left without a home. Items that needed a decision (now in the spec and listed in
open-questions): the CLI lock had no UI (C15); changing the portable apps folder could
strand installs (Q9); quitting mid-install was undefined (Q6); a broken config at
launch had only an error line (Q14).
