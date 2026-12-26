# Molt Updater — plan

Status: in progress (Phase 0 done) · Written 2026-12-10 · Reference implementation: git-updater `main` @ `e91c02d` (v0.3.0)

Molt Updater ("Molt" for short) is a new, standalone native Rust application for Windows, macOS and Linux that keeps
apps up to date from their GitHub releases. It is **not** a continuation of git-updater.
It has its own repository, name, config folder and release feed, and git-updater is not
maintained once Molt ships.

git-updater is the **reference implementation**. Its source, tests and INTERNALS.md
record behaviour that was learned the hard way, and Molt keeps all of it (§2). Molt also
fixes the two things that degraded as the tracked-repo list grew: **the UI locks while
anything runs**, and **checking gets slower with every app you add**.

This plan supersedes git-updater's `DOTNET_TRANSITION_HANDOFF.md`.

> **Reference pin.** Wherever this plan says "the JS" or names a `src/…` file, it means
> git-updater at commit `e91c02d`. Molt's fixture exporter (WP-F1) checks out that exact
> commit, so the spec can't drift.

---

## 1. Goals and non-goals

**Goals**

1. Parity with every behaviour in §2: same concepts, same safety guarantees, same config.
2. A UI that never blocks. Checking, downloading and installing run in the background
   while the user keeps browsing, editing, adding and reordering.
3. Checking 50+ apps in seconds, not minutes.
4. A redesigned interface that scales to many repos (§4).
5. Small, fast, single-binary builds (the self-update payload drops from ~150 MB to ~15 MB).
6. A one-time **Import from git-updater** so existing users keep their app list,
   categories, folders and installed-version records (§5.4).

**Non-goals (v1)**

- Background service, tray icon, scheduler or auto-start. Molt is on-demand.
- Upgrading git-updater installs in place. Molt is installed fresh, side by side, and
  imports the old config.
- Config-file compatibility with git-updater beyond the importer. Molt owns its own schema.
- Intel macOS (unchanged from today).
- New package sources (GitLab, Codeberg). The engine leaves room for them (§5.4) but
  v1 ships GitHub only.

---

## 2. What must carry over (parity checklist)

Each line is a behaviour the Rust app must keep. The JS source is the spec, and
`docs/INTERNALS.md` explains why each one exists. Work packages in §8 point here.

**Tracking model**
- [ ] An app is `owner/repo` + `portable | installer`. The identity key is `owner/repo#type`, and the same repo can be tracked both ways.
- [ ] Per-app options: `prerelease`, `tagPrefix`, `asset` (glob or `/regex/`), `install.dir`, `install.kind`/`args`, `detect`, `process`, `category`.
- [ ] Categories with their own folders, matched case-insensitively; an unknown category is a config error.
- [ ] Order of `repos` and `categories` is the display order.
- [ ] Changing an app's category or folder moves its files: all or nothing, rolled back on any failure (`core.planRelocations`, `relocate()` in `electron/main.js`).

**Release resolution** (`src/github.js`, `src/core.js`, `src/platform/assets.js`)
- [ ] `/releases/latest`; prerelease mode uses the newest non-draft release; `tagPrefix` pages through up to 500 releases.
- [ ] A 404 distinguishes "repo missing" from "no releases".
- [ ] Asset scoring per platform and architecture, universal fallback on macOS, and rejection of source tarballs and debug files.
- [ ] Installers match the flavour already installed (MSI vs EXE, deb vs rpm).
- [ ] `chooseAsset` failures offer **Choose…** instead of an error. Saved patterns replace the version with `*` (`core.assetPatternFor`).
- [ ] Retype on check: an app that publishes only the other type is switched over and the switch is **reported, never silent** (`retypeIfUnavailable`).
- [ ] Version compare and installed-version alignment (Brave's `152.1.94.117` vs `1.94.117`), and tag identity for non-numeric tags.
- [ ] Rate limit and bad token stop the run early (`stopRun`).

**Detection** (`src/detect.js`, `src/platform/*`)
- [ ] "Current" comes from the system: the uninstall registry, Info.plist, dpkg/rpm/flatpak/snap, or the portable manifest.
- [ ] Token-boundary matching, strict on Linux (`ed` is not Bedrock Panel; the `git` package is not git-updater).
- [ ] Running-app check before download **and again before the swap**.
- [ ] Close app (graceful, then force after a second confirmation) and retry.

**Install** (`src/install.js`, `src/tar.js`, `src/platform/mac.js`)
- [ ] Verify against GitHub's asset digest, else a checksums file in the release, else log a warning.
- [ ] Transactional portable swap: stage beside the app, swap by rename, restore the previous version on any failure including a crash. Carry user files across. Retry renames with backoff (antivirus).
- [ ] Unix modes and symlinks preserved (tar reader; zip mode re-apply; AppImage chmod 755).
- [ ] macOS: `hdiutil`/`ditto` extraction, stop flattening at a `.app`, never write inside a bundle, differential `codesign --verify --strict` with rollback, refuse a dmg whose payload is a `.pkg`, licence-gated (SLA) dmgs.
- [ ] Installer kind detected from file **bytes**; an unknown installer is never guessed at but opened in its own window. "Waiting for installer…" then auto-refreshes.
- [ ] Staging under Molt's own data dir, never system temp.
- [ ] No shell, no self-elevation; signed system tools only, with argv arrays.

**Self-update** (`src/selfupdate.js`, `electron/macupdate.js`)
- [ ] Windows/Linux: launcher plus `app-<version>` siblings, `--wait-pid`, `last-apply.json`, cleanup of old versions; AppImage path.
- [ ] macOS: in-place bundle swap after quit, then relaunch.
- [ ] Self-update beta channel (`selfUpdatePrerelease`).
- [ ] EDR lessons: force HTTP/1.1, use the OS certificate store and proxy, long rename retry then copy fallback.

**Everything else**
- [ ] Known-apps catalog (120+ entries) with Scan this PC (Windows/macOS) and Browse all (every platform).
- [ ] GitHub token stored in the OS credential store; quota display.
- [ ] Check on open (off by default; checks only, never installs).
- [ ] Headless CLI: `check`, `update [--dry-run] [--only]`, `list-assets`.
- [ ] Cross-process update lock, so the GUI and CLI never update at the same time.
- [ ] Config backup on save, window state in its own file, `MOLT_CONFIG`/`MOLT_CONFIG_DIR`/`MOLT_DATA_DIR` overrides, log file.

---

## 3. UX and performance evaluation of git-updater

Evaluated by reading `ui/index.html`, `electron/main.js` and `src/runner.js`, against a
real config with 23 repos and 3 categories.

### 3.1 Speed: why it feels slow and locked

| # | Finding | Evidence | Impact |
|---|---|---|---|
| P1 | **Every per-app check re-runs the full system inventory.** *Check all* calls IPC `check` once per app. Each call runs `runner.run()`, which calls `detect.clearCache()`, so the next lookup does the whole inventory again: three `reg query /s` calls on Windows, or `system_profiler` on macOS. Each takes "seconds" by the code's own comment. | `ui/index.html:1078`, `src/runner.js:90`, `src/platform/mac.js:6-8` | Check time grows as N × (inventory + HTTP). This is the main cause of the slowdown as repos are added. |
| P2 | Checks run **strictly one after another**. | `ui/index.html:1078` (`for … await`) | With no parallelism, network latency adds up. |
| P3 | A single global **`busy` flag** disables almost everything during a check or update: Edit (if the release changes), Choose download, Move to category, category folder changes, drag-reorder, all row buttons and every toolbar button. | `ui/index.html:384`, `:566`, `:665`, `:684`, `:890`, `:976` | The app is unusable while a long *Update all* runs. |
| P4 | Updates run strictly one after another, **downloads included**. | `ui/index.html:1122` | Ten updates take ten sequential downloads. |
| P5 | Every progress tick **rebuilds the entire list DOM**. | `ui/index.html:1159-1160` → `renderRepos()` (`innerHTML = ''`) | Visible jank, open menus closed, drag disabled. |
| P6 | Waiting for an interactive installer polls `getInstalled()` every 5 s, and **each poll is a full inventory**. | `ui/index.html:934-951`, `electron/main.js:208` | Background CPU while waiting, and it competes with other work. |
| P7 | Nothing is cached between launches. The window opens with blank Available columns until a check runs. | `ui/index.html:749` | The user has to re-check to see what was already known. |
| P8 | No conditional requests. Every check spends quota on unchanged releases, so the 60/h anonymous limit is hit in practice. | `src/github.js:110`, `src/runner.js:34-36` comment | Rate-limit failures midway through a check. |

> **Optional quick win for git-updater while Molt is built:** stop clearing the detect
> cache per app. Clear it once at the start of *Check all*, or move the loop into the main
> process as one `runner.run` over all keys. That alone removes most of the check time.

### 3.2 Interaction design and information architecture

| # | Finding | Heuristic |
|---|---|---|
| U1 | **One status line (`#msg`) for all feedback.** It is overwritten by the next action, has no history, and builds long run-on sentences ("A, B: no download fits automatically — click Choose… … switched to Portable — …"). Failure reasons are squeezed into a 130 px status cell with ellipsis and tooltip. | Visibility of system status; recognition over recall |
| U2 | **The Add form doubles as the Edit form** and sits below the list. With 20+ rows, *Edit…* scrolls you away from the app you were looking at, and the form's purpose changes silently. | Match between system and world; user control |
| U3 | **No search, filter or sort.** Category collapse is the only way to reduce the list. You can't see only updates or only failures. | Flexibility and efficiency |
| U4 | **The overflow menu has 12+ items** and grows with each category ("Move to Games", "Move to Tools", …). Common and rare actions share one flat list. | Aesthetic and minimalist design; Hick's law |
| U5 | **Many per-app options are only in config.json** (`tagPrefix`, installer kind/args, `detect`, `process`). The UI sends users to a hand-edited JSON file. | Error prevention |
| U6 | **Settings are a collapsible at the bottom of the page.** Global preferences, category management and the token are mixed together, each with its own Save button and different save behaviour (some save on change, some on click). | Consistency and standards |
| U7 | **Destructive and blocking confirmations use `confirm()`.** Stop tracking is a modal with no undo; removing a category is the same. | User control and freedom |
| U8 | **"Update all" includes apps that aren't installed or checked.** It runs `runBatch(config.repos)`, which installs anything not yet installed. The label promises "update". | Match expectations; error prevention |
| U9 | **Type surprises arrive after the fact.** You learn an app is installer-only on the first check (retype). Adding an app never shows what will be downloaded. | Error prevention |
| U10 | **No release notes.** "Update available 1.4 → 1.5" with no way to see what changed except opening the browser. | Help users decide |
| U11 | **No way to skip a version or pause an app.** With many repos, a noisy app that releases daily stays in "Update all" forever. | Flexibility |
| U12 | Scan/Browse catalog opens a **separate window** with its own selection model. | Consistency |
| U13 | **Accessibility gaps:** div-grid table with no table roles, reordering by mouse drag only, no keyboard shortcuts, status shown by colour dot plus a truncated label. | WCAG 2.1.1 Keyboard, 1.3.1 Info and Relationships |
| U14 | **Quota is invisible** until you open Settings, but it is the most common cause of mass failure. | Visibility of system status |
| U15 | **Config backups never expire.** Every save (including each drag reorder) writes a timestamped `.bak`; the real config folder has 33 of them. | Hygiene |

---

## 4. The redesigned experience

### 4.1 Principles

1. **Never block.** Every operation is a background job attached to its row. Only the
   specific app being installed is locked, and only its install-affecting fields.
2. **Show what you know, then refresh.** Launch shows the last known state with its age
   ("checked 3 h ago"), then refreshes in place.
3. **Tell the user before, not after.** Adding an app previews the version, the file and
   the type. Updates show their release notes.
4. **Every message has a home.** Row status for that row, a toast for the batch result,
   the Activity log for history. Nothing is overwritten.
5. **Undo over confirm.** Reversible actions happen at once and offer Undo. Confirmation
   is kept for real loss, such as force-closing an app.

### 4.2 Layout

```
┌──────────────────────────────────────────────────────────────────────────────────────┐
│ Molt          [ Search apps…   Ctrl+F ]     [All 23][Updates 4][Failed 1][Not installed]│
│                                                    [⟳ Check all]  [⬇ Update 4]  [⚙]  │
├───────────────┬──────────────────────────────────────────────────┬───────────────────┤
│ LIBRARY       │ ☐ App              Current   Available  Status    │  ShareX           │
│ ▸ All     23  │ ☐ ShareX ⓟ         16.1.0    17.0.0  ● Update ⬇   │  ShareX/ShareX    │
│ ▸ Updates  4  │ ☐ deskflow ⓟ       1.20.1    1.20.1  ● Up to date │  Portable · Tools │
│ ▸ Failed   1  │ ☐ obs-studio ⓘ     31.0.2    —       ◌ Checking…  │                   │
│ CATEGORIES    │ ☐ Bitwarden ⓘ      2025.1    2025.2  ▰▰▰▱ 62%     │  16.1.0 → 17.0.0  │
│ ▸ Games    5  │   …virtualized; scales to hundreds of rows…        │  [Update] [⋯]     │
│ ▸ Tools   12  │                                                    │  ── What's new ── │
│ ▸ Media    6  │                                                    │  • Added …        │
│ + Category    │                                                    │  ── Download ──── │
│               │                                                    │  ShareX-17.0-…zip │
│ [+ Add app]   │                                                    │  automatic · Edit │
├───────────────┴──────────────────────────────────────────────────┴───────────────────┤
│ 2 running · 1 queued  [Cancel]     GitHub 4,812/5,000 left     Checked 2 min ago  ⓘ log│
└──────────────────────────────────────────────────────────────────────────────────────┘
```

- **Sidebar (library).** Smart views (All, Updates, Failed, Not installed, Skipped)
  and categories with counts. Drag rows onto a category to move them, which replaces the
  "Move to …" menu items (U4). Category create, rename and folder live here (U6).
- **Toolbar.** Search, filter chips and the two batch actions. **Update N** names its
  count and covers only apps with a known update (U8). Installing apps that are not yet
  installed is a separate, explicit choice: "Install 2 not-installed apps".
- **Table.** Virtualized, sortable columns (name, owner, status, release date), selection
  with Shift/Ctrl-click and keyboard. The type shows as a small badge, not a column. Each
  row has inline progress (a bar during download, not a whole-list re-render) and one
  primary action.
- **Details pane.** Opens on selection and can be collapsed. It holds everything about
  one app: versions, **release notes** (rendered Markdown) (U10), the chosen download
  with **Change…** (the asset chooser), folder, category, beta toggle, and an
  **Advanced** disclosure exposing `tagPrefix`, installer kind/args and the detect/process
  names (U5). Editing happens here, **in place**, and saves as you go. That removes the
  Add/Edit confusion (U2). It also has the per-app history from the Activity log.
- **Status bar.** Running and queued jobs with Cancel, GitHub quota always visible (U14),
  last check time, and a link to the Activity log.

### 4.3 Key flows

**Add app (Ctrl+N, or paste a GitHub URL anywhere in the window).** This is a sheet with
three tabs: *From URL*, *Known apps*, *Scan this PC*. It replaces the separate scan
window (U12). On *From URL*, a debounced lookup starts as soon as the text parses as
`owner/repo` and shows:

```
  ShareX/ShareX — latest 17.0.0 (3 days ago)
  ✓ Portable:  ShareX-17.0.0-portable.zip (12.4 MB)
  ✓ Installer: ShareX-17.0.0-setup.exe
  Folder: C:\PortableApps\ShareX          [Change…]   Category: [Tools ▾]   ☐ Beta
                                                    [Cancel]  [Add]  [Add & install]
```

The type picker is disabled for a type the project doesn't publish, so the retype
surprise (U9) can't happen at add time. The retype safety net stays for releases that
change later.

**Check all.** Every row switches to *Checking…* together and resolves independently
as results arrive, in under a few seconds (§5.3). The user can keep editing while it runs.

**Update.** The row shows a queued → downloading % → verifying → installing → done
pipeline. Up to 3 downloads run in parallel; installs are serialized only where the OS
requires it (§5.3). Failure leaves an actionable row state (*Retry*, *Close app &
retry*, *Choose download…*) and a full entry in Activity.

**Skip / pause.** "Skip 17.0.0" keeps the app quiet until a newer release; "Pause
updates" excludes it from Update N (U11). Both show in a *Skipped* smart view so nothing
silently disappears.

**Stop tracking.** Removes the row immediately with a toast: "Stopped tracking ShareX
(files kept) — Undo" (U7).

### 4.4 Feedback model

| Where | What | Lifetime |
|---|---|---|
| Row status | That app's current phase or result; full reason in the details pane | until next action |
| Toast | Batch outcome: "4 updated, 1 failed — View" | 6 s, or until dismissed |
| Activity log | Every job, with timestamps, versions, chosen asset, verification method and full errors (copyable) | persisted, last 500 entries |
| Banner | Only for Molt's own update and for state needing action (quota exhausted, portable folder unset) | until resolved/dismissed |

Retype notices, chooser prompts and rate-limit stops are reported in all three places
that fit: row, toast and Activity. They never become a concatenated sentence.

### 4.5 Keyboard and accessibility

- `Ctrl+F` search · `Ctrl+N` add · `Ctrl+R` check all · `Ctrl+U` update N · `Enter`
  details · `Space` select · `Del` stop tracking (with undo) · `Alt+↑/↓` reorder ·
  `Ctrl+1…9` jump to category · `Esc` closes sheet or pane.
- Reordering and moving between categories also work from the keyboard and the context
  menu, not only by drag (U13).
- Real table semantics through the toolkit's accessibility tree (AccessKit). Status is
  never colour-only. Contrast meets WCAG AA in both themes. Respects reduced-motion.
- Light and dark themes following the OS. Molt gets its own visual identity (WP-U2).
  git-updater's amber-on-dark look is a starting reference, not a constraint.

### 4.6 First run

1. Welcome screen: "Molt keeps apps up to date from their GitHub releases."
2. If a git-updater config is found in its usual location: **"Import your 23 apps from
   git-updater?"** with a preview of the apps and categories (§5.4). Otherwise choose
   a portable apps folder.
3. Optional: add a GitHub token (explains the 60/h vs 5,000/h limit).
4. Land on the main window with known state, and offer *Check all*.

### 4.7 Copy

Keep git-updater's voice: plain and specific, saying the consequence ("installs alongside any
existing copy", "will ask for authorization"). Short messages go in rows and toasts; the
explanation lives in the details pane and Activity. A UX-writing pass is its own work
package (WP-U3).

---

## 5. Rust architecture

### 5.1 Workspace

```
molt-updater/                new standalone repository (D4)
  Cargo.toml                 workspace
  crates/
    molt-core/       pure, no IO: models, config schema+validation, version compare and
                     alignment, asset tables + scoring + patterns, retype decision,
                     relocation planning, summary building. Port of core.js,
                     platform/assets.js, platform/appfilter.js. #![forbid(unsafe_code)].
    molt-store/      config / state / window-state / activity log; atomic writes, backup
                     rotation (keep 10), cross-process lock between GUI and CLI, paths,
                     env overrides, token in the OS keyring.
    molt-import/     one-time import of a git-updater config + state (§5.4).
    molt-github/     release client: latest / prerelease / tagPrefix paging, repo-missing
                     check, ETag cache, rate-limit tracker, download with progress,
                     digest + checksums-file verification.
    molt-platform/   trait Platform { installed_apps, running, close, launch,
                     open_installer, extract_bundle, verify_bundle, … } + win / mac /
                     linux impls. Every parser is a pure fn(&str) -> Vec<Record>, so the
                     whole matrix tests from any host.
    molt-install/    archive extraction (zip with modes, tar.{gz,xz,bz2} with modes and
                     symlinks, 7z, AppImage), installer-kind sniffing from bytes,
                     silent-install argv, transactional portable swap, carry-over,
                     rename-with-retry, relocations.
    molt-engine/     the orchestrator: job scheduler, per-app state machine, inventory
                     cache, event stream, cancellation, self-update. Async (tokio).
    molt-catalog/    known-apps data + matching (catalog.js) in an embedded data file,
                     so adding an app is data-only.
  apps/
    molt-updater/    GUI binary (`molt-updater`, "Molt Updater" in menus and the dock)
    molt-cli/        headless CLI binary `molt` + JSON-lines event protocol
  tools/
    fixture-export/  Node script run against git-updater @ e91c02d (WP-F1)
  fixtures/          golden fixtures it produced, committed
```

Crate names are internal and not published to crates.io (`molt` is taken there; see §12).

Dependency direction: `core` ← `store`, `github`, `platform`, `install` ← `engine` ←
apps. `molt-core` must stay IO-free, so the asset and version logic is testable for any
platform from any host, as today.

### 5.2 Key crates

| Need | Choice | Notes |
|---|---|---|
| Async runtime | `tokio` (multi-thread) | engine only; GUI talks to it over channels |
| HTTP | `reqwest` + `rustls` + **`rustls-platform-verifier`**, `.http1_only()` | OS trust store (TLS-inspecting EDR works) and HTTP/1.1 (FortiGate h2 mangling), the same two lessons as today. **System proxy/PAC is a gap; see R2.** |
| JSON | `serde`, `serde_json` | config round-trips unknown fields (`#[serde(flatten)] extra`) so hand-edits survive; a `version` field allows future migrations |
| Hashing | `sha2` | sha256/sha512 |
| Archives | `zip`, `tar`, `flate2`, `xz2`, `bzip2`, `sevenz-rust2` | modes/symlinks preserved explicitly; port of tar.js tests applies |
| Windows | `winreg` (read the uninstall hives directly, no `reg.exe`), `windows` (process list, WM_CLOSE, ShellExecuteW for UAC) | faster and fewer subprocesses, which suits EDR |
| macOS | `plist` (read Info.plist directly, no `system_profiler` on the hot path); `hdiutil`/`ditto`/`codesign`/`installer` stay as argv subprocesses | system_profiler kept only for Scan |
| Linux | parse `/var/lib/dpkg/status` directly; `rpm -qa --qf`, `flatpak list`, `snap list` as argv subprocesses | |
| Processes | `sysinfo` | cross-platform running check |
| Secrets | `keyring` | Credential Manager / Keychain / Secret Service |
| Paths | `directories` | Molt's own folders (§12): `%APPDATA%\Molt Updater`, `~/Library/Application Support/Molt Updater`, `~/.config/molt-updater` (data: `%LOCALAPPDATA%\Molt Updater`, `~/.local/share/molt-updater`) |
| Logging | `tracing` + `tracing-appender` | `logs/` under the config folder |
| Patterns | `globset`, `regex` | asset patterns |
| Markdown | `pulldown-cmark` | release notes into the GUI's rich text |
| GUI | **Slint** (recommended, see D1) | |

### 5.3 Engine concurrency model (fixes P1–P6)

```
GUI thread ──Command──▶ Engine (tokio) ──Event──▶ GUI (applied as model diffs)
                         │
                         ├─ InventoryCache   one scan per batch; single-flight;
                         │                   invalidated per app after its install,
                         │                   not globally; scan runs at launch in the
                         │                   background
                         ├─ ReleaseCache     ETag + body on disk; 304s are free with a token (P8)
                         ├─ Scheduler
                         │    net semaphore      8 concurrent API calls
                         │    download semaphore 3 concurrent downloads
                         │    install lane       Windows: 1 for msiexec (global MSI mutex),
                         │                       1 for other installers; portable swaps
                         │                       parallel across distinct dirs
                         │                       mac/linux: pkg/deb/rpm serialized
                         └─ per-app Job      state machine, CancellationToken, owns a
                                             snapshot of the app's config at start
```

- **Commands**: `Check(keys)`, `Update(keys, force)`, `Cancel(job)`, `EditApp(key,
  patch)`, `Reorder`, `AddApp`, `Validate(owner/repo)` (preview for the Add sheet),
  `AssetChoices(key)`, `CloseApp`, `SelfUpdate…`.
- **Events**: `AppState(key, state)`, `Progress(key, phase, bytes, total)`, `Toast`,
  `Activity(entry)`, `Quota(remaining, limit, reset)`, `ConfigChanged`. Progress is
  coalesced to about 10 Hz per row.
- **Per-app locking**: editing an app whose job is *installing* is refused for
  install-affecting fields only (folder, type, category); notes and beta can still
  change. Every other app is unaffected. Relocations take that app's lock.
- **Rate limit**: the tracker reads `X-RateLimit-Remaining`/`Reset`. When quota hits zero,
  queued checks **pause with a countdown** in the status bar instead of all failing,
  which keeps the spirit of `stopRun` (don't burn quota) without the mass failure.
- **Optional (D6)**: with a token, use one GitHub GraphQL query to fetch the latest release
  for 50 repos at once. ETag REST alone probably makes this unnecessary; measure first.
- **Persisted last-check cache** (`check-cache.json`): latest tag, asset, release notes
  and checked-at time per app, so launch shows known state at once (P7).
- **Interactive installers** (P6): poll only that app's inventory entry (Windows: one
  registry key subtree; Linux: one package query) with backoff, not a full scan.

### 5.4 Molt's data and the git-updater import

**Molt's own data.** Molt has its own config folder (§5.2) and its own schema, versioned
from day one (`"version": 1`). It is free to differ from git-updater's: the schema keeps
the same concepts (§2), adds `skipVersion` and `paused` per app, and can rename
or restructure where git-updater's shape was awkward (decided in WP-O1). Molt never
writes to git-updater's folders.

**Import from git-updater** (WP-S21, first-run and Settings → Import):

- Looks for git-updater's `config.json` in its documented locations (and honours
  `GITUPDATER_CONFIG`/`_CONFIG_DIR`), or lets the user pick the file.
- Shows a preview: apps, categories, folders, and any entries that can't be imported
  with the reason (for example, an unknown category).
- Brings across: `portableRoot`, categories, every app with all its per-app options, the
  `checkOnOpen` preference, and from `state.json` each portable app's **installed
  version and tag**. Without these, portable apps would show as "Unknown" until updated
  again, because the portable version comes only from that record.
- **Does not move or touch any installed files.** Portable apps stay where they are and
  Molt manages them in place.
- Doesn't bring across: the GitHub token (Electron's `safeStorage` blob can't be read
  outside Chromium, so the user re-enters it in the same first-run step), window state,
  backups or logs.
- Read-only towards git-updater. The user can uninstall git-updater afterwards, and the
  wizard says so.
- Re-runnable: a second import merges by `owner/repo#type` and skips apps already present.

**Running both at once** is unsupported. Molt doesn't share git-updater's lock. If both
manage the same portable folder, the last one to update an app wins and the other shows
a stale version. The import wizard warns about this.

Release sources: `molt-github` implements a `ReleaseSource` trait so another forge can be
added later without touching the engine.

### 5.5 Self-update

| OS | Mechanism |
|---|---|
| Windows | Reuse git-updater's proven launcher + `app-<version>` layout. The launcher is a ~1 MB Rust stub (git-updater's is a whole Electron copy, ~270 MB). Same `--wait-pid` and `last-apply.json` contract, the same long-retry-then-copy move, and the same cleanup. |
| Linux tarball | Same as Windows. |
| Linux AppImage | Replace the AppImage file atomically (rename over) after verify; the running image keeps its mount. Port the fixed logic from `755649b`. |
| macOS | No Squirrel.Mac in Rust. Proposed: download and verify the signed+notarized zip, `ditto` it into a staging dir **outside** the bundle, then spawn the **new** bundle's binary in `--finish-update --wait-pid N --target "/Applications/Molt Updater.app"` mode. It waits, swaps the bundles by rename (old one parked, then removed), verifies `codesign --test-requirement==notarized`, rolls back on failure and relaunches. The helper never runs from inside the thing it replaces. **Needs Opus design plus on-device measurement (WP-O6).** |

Molt self-updates only from its own repository's releases. Release manifests: publish
`SHA256SUMS` with every release, so self-update verifies the same way tracked apps do.
Because Molt is a fresh install, there's no upgrade path from git-updater builds to
design or test.

### 5.6 CLI and embedding (optional)

`molt-cli` covers `bin/watch.js`'s verbs (`check`, `update`, `list-assets`) plus
`--json`, which emits one JSON event per line (the same `Event` enum the GUI consumes).
That gives other programs a stable way to drive Molt. For example, open-quake could spawn
the CLI and show its events instead of copying an engine's source code. **No host
integration is in v1's scope.** The JSON protocol is documented and versioned so one can
be added later without engine changes.

### 5.7 Packaging and CI

- `cargo-dist` or a hand-written GitHub Actions matrix (D5): Windows x64/arm64 zip,
  macOS arm64 dmg+zip (signed, notarized, **verified with `codesign
  --test-requirement==notarized`**, which keeps today's refusal to ship unnotarized), Linux
  x64/arm64 tarball + AppImage.
- Windows signing: Azure Trusted Signing as a CI step (git-updater's `sign.js` shows the
  SignTool + dlib invocation; a new certificate profile may be needed for the Molt
  publisher name), verified with `signtool verify /pa`.
- macOS: bundle ID `io.github.playingkarrde.moltupdater` (§12), so Molt and
  git-updater never collide in Keychain, Gatekeeper or preferences.
- Expected size: about 10–20 MB per platform, against about 150 MB for git-updater.

---

## 6. Decisions to make (Opus-owned, early)

| ID | Decision | Recommendation | Why |
|---|---|---|---|
| D1 | GUI toolkit | **Decided 2026-12-10: Slint** (`docs/decisions/D1-gui-toolkit.md`) | Measured in WP-O2: only Slint exposes the UI to screen readers (iced has no accessibility support, so it is not a fallback); virtualized `ListView`, Fluent/Cupertino styles, per-row model updates. Royalty-free licence 2.0 fits an MIT app: show `AboutSlint` in the About dialog and the "Made with Slint" badge on the download page. Gaps for O7/U4: no table/row/cell roles, `StyledText` needs explicit accessibility labels. |
| D2 | Windows self-update | Keep the launcher model | Proven against EDR; the cost argument (270 MB launcher) disappears. |
| D3 | macOS self-update | New-bundle-as-helper swap (§5.5) | Needs measurement on a real notarized build. |
| D4 | Repo layout | **Decided:** a new standalone repository (`PlayingKarrde/molt-updater`) with a fresh history. git-updater is referenced only at a pinned commit by the fixture exporter. | git-updater is a fork with its own lineage; Molt is a new product, not a continuation. |
| D5 | Release tooling | Hand-written Actions matrix | Notarization and signing traps are easier to control by hand than through cargo-dist's abstractions. |
| D6 | GraphQL batching | Defer; measure ETag REST first | Simplicity. |
| D7 | Process model | Single process; engine on tokio threads | No IPC needed in-app; the CLI gives external hosts a protocol. |
| D8 | Departures from git-updater's behaviour | **Decided 2026-12-10** (`docs/decisions/D8-parity-deviations.md`): eight fixes (crashes, duplicates, `undefined` text, host-dependent inputs, big version numbers, git-for-windows rebuilds, mutation, `null/x`), five behaviours kept as-is | Fixtures record what git-updater does; this lists the only deliberate exceptions. |

---

## 7. Phases

| Phase | Outcome | Exit gate (Opus review) |
|---|---|---|
| **0. Foundations** | Decisions D1–D7, crate API contracts (traits, Command/Event enums, model types), golden fixtures exported from JS, UX spec with mockups | Contracts compile as stubs; fixtures committed; UX spec signed off by you |
| **1. Pure core** | `molt-core`, `molt-catalog`, all pure platform parsers, passing the golden fixtures | 100% fixture parity; JS tests ported |
| **2. IO layers** | `molt-store`, `molt-github`, `molt-platform` impls, `molt-install` | Real downloads verified; transactional swap tests incl. crash simulation; tests run on all 3 OSes in CI |
| **3. Engine + CLI** | Scheduler, caches, jobs, events; `molt-cli` at parity with `bin/watch.js` | CLI `check` over the real 23-repo config in < 5 s warm; `update --dry-run` matches the JS output |
| **4. GUI** | All screens from the UX spec wired to the engine | Usability pass on the real config; nothing blocks during *Update N* |
| **5. Self-update, import, packaging** | Signed, notarized builds; self-update on all 3 OSes; git-updater import | Molt 0.x → 0.y self-update tested on each OS; import of the real 23-repo config shows correct current versions without touching any files |
| **6. Beta and 1.0** | Public beta from Molt's own releases; docs written | Two weeks of beta with no data-loss bugs |

**A lighter process from Phase 4 on** (agreed 2026-12-24). The window is built roughly, tried
by Seth, then adjusted. The Phase 4 work packages below are a checklist, not separate briefs
with gates, and UI code gets tests only where they earn their place. Code that installs,
replaces or deletes things, including self-update, keeps the strict approach: failing test
first, crash cases, review.

**Retiring git-updater** happens once Molt 1.0 is out, outside this plan's work packages:
a final README note on the fork pointing to Molt, then archive the repo. git-updater
gets no bridge release and no further fixes, because Molt is installed fresh and imports
the config.

---

## 8. Delegation plan

### 8.1 Model assignment rule

- **Sonnet, high effort**: the task has a precise spec and a mechanical check. That
  includes porting a JS module whose behaviour is pinned by fixtures and tests, building a
  screen from a finished spec, wiring CI, or writing parsers.
- **Opus**: anything needing judgement, design or investigation. That covers API and
  architecture design, UX and visual design, concurrency and transactional correctness,
  OS behaviour that must be **measured** (macOS, EDR), self-update, ambiguous parity
  questions, and every phase-gate review.
- **Escalation**: a Sonnet agent that hits ambiguity (the spec and the JS disagree, a test
  can't be ported faithfully, or a platform behaviour is unclear) **stops and reports**
  instead of guessing. The coordinator (Opus) decides, then resumes or reassigns it.

When spawning: Sonnet packages use `model: "sonnet", effort: "high"`; Opus packages use
`model: "opus"`. Packages with no dependency between them run in parallel, each in its own
worktree (`isolation: "worktree"`) because they touch separate crates.

### 8.2 Rules every agent brief includes

Copy these into every brief. They come from INTERNALS.md "Checking a change actually
works", where most of the port's defects were found:

1. **git-updater @ `e91c02d` and the golden fixtures are the spec** for every behaviour in §2.
   Port behaviour, not structure. Where they disagree, stop and report. The only accepted
   departures from the fixtures are listed in `docs/decisions/D8-parity-deviations.md`. Where this plan
   deliberately changes a behaviour (the UX in §4, Molt's schema), the plan wins.
2. **Revert the fix and expect red.** For every test written to prove a behaviour, show
   that breaking the behaviour makes that exact test fail.
3. **Pin test inputs; never widen an expectation.** Platform, arch and OS-release are
   explicit parameters, never read from the host in a test. An empty-collection assertion
   that passes vacuously is a bug.
4. **Quote the commit SHA you measured at.**
5. Stay inside the named crate(s). Changing another crate's public API requires escalation.
6. `cargo clippy -D warnings`, `cargo fmt`, and `cargo test` on the touched crates before reporting.
7. Report: what was done, what was **not** done, any deviation from the JS, and the tests proving each parity item from §2.

### 8.3 Work packages

Legend: **S** = Sonnet (high effort), **O** = Opus. "Needs" = packages that must land first.

#### Phase 0: Foundations

| WP | Model | Task | Needs | Done when |
|---|---|---|---|---|
| O0 | **O** | **Repository bootstrap.** Set up the `molt-updater` repo: workspace skeleton, licence, README stub, CI running fmt/clippy/test on Windows, macOS, Ubuntu, Fedora, branch protection, and `docs/PLAN.md` (this file). Apply the identifiers in §12. | — | Empty workspace green on all 4 runners |
| O1 | **O** | **Architecture and contracts.** Crate boundaries, `Platform`/`ReleaseSource` traits, model types, `Command`/`Event` enums, error taxonomy (including `chooseAsset`, `rateLimited`, `badToken`, `running`), **Molt config schema v1** (what keeps git-updater's shape and what changes) with unknown-field preservation, and the JSON-lines event protocol. Stubs compile. | O0 | `cargo check` passes; a one-page ARCHITECTURE.md explains each contract and the schema |
| O2 | **O** | **Toolkit spike (D1).** Build the main table (500 fake rows, live progress at 10 Hz, sidebar, details pane, keyboard nav, screen reader smoke test) in Slint and iced, 1 day each. Recommend one, with measurements and the licence check. | O0 | Decision recorded with frame timings and an a11y check |
| U1 | **O** | **UX spec.** Turn §4 into screen-by-screen specs: every row state × action, empty and error states, first run and the import wizard (§4.6, §5.4), the Add sheet, details pane, Activity, Settings, keyboard map. Include wireframes (Figma, or SVG in the repo). | — | Signed off by you; detailed enough that a Sonnet agent needs no design decisions |
| U2 | **O** | **Molt identity and visual design system.** Logo/app icon (the moulting-shell idea), tokens (colour light/dark, type scale, spacing, radii), status iconography, motion and reduced-motion rules, all AA-contrast checked. Expressed as a Slint (or iced) theme module. | U1, O2 | Theme module + reference screen |
| F1 | **S** | **Golden fixture exporter.** A Node script in `tools/fixture-export/` that clones git-updater at the pinned commit `e91c02d` into a scratch dir, `npm ci`s it, and drives its JS functions (`core.cmpVersion`, `alignInstalledVersion`, `normTag`, `pickAsset`/`resolveAsset` across all platforms and arches, `assetPatternFor`, pattern matching, `retypeIfUnavailable`, `planRelocations`, `validateConfig`, `nameMatches`/`tokenRuns`, every platform parser, catalog filtering) over a corpus taken from the existing tests plus real release asset lists, and writes JSON fixtures into `fixtures/`. It also copies the reference test files' case lists for porting. | O0 | Fixtures cover every exported pure function; the script is re-runnable and refuses any other commit |

#### Phase 1: Pure core (parallel after O1 + F1)

| WP | Model | Task | Needs | Done when |
|---|---|---|---|---|
| S1 | **S** | `molt-core` versions: `cmpVersion`, `normTag`, `alignInstalledVersion`, tag-identity rule. | O1, F1 | All version fixtures pass |
| S2 | **S** | `molt-core` assets: port `platform/assets.js` tables, `appfilter.js`, scoring, `pickAsset`, `resolveAsset` (flavour, osRelease), `assetPatternFor`, glob/regex matching, `chooseAsset` errors. | O1, F1 | All asset fixtures pass on every platform from a Linux host |
| S3 | **S** | `molt-core` config: validation, categories, `portableRootFor`, `resolvePortableDir`, `defaultPortableDir`, `planRelocations`, `buildSummary`, retype decision (pure part). | O1, F1 | Fixtures and ported `core/categories/retype/rename` tests pass |
| S4 | **S** | Pure platform parsers: Windows registry hive records (now from `winreg` values, so build a parser for the struct plus a compat parser for `reg query` text used in fixtures), tasklist; macOS system_profiler JSON and Info.plist; Linux dpkg status, rpm, flatpak, snap, ps, os-release. Plus `nameMatches`/`tokenRuns`. | O1, F1 | `platform`, `detect`, `pickplatform`, `pickwindows` fixtures pass |
| S5 | **S** | `molt-catalog`: convert `catalog.js` to an embedded data file; matching and platform filtering. | O1, F1 | `catalog` fixtures pass; entry count equals the JS count |
| R1 | **O** | **Phase 1 gate review.** Spot-revert check on a sample of tests per WP; audit for vacuous assertions and host leakage (`hostindependence` equivalent). | S1–S5 | Gate passed or issues sent back |

#### Phase 2: IO layers (parallel after Phase 1)

| WP | Model | Task | Needs | Done when |
|---|---|---|---|---|
| S6 | **S** | `molt-store`: Molt paths + `MOLT_*` env overrides, schema-v1 config/state with atomic writes, backup rotation (keep 10), GUI/CLI cross-process lock, window state, activity log (ring of 500), check-cache, keyring token. | R1 | Round-trip preserves unknown fields; lock tested with two real processes; no file is written outside Molt's folders |
| S21 | **S** | `molt-import`: find a git-updater config (default locations + `GITUPDATER_*` env + picked file), parse its config and `state.json`, map them to Molt schema v1, produce a preview (importable apps, skipped entries with reasons), merge by `owner/repo#type` on re-run, never write to the source. Port the relevant parts of `validateConfig` for reading. | R1, O1 | Imports the real 23-repo config (a copy) with correct portable versions; fixture tests for every skip reason; a test proves the source folder is byte-identical afterwards |
| S7 | **S** | `molt-github`: latest/prerelease/tagPrefix, repo-missing 404 split, rate-limit tracking, ETag disk cache, streaming download with progress and cancellation, digest + checksums-file verify (sha256/sha512). Uses `rustls-platform-verifier`, `http1_only`. | R1 | Ported `github.test.js` passes against a mock server; a live smoke test against 3 real repos |
| S8 | **S** | `molt-install` archives: zip with mode re-apply, tar.{gz,xz,bz2} with modes+symlinks (port `tar.js` tests), 7z, AppImage chmod, `stripDirs` with the `.app` stop rule, installer-kind sniffing from bytes, silent-install argv per kind. | R1 | `extract`, `macextract` (pure parts) and `hardening` tests ported and passing |
| O3 | **O** | `molt-install` **transactional portable swap**: stage/park/swap/restore, carry-over (never inside a bundle), rename-with-retry, crash recovery on next start, relocations (all-or-nothing). Correctness-critical, so it needs fault-injection design. | R1 | Fault-injection tests: kill at each step, then recover to the old or new version, never neither |
| S9 | **S** | `molt-platform` Windows impl: `winreg` inventory (HKLM, HKLM\WOW6432Node, HKCU), process list, WM_CLOSE then terminate, ShellExecute for UAC installers, msiexec/NSIS/Inno invocation. | S4, O1 | Runs on a Windows CI runner; inventory parity with `reg query` output on the same machine |
| S10 | **S** | `molt-platform` Linux impl: dpkg status file, rpm/flatpak/snap subprocesses (argv only), processes, signals, xdg-open/launch. | S4, O1 | Runs on Ubuntu + Fedora CI runners |
| O4 | **O** | `molt-platform` macOS impl: Info.plist scan (fast path) + system_profiler (Scan), hdiutil attach/detach including SLA dmgs, ditto, differential `codesign --verify --strict` + rollback, `.pkg`-in-dmg refusal, quarantine untouched. **Behaviour must be measured on a real Mac**, following INTERNALS' measured-vs-reasoned rule. | S4, S8, O3 | The macOS checks in INTERNALS reproduced with real vendor images |
| R2 | **O** | Phase 2 gate review. | S6–S10, O3, O4 | |

##### Carry-forward from R2

The Phase 2 gate review (R2: PASS WITH FIXES) found items that belong to later work packages.
The fixes that were in Phase 2's own crates (F1–F9, F11, F13) landed on `phase2-integration`
with the review. What follows is for O4, O5 and later agents: read it before starting.

**O4 (macOS) must pick up** (done, except the last check of `system-proxy`; see STATUS)

*Process safety:*
- Refuse pid 0, pid 1 and Molt's own pid, and guard against pid reuse (F5). The trait now
  takes the listed `ProcessRecord`: `signal_process(&ProcessRecord, force)`, and
  `ProcessRecord::started_at` is the start time to compare with the live process. Fill it
  when listing, compare it before signalling, and treat a mismatch as "already gone" (D8-F22).

*`open` and system tools:*
- `open` accepts only http(s) and existing paths, and never an option-like target; put `--` before the target or refuse a leading `-`. The shared rule is `molt_platform::open_target::check_open_target`, which Windows and Linux already use.
- Run `hdiutil`, `ditto`, `codesign`, `installer` and `open` by absolute path, as argv arrays.
- Refuse to start anything under `$TMPDIR` (`/var/folders/...`) or `/tmp`, after canonicalizing.

*Extraction and the swap:*
- `extract_bundle` writes only into the stage it is given, beside the app, and detaches hdiutil on every path.
- Every macOS zip goes through ditto, or bundle symlinks become files.
- `verify_bundle` must not return `Err` for ordinary outcomes ("not signed", a timeout). An error from the "after" check now rolls the update back, so a spurious one would block every update of that app.
- Confirm carry-over is skipped when the app folder is the `.app`.
- macOS CI must prove:
  - the case-only name collision in carry-over (`Config.ini` vs `config.ini`, now that F3 has landed: `copy_tree` refuses to overwrite, and `carry_over` falls back to `copy_file` so the user's file wins, as before);
  - that `hard_link` follows symlinks (covered by the new test);
  - that `copy_link` works.

*Installers, arch and proxy:*
- Any `installer -pkg` failure sets `needs_elevation`.
- Use the build arch, so an x64 build under Rosetta keeps asking for x64 assets.
- Check `system-proxy` on a real Mac.

*Wiring:*
- `Native` for macOS was a stub in `crates/molt-platform/src/lib.rs`; it is now `MacPlatform`.

**O5 (engine) must pick up**

*Startup and locking:*
- Add a journal folder to molt-store's paths (`<data>/journal`), shared by the GUI and the CLI.
- **High if missed:** run `recover_all`, then `recover_relocation`, then `cleanup_leftovers` (once per distinct parent folder), all under the update lock. `begin()`'s `recover()` must also run under the lock, or the GUI starting up will roll back a swap the CLI has in flight.
- A journal from a newer Molt makes `recover` (and so `begin`) return `Err` and is never cleared, and `cleanup_leftovers` prunes no `.molt-stage-*` while one exists (D9, R2 F4). Show that app as "needs a newer Molt" rather than retrying.
- Remove `*.tmp-*` leftovers at startup (F12).

*Config:*
- Run `validate` after load and before every save, and report `NoPortableFolder` per app.
- Never save over a config that failed to load.
- Lock config saves between the GUI and the CLI, or use compare-and-swap.

*Relocations:*
- `saved_folder_of` must resolve folders exactly as `plan_relocations` built them.
- Commit or undo a relocation straight after the config save, and start no swap while one is pending.

*Releases and downloads:*
- Wire D8-F18: use the checksums file when an asset has no usable digest.
- Produce `OnlyPrereleases`, or remove it.
- Download under Molt's data folder, never system temp.

*Installers:*
- Keep the `interactive(asset.name)` condition on 1603 and elevation.
- Retry with `open_installer_elevated`.
- Pass the 10-minute timeout.
- `installer_command` uses bare program names, so `run` resolves them to system paths.
- A dropped `run` future on Windows doesn't stop the installer.

*Processes and state:*
- Pass the `ProcessRecord` from `running_processes` to `signal_process` unchanged, so its `started_at` reaches the check (F5). A record you build yourself has no start time and is signalled by pid alone.
- Save the state record after `install_portable` returns.
- Use molt-store's own backup policy, not `prune`'s default.

*Before the import ships, and in the Add sheet:*
- F2 is fixed (`ImportedApp::source_dir`, pinned in `apply`); keep the import wizard calling `apply`, not its own merge.
- Reject `/` and `#` in the Add sheet (the config now refuses them too, `ConfigProblem::InvalidOwnerOrRepo`).

**F12 (LOW; the engine's job): atomic-write temp files are never cleaned up.**
- **Where:** `crates/molt-store/src/fsutil.rs:35-63` names them `<file>.tmp-<pid>-<n>`.
- **What happens:** after a crash they pile up in the config folder.
- **Fix (O5 startup):** remove `*.tmp-*` siblings of Molt's own files in config_dir and data_dir.

#### Phase 3: Engine and CLI

| WP | Model | Task | Needs | Done when |
|---|---|---|---|---|
| O5 | **O** | `molt-engine`: scheduler (semaphores, install lanes), single-flight inventory cache with per-app invalidation, per-app job state machine + cancellation, per-app locking, rate-limit pause/countdown, retype persistence (`applyRetypes`), event coalescing, interactive-installer watcher. | R2 | Property tests: no two installs in one lane; cancel at any phase leaves a consistent state; 50-app check on a mock completes with exactly one inventory scan |
| S11 | **S** | `molt-cli`: `check`, `update [--dry-run] [--force] [--only]`, `list-assets`, `--json` event stream, exit codes. | O5 | Output matches `bin/watch.js` on the real config (`--dry-run`) |
| S12 | **S** | Benchmarks + perf CI: check time for 25/50/100 mocked repos, cold and warm (ETag), and inventory time per OS. | O5 | Numbers recorded in the PR; regression guard in CI |
| R3 | **O** | Phase 3 gate review, including a live run of CLI `update` on throwaway portable apps on all 3 OSes. | S11, S12 | |

#### Phase 4: GUI (after O2, U1, U2, O5)

| WP | Model | Task | Needs | Done when |
|---|---|---|---|---|
| O7 | **O** | **GUI shell and state bridge**: app model, engine-event → model-diff bridge (no full re-render), navigation, theme wiring, window-state persistence. Sets the pattern every screen follows. | O5, U2 | Main window with a live table driven by the engine |
| S13 | **S** | Table + toolbar + filter chips + search + sort + multi-select + inline progress + row primary action, per the U1 spec. | O7 | Every row state in the spec renders; keyboard map works |
| S14 | **S** | Sidebar: smart views, categories CRUD, drag-to-category and keyboard move, reorder (drag + `Alt+↑/↓`). | O7 | Spec checklist |
| S15 | **S** | Details pane: versions, release notes (Markdown), download chooser (port the chooser modal logic, including live pattern validation), folder/category/beta, Advanced overrides, per-app history. | O7 | Spec checklist; chooser parity with today |
| S16 | **S** | Add sheet: From URL with live preview, Known apps, Scan this PC (Windows/macOS only), paste-anywhere detection. | O7, S5 | Spec checklist |
| S17 | **S** | Settings view (including Import from git-updater), first-run flow and import wizard, status bar (quota, jobs, last checked), toasts, Activity log view, banners (self-update, folder unset). | O7, S21 | Spec checklist |
| U3 | **O** | **UX copy pass** across every string, plus a heuristic review of the built UI against U1–U15. Fixes go back as specific tickets. | S13–S17 | Copy doc + punch list closed |
| U4 | **O** | **Accessibility audit** (keyboard-only run, screen reader on Windows Narrator/NVDA + VoiceOver + Orca, contrast). | S13–S17 | AA issues fixed |

#### Phase 5: Self-update and packaging

| WP | Model | Task | Needs | Done when |
|---|---|---|---|---|
| S18 | **S** | Windows/Linux launcher stub + `app-<version>` layout, `--wait-pid`, `last-apply.json`, cleanup, long-retry-then-copy; AppImage replace path. Port `selfupdate.test.js` and `selfupdate-appimage.test.js`. | R3 | Ported tests pass; manual update between two local builds on each OS |
| O6 | **O** | **macOS self-update** (D3): design, implementation and on-device measurement, including rollback when the new bundle fails `--test-requirement==notarized`. | R3 | A notarized Molt 0.x on a real Mac self-updates to 0.y and relaunches; a deliberately broken 0.y is rolled back |
| S19 | **S** | CI release matrix: builds, Windows signing step, macOS sign + notarize + `--test-requirement==notarized` guard (fails the build if unnotarized, as today), SHA256SUMS, AppImage. | O6 (for mac specifics) | Tagged pre-release produces all artifacts; the guard is proven by a deliberate unnotarized run going red |
| S20 | **S** | Molt docs: README (including "Coming from git-updater?"), INTERNALS (carry over git-updater's measured macOS and EDR findings where still true, with attribution), RELEASING. | S19 | Reviewed by Opus |
| R4 | **O** | Final review + beta go/no-go. | all | |

### 8.4 Parallelism at a glance

```
Phase 0:  O0 ─┬─ O1 ── F1
              ├─ O2 ── U2
              └─ U1 ─┘
Phase 1:  S1 S2 S3 S4 S5 (parallel) ─ R1
Phase 2:  S6 S7 S8 S21 O3 S9 S10 (parallel) ─ O4 ─ R2
Phase 3:  O5 ─ S11 S12 ─ R3
Phase 4:  O7 ─ S13 S14 S15 S16 S17 (parallel) ─ U3 U4
Phase 5:  S18 O6 ─ S19 ─ S20 ─ R4
```

Of 38 packages, 22 are Sonnet and 16 are Opus. The Opus share is concentrated in Phase 0
(design) and in the correctness-critical engine, swap, macOS and self-update work.

---

## 9. Testing strategy

- **Golden fixtures (F1)** make parity mechanical for every pure function. They are
  pinned to git-updater `e91c02d` and never change unless Molt deliberately departs from
  a behaviour, which is recorded in the test.
- **Ported unit tests**: the 339 JS test cases are the inventory of bugs already found.
  Each is ported or explicitly retired with a reason.
- **Fault injection** for the portable swap and relocations (O3), and kill-at-every-step
  for self-update.
- **CI on real OSes**: Windows, macOS (arm64), Ubuntu, Fedora. Platform impls run only
  on their own OS; pure parsers run everywhere.
- **Import test**: import a copy of the real 23-repo git-updater config, then check that every
  app shows the same Current version git-updater showed.
- **Live smoke suite** (manual trigger, token required): check the imported 23-repo config,
  install and update 3 throwaway portable apps per OS.
- **Perf guard** (S12): check time and inventory-scan count are asserted, so P1 cannot
  come back.

---

## 10. Risks

| ID | Risk | Mitigation |
|---|---|---|
| R1 | macOS behaviour (Gatekeeper, codesign, quarantine) differs from assumptions | Measured-on-device rule; O4/O6 are Opus with a real Mac and real vendor images |
| R2 | **System proxy / PAC**: Electron's `net.fetch` used the OS proxy configuration; `reqwest` reads only env vars | Opus investigates during O1: read WinINet/macOS system proxy settings (e.g. a `sysproxy`-style crate); PAC support possibly out of scope. Document the gap if not closed. Corporate users are the ones who hit this. |
| R3 | GUI toolkit maturity (tables, a11y, IME) | O2 spike is a hard gate before any screen work |
| R4 | Users must re-enter their GitHub token | Part of the first-run step; the `GITHUB_TOKEN` env var still works |
| R5 | git-updater and Molt both managing the same portable folders | The import wizard warns; Settings explains that git-updater can be uninstalled after import |
| R6 | Search noise around the bare word "molt" (§12) | The full name "Molt Updater" is used everywhere public; "Molt" only as the in-app short form |
| R7 | Slint licence (if chosen) | Checked in O2; iced is the MIT fallback |

---

## 11. How to start

1. Create the empty `PlayingKarrde/molt-updater` repository (name settled in §12).
2. Review §3 and §4 and mark anything you disagree with. These choices shape every
   later package.
3. Run **O0**, then O1, O2 and U1 (Opus) in parallel, then F1 (Sonnet) once O1 lands.
4. After you sign off U1 and the D1 decision is made, Phases 1–2 run as wide parallel
   Sonnet batches with Opus gates between them.

---

## 12. Name: Molt Updater

**Decided 2026-12-10:** the product is **Molt Updater**; "Molt" is the short form used
inside the app and in casual copy. The full name is used wherever it's public (repo,
release titles, website), because the bare word "molt" is crowded (Moltbot/Moltbook,
MoltenVK, the `molt` Tcl crate).

### Identifiers

| What | Value |
|---|---|
| Display name | Molt Updater |
| Repository | `PlayingKarrde/molt-updater` |
| GUI executable | `molt-updater` (`molt-updater.exe`; `Molt Updater.app` on macOS) |
| CLI executable | `molt` |
| Config folder | `%APPDATA%\Molt Updater` · `~/Library/Application Support/Molt Updater` · `~/.config/molt-updater` |
| Data folder | `%LOCALAPPDATA%\Molt Updater` · same as config on macOS · `~/.local/share/molt-updater` |
| Env vars | `MOLT_CONFIG`, `MOLT_CONFIG_DIR`, `MOLT_DATA_DIR` |
| macOS bundle ID | `io.github.playingkarrde.moltupdater`. This is reverse-DNS on a domain you already control. Switch to your own domain if you register one **before the first release**: it can't change later without breaking Keychain and preferences continuity. |
| Release assets | `molt-updater-<version>-<os>-<arch>.<ext>` |
| Internal crates | `molt-*`, `publish = false` |

### Availability (checked 2026-12-10)

| Where | Result |
|---|---|
| GitHub | No repositories named molt-updater / moltupdater; `molt-updater` is free as an org name |
| crates.io | `molt-updater`, `moltupdater`, `molt-cli`, `molt-core` free (`molt` and `molt-app` taken; irrelevant, as Molt's crates aren't published) |
| Domains | `moltupdater.com`, `.app`, `.dev` had no DNS records (likely unregistered; confirm with a registrar) |
| Trademark | **Not checked.** Run a search (USPTO, EUIPO, your local office) in software classes before the first public release. |
