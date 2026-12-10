# D1: GUI toolkit

> **Status: accepted 2026-12-10.**

**Decision: Slint** (as PLAN §6 recommended), with two gaps that WP-O7 and WP-U4 must
handle: no table/row/cell accessibility semantics, and `StyledText` is not exposed to
screen readers by itself. iced is **not** a viable fallback while it has no
accessibility support.

- Work package: O2 (toolkit spike)
- Started from: `main` at `f58c3c6e074610ee47f833ffa7889927d740bf2c`
- Machine: Fedora 45, KDE Plasma on Wayland, Rust 1.100.1, 24 cores, two displays at
  fractional scale 1.25 (120 Hz) and 1.5 (144 Hz)
- Prototypes: `spikes/slint/` and `spikes/iced/`. They are standalone Cargo projects,
  excluded from the workspace (`exclude = ["spikes"]`). Both use the same fake data,
  engine simulator and release notes from `spikes/shared/`.
- Screenshots: `spikes/screenshots/`

Each finding is marked **measured** (run on this machine) or **docs** (read from the
crate source or documentation, not run).

## Versions

| | Slint prototype | iced prototype |
|---|---|---|
| Toolkit | `slint` 1.19.1 (`i-slint-*` 1.19.1, `slint-build` 1.19.1) | `iced` 0.14.0 (`iced_widget` 0.14.2, `iced_winit` 0.14.1, `iced_wgpu` 0.14.0) |
| Window and renderer | winit 0.30.13, FemtoVG 0.28.0 (OpenGL); the default features also build the software renderer | winit 0.30.13, wgpu 27.0.1 (Vulkan here), tiny-skia fallback |
| Accessibility | AccessKit 0.25.2: `accesskit_unix` 0.24.2, `accesskit_windows` 0.35.3, `accesskit_macos` 0.27.3 | none |
| Markdown | pulldown-cmark 0.13.6, mapped by hand onto Slint elements | iced's `markdown` widget, which uses pulldown-cmark 0.12.2 internally |
| Async | tokio 1.54.1 on its own threads | tokio 1.54.1 as iced's executor (`tokio` feature) |

## What was built (the same in both)

- **Layout:** sidebar (5 smart views and 3 categories, all with counts), toolbar
  (search, filter chips, Check all, Update N, details toggle), table, collapsible
  details pane, status bar.
- **Table:** 500 fake apps with name, type badge, owner, current, available and status.
  - Virtualized, and sorted by clicking a column header (click again to reverse).
  - Filters on every keystroke, matching Unicode case-insensitively.
  - Multi-select with click, Ctrl-click and Shift-click, and from the keyboard
    (arrows, Shift+arrows, PageUp/PageDown, Space).
- **Live progress:** a tokio task keeps 20 downloads running and sends one batch per
  100 ms tick, so every active row updates at 10 Hz (PLAN §5.3). The UI applies each
  batch as a diff to the affected rows only. Rows show an inline progress bar and a
  percentage.
- **Details pane:** the selected app, plus a 42-line Markdown release-notes sample with
  headings, both list types, bold, italic and strikethrough, inline code, a code block,
  links and a quote.
- **Add-app sheet:** a modal with a text field and Cancel/Add, then a toast
  "Added owner/repo" for 4 s.
- **Keyboard:** Ctrl+F search, Ctrl+N add, arrows, Enter opens details, Esc closes the
  sheet and then the pane, Tab.
- **Themes:** light and dark follow the OS.

Size of the code:

| | Slint | iced |
|---|---|---|
| Files and lines | 588 lines `.slint` + 457 lines Rust (`main.rs`) + 155 lines Markdown mapper | 807 lines Rust |
| Virtualization | built-in `ListView` | hand-made: tracks the scroll offset, renders visible rows plus spacers |

## Measurements

The engine simulator was running (20 downloads, 10 Hz per row) unless noted. Memory is
PSS from `/proc/<pid>/smaps_rollup`. CPU is `utime + stime` of the app process over
the stated window, as a percentage of one core; GPU and compositor time are not
included.

| | Slint | iced | |
|---|---|---|---|
| Clean release build (`cargo clean && cargo build --release`, 24 cores, thin LTO, 1 CGU) | 63.6 s | 43.3 s | measured |
| Release binary, stripped | 22.8 MB (20.1 MB with `default-features = false` + `backend-winit`, `renderer-femtovg`, `accessibility`) | 14.8 MB | measured |
| Packages in `Cargo.lock` | 556 | 391 | measured |
| Unique crates in `cargo tree -e normal,build` (Linux host) | 360 | 244 | measured |
| Idle memory (simulator off, 500 rows), PSS / RSS | 54 MB / 122 MB | 83 MB / 162 MB | measured |
| Memory with progress running, PSS / RSS | 58 MB / 126 MB | 83 MB / 163 MB | measured |
| …after 28 s of keyboard scrolling during progress | 64 MB / 133 MB | 86 MB / 166 MB | measured |
| Idle CPU (simulator off) | 0.0 % | 0.04 % | measured |
| CPU with progress running, no input | 2.0 % | 1.0 % | measured |
| CPU, ~5 arrow/PageDown presses per second during progress (28 s) | 3.7 % | 1.8 % | measured |
| CPU, Down held for 8 s (key repeat) during progress, details pane open | 16.3 % | 3.6 % | measured |
| Frame rate during that hold | 106–120 fps rendered (display is 120 Hz) | 60 `view()` rebuilds/s | measured |
| Frame rate rendering continuously (`SLINT_DEBUG_PERFORMANCE=refresh_full_speed,console`) | 118–120 fps; vsync-capped, so headroom is unknown | no equivalent switch | measured |

How smoothness was judged:

- **Slint:** counted presented frames with `Window::set_rendering_notifier`
  (`MOLT_SPIKE_FPS=1`). While scrolling during progress it rendered at the display
  refresh rate.
- **iced:** has no presented-frame counter in release builds, so `MOLT_SPIKE_FPS=1`
  counts `view()` rebuilds. iced redraws after each rebuild. During the hold, rebuilds
  ran at 60/s, matching the input events.
- **Visually:** neither dropped visible frames or lagged behind the key repeat in
  screenshots taken during progress. That is not a frame-pacing measurement.
- **Why Slint costs more CPU here:** it renders at the display refresh rate while the
  list scrolls, where iced renders once per event. Both stay far below one core.

## Behaviour checks

Keyboard input was injected through `/dev/uinput`, a real kernel keyboard. Keys were
sent only after confirming the prototype was the active window: by AT-SPI for Slint, by
an active-window screenshot for iced.

| Check | Slint | iced |
|---|---|---|
| Arrows / Shift+arrows / Space select rows | works (measured, Orca read each row) | works (measured, screenshot shows a 3-row selection) |
| Enter opens details, Esc closes the sheet then the pane | works (measured) | works (measured) |
| Ctrl+F focuses search; typing filters live | works (measured) | works (measured) |
| Ctrl+N opens the sheet with its field focused; Enter adds and shows the toast | works (measured) | works (measured) |
| Tab order | Built-in focus chain in tree order: search → chips → buttons → sidebar → headers → table → details. In the sheet: field → Cancel → Add, and Shift+Tab goes back (measured). Focus is not trapped in the sheet; WP-S16 must add a trap. | Only `text_input` can take focus in iced 0.14. Tab and Shift+Tab are wired to `focus_next`/`focus_previous` and move only between text fields. Buttons, chips and rows can't be reached by Tab (measured and from source). |
| Non-ASCII text in search | `東京` pasted into search: field holds it, list filters to 15 rows (measured with AT-SPI) | Same paste, same 15 rows (measured, screenshot) |
| IME composition (ibus/fcitx) | **not verified**: no input method is installed or running here. Both toolkits get IME events from winit (Slint `TextInput`; iced `text_input` handles `InputMethod` events) (docs) | **not verified**, same reason |
| Glyphs | System font fallback: ✓ ↑ ⏸ ▲ and CJK/Ł/Ω/ü all render (measured) | Default font: ⬇ and ⟳ drew as boxes; CJK/Ł/Ω/ü render (measured). Icons will need an icon font or SVGs either way. |
| Light/dark following the OS | Follows the OS (dark here) through `Palette.color-scheme` (measured). It updates live when the OS changes (docs, not toggled). Light was forced for its screenshot. | `.theme(|_| None)` follows the OS (dark here) (measured). Live changes arrive through `system::theme_changes()` (docs). Light was forced with `ICED_THEME=Light`. |
| HiDPI / fractional scaling | Crisp at 1.25 scale; no blurry text or misaligned 1 px borders (measured, by eye) | Same (measured, by eye) |

## Accessibility

PLAN §4.5 asks for "real table semantics through the toolkit's accessibility tree
(AccessKit)" and screen-reader support on all three platforms.

### Linux (measured)

Orca 51.2 ran with `--debug-file`, so its spoken output was logged. The tree was also
dumped with `python3-pyatspi` 2.58.2. After the test Orca was stopped, and `org.a11y.Status
IsEnabled` went back to `false`.

**Slint.** The app appears on the AT-SPI bus once AT-SPI is enabled; until Orca or
another AT turns it on, it does not register at all.

| Element | Role | Name | State or value |
|---|---|---|---|
| Search field | `entry` | "Search apps" | editable, focused; text exposed |
| Filter chips, sidebar items | `toggle button` | e.g. "Updates, 147 apps" | pressed/checked |
| Toolbar, sheet and pane buttons | `button` | yes | `click` action |
| Column headers | `button` | e.g. "Sort by Status, sorted ascending" | |
| Table | `list box` | "Apps, 500 shown" | |
| Rows | `list item` | e.g. "Axax, VSCodium, Installer, 4.3.2, Up to date" | `selectable`, and `selected` when selected |
| Inline progress | `progress bar` | "Download progress for Quamorex" | value 0.78, range 0–1 |
| Toast | live region (`polite`) | | |

What Orca said, from its log:

- Focusing the table: "Apps, 500 shown", then "List with 22 items".
- Each arrow press: the row label, e.g. "Axax, flameshot-org, Installer, 28.7.6, Up to
  date".
- Ctrl+F: "Search apps entry".
- Tabbing in the sheet: "Repository entry", "Cancel button", "Add button".
- Pressing Add: "Added foo/bar", from the toast, without moving focus.

Gaps found:

1. **No table semantics.** Slint's `AccessibleRole` has `table` but no row, cell or
   column-header roles. The table can only be a list of items with one composed label
   each. A user can't move by column or hear "column Status".
2. **Virtualization leaks into the count.** Orca announces "List with 22 items", the
   rows currently built, not 500. `accessible-item-index` and `accessible-item-count`
   are set but Orca didn't use them. The list's own label states the real count as a
   workaround.
3. **`StyledText` is invisible to AT-SPI.** The release-notes paragraphs and list items
   were missing from the tree until `accessible-role: text` and `accessible-label` were
   set on each block. After that the text is read, but links inside it can't be
   activated from the accessibility tree.
4. **Headings come through as plain labels.** There is no heading role, so a reader
   can't jump between headings.
5. **Selection changes are not announced** (Shift+Down, Space). The `selected` state is
   exposed when a row is examined.

**iced.** Nothing. The prototype never appears on the AT-SPI bus, with Orca running or
not. No iced 0.14 crate references AccessKit (grep of the sources). Orca can read the
window title from the compositor and nothing else.

### Windows and macOS (docs, not verified)

- **Slint** builds `accesskit_windows` (UI Automation: Narrator, NVDA, JAWS) and
  `accesskit_macos` (NSAccessibility: VoiceOver) through `accesskit_winit`. The same
  `accessible-*` properties feed all three platforms.
- **Must be checked on real hardware in WP-U4:**
  - Narrator and NVDA read rows, progress values and the live-region toast.
  - VoiceOver does the same, plus the rotor and how a `list` with selectable items
    behaves.
  - The virtual item count issue above.
- **iced:** no accessibility on any platform.

### Workarounds Slint needs

- **Rows** get one composed `accessible-label`, set from Rust: name, owner, type,
  version change and status, with status spelled out in words (already done here).
- **Selection changes** get announced through a hidden polite live region, e.g.
  "3 selected".
- **The total count** goes in the list's label.
- **Release notes:** every `StyledText` block gets `accessible-role: text` and
  `accessible-label`. Each link is also rendered as a real button under the notes
  ("Open full changelog"), so it can be activated.
- **Upstream:** file issues with Slint for row/cell/heading roles and for `StyledText`
  accessibility. If row and cell roles arrive, switch the table to them.

## Licence

### Slint (docs: the `LICENSES/` folder in the `slint` 1.19.1 crate)

Slint is triple-licensed: `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR
LicenseRef-Slint-Software-3.0`. Under the **Royalty-free Desktop, Mobile, and Web
Applications License 2.0**, a desktop app may use and distribute Slint royalty-free if
it does **either** of these (§2):

- (a) Shows the `AboutSlint` widget in an About screen or dialog reachable from the
  app's top-level menu (or, with no such screen, on its splash screen).
- (b) Shows the "Made with Slint" badge on a public web page, preferably where the
  binaries are downloaded, where visitors can easily find it.

Limits (§3):

- Slint may not be distributed alone, only as part of an application.
- No embedded systems.
- **The application may not expose Slint's APIs, in part or in total.** Molt's CLI and
  JSON protocol (PLAN §5.6) expose Molt's engine, not Slint, so this is fine. A plugin
  API that hands out Slint types would not be.
- Licence and copyright notices in Slint's source must stay intact.

What this means for Molt:

- **GPLv3 is not forced.** Molt's own source stays MIT. The binaries Molt publishes
  combine MIT code with Slint under the royalty-free licence.
- **Forks and redistributors choose for themselves.** Anyone who forks or repackages
  Molt (distro packagers, Flathub, winget/Homebrew builds from source) picks their own
  Slint licence. They are covered by royalty-free if the attribution travels with the
  binary, or they can use GPLv3.
- **Recommendation: do both (a) and (b).**
  - Put `AboutSlint` in Molt's About dialog (reached from the settings/overflow menu).
    Since it ships inside the binary, it covers every redistributor.
  - Put the badge in the README and on the releases page.
  - Note the Slint licence in `THIRD-PARTY` / About.
  - This costs one widget and one image.

### iced (docs, `iced` 0.14.0 `LICENSE` and `Cargo.toml`)

MIT, "Copyright 2019 Héctor Ramón, Iced contributors". Its dependencies are
MIT/Apache-2.0/Zlib-style; no `cargo-deny` audit was run in this spike, and O1/F-series
CI should add one for whichever toolkit is chosen.

## Developer experience

### Engine events → model diff (PLAN §5.3, WP-O7)

**Slint maps directly.** The GUI thread owns the app state and one
`Rc<VecModel<AppRow>>` per table.

1. The engine sends coalesced batches from its tokio threads.
2. The bridge hands each batch over with `Weak::upgrade_in_event_loop`.
3. `apply()` calls `set_row_data` only for the rows in the batch, using an
   `id → row` index.
4. Slint re-renders only the visible rows whose data changed. Filtering and sorting do
   a full `set_vec`, but only on user actions.

The one wrinkle: `VecModel` is `!Send`, so state lives on the UI thread (a
`thread_local` in the prototype).

**iced fits its own architecture, not the diff pattern.**

- The bridge itself is easy: a tokio stream becomes a `Subscription`, and each batch
  becomes one `Message` (about 10 lines).
- But every message re-runs `view()` and rebuilds the visible widget tree: toolbar,
  sidebar, rows and the whole Markdown pane. A model diff saves only sorting work.
- It stays cheap here only because virtualization is done by hand, and every screen
  would have to repeat that care. `lazy` can cache subtrees, but that is more hand
  work.

### Building screens from a written spec (Sonnet agents)

**Slint:**

- `.slint` markup keeps layout and styling apart from logic, matching how U1's spec and
  U2's tokens will be written.
- The compiler caught all three of my mistakes with clear messages:
  - `row` is a reserved property name.
  - An element id clashed with an enum value.
  - Functions in a `global` must be `public` to be called from components.
- **docs:** Slint provides an agent skill (`skills/slint/` in the crate), `slint-viewer
  --check` and `--screenshot` for headless checks, an LSP and live preview
  (`slint-viewer --auto-reload`, VS Code extension), and an embedded MCP server
  (`--features slint/mcp`) to inspect and drive a running app. This toolchain was not
  exercised in the spike, apart from the build.

**iced:**

- Plain Rust and easy to read.
- But every custom look is a style closure, and keyboard focus, Tab order, modifier
  tracking for clicks and virtualization are app code.
- The API changes between releases (0.13 → 0.14 builder, `operation::*`, `space()`), so
  examples and model memory go stale.
- There is no markup preview. Hot reload exists behind the `hot` feature and was not
  tried.

### Platform look (docs)

**Slint** ships widget styles chosen at build time:

| Style | Look |
|---|---|
| `fluent` | Windows 11 |
| `cupertino` | macOS |
| `material` | Material |
| `cosmic` | COSMIC desktop |
| `qt` | Native Qt; needs Qt at build and run time, and is not used here |

- The prototype's `build.rs` already picks `cupertino` on macOS and `fluent` elsewhere.
  Only Fluent was seen, on Linux.
- Custom parts (rows, chips, sidebar items) take colours from `Palette` and a theme
  global, so they follow whichever style is active.

**iced** has no platform styles. It offers its own built-in palettes (Light, Dark,
Tokyo Night, …) plus per-widget style functions, so Fluent or Cupertino would have to
be imitated by hand.

## Risks

| Risk | Impact | Mitigation |
|---|---|---|
| No table/row/cell roles in Slint; the virtual list reports realized rows as the count | Screen-reader users get a list, not a grid | Composed row labels, count in the list label, live-region announcements; WP-U4 tests on NVDA/Narrator/VoiceOver; file upstream issues |
| `StyledText` invisible to accessibility | Release notes silent unless labelled | Label every block (done in the spike); links duplicated as buttons |
| Slint CPU during scrolling (16 % of a core while scrolling at 120 Hz) | Battery on laptops during long scrolls | Acceptable for a utility; revisit with `renderer-skia` or the software renderer if WP-O7 measures worse on Windows/macOS |
| Binary size 20–23 MB | Larger downloads (git-updater was ~270 MB with its launcher, so still a large win) | Trim features (measured 20.1 MB); `opt-level = "s"` can be tried in WP-P* |
| Licence attribution forgotten | Licence breach | `AboutSlint` in the About dialog plus a README badge; add both to the release checklist |
| Exposing Slint APIs through a future plugin system | Licence breach | Don't; plugins talk to the engine, never to UI types |
| Focus is not trapped in hand-made sheets | Tab escapes to the window behind the sheet | Trap it in WP-S16, or use Slint's `PopupWindow` / `Dialog` where it fits |
| IME, Windows and macOS screen readers, and the real Fluent/Cupertino look unverified | Late surprises | Part of WP-U4 and the first Windows/macOS builds of WP-O7 |

## Recommendation

**Use Slint 1.19.**

1. **Accessibility is a hard requirement in PLAN §4.5, and only Slint has any.** Orca
   read Slint's rows, buttons, search field, progress values and toast. iced 0.14 put
   nothing on the AT-SPI bus and has no AccessKit integration, so it fails §4.5 on
   every platform.
2. **The engine → model-diff pattern is native to Slint** (`VecModel::set_row_data`
   driven from `upgrade_in_event_loop`). iced rebuilds the visible view on every event.
3. **Slint provides the pieces PLAN §4 needs that iced leaves to the app:**
   virtualized `ListView`, a Tab focus chain across all controls, platform styles
   (Fluent/Cupertino) and a reactive OS-following `Palette`. In iced each would be
   hand-written per screen.
4. **The licence works for an MIT app.** Show `AboutSlint` in the About dialog and/or
   the badge on the website. No GPL is forced, and Molt doesn't expose Slint APIs.
5. **What Slint costs:**
   - 47 % longer clean build (64 s vs 43 s).
   - 54 % larger binary (22.8 MB vs 14.8 MB; 20.1 MB trimmed).
   - More CPU while animating (2 % vs 1 % with progress running; 16 % vs 4 % during
     fast scrolling).
   - It uses less memory (PSS 58 MB vs 83 MB).

   None of these matter for an updater.

**iced is not a fallback** until it ships accessibility. If Slint hits a blocker,
re-evaluate egui (AccessKit-based) rather than iced.

## What this means for WP-O7 (GUI shell) and U2 (theme)

### WP-O7

- **Model.** State is owned on the UI thread (`!Send` models).
  - One `export global` per area holds data and callbacks: `AppsTable`, `Sidebar`,
    `Details`, `Status`.
  - One `Rc<VecModel<Row>>` per table, with an `id → row` index.
  - Engine batches arrive through `upgrade_in_event_loop`, coalesced to at most one
    hand-over per tick, and are applied with `set_row_data`. Never re-sort or re-filter
    on progress events; do it on user actions or on a debounced `ConfigChanged`.
  - Slint's `FilterModel`/`SortModel` adapters are an option if the rebuild cost ever
    shows.
- **Components.** Every custom interactive component (row, chip, nav item, header)
  must set `accessible-role`, `accessible-label`, `accessible-action-default` and
  checked/selected state. Every `StyledText` gets an `accessible-label`. Make this a
  checklist item for S13–S17.
- **Shortcuts.** Window-level shortcuts go in a root `FocusScope` using
  `capture-key-pressed`. Table keys go in the table's `FocusScope`.
- **Sheets.** Use a full-window overlay with a focus trap.
- **Style.** Pick it in `build.rs`: `cupertino` on macOS, `fluent` elsewhere.
- **Attribution.** Add an About dialog with `AboutSlint`.
- **Markdown.** Reuse `spikes/slint/src/markdown.rs` (pulldown-cmark blocks →
  `MdBlock` list; inline Markdown → `StyledText`) in the details-pane crate.

### U2

- **Tokens.** Write the theme as a `.slint` `export global Theme` of tokens (colours,
  spacing, radii, type scale in `rem`).
  - Each token is bound to `Palette.color-scheme`, so it follows the OS live.
  - Add an optional user override (system/light/dark).
  - Std widgets keep the platform style; custom components use only `Theme` tokens.
- **Contrast.** Check AA against both the Fluent and Cupertino palettes.
- **Status.** Never colour-only: glyph plus words, as in the spike.
- **Motion.** Slint 1.19 has a process-wide `MotionPreference`; when it is `Reduced`,
  animations jump straight to their target. In the winit backend it is read only on
  Windows (the "Animation effects" setting) (docs, source of
  `i-slint-backend-winit` 1.19.1). macOS and Linux need a small probe from WP-O7, e.g.
  `NSWorkspace.accessibilityDisplayShouldReduceMotion` and the portal or GNOME/KDE
  setting. Also expose a `reduce-motion` token in `Theme` for custom animations.

## Running the prototypes

```sh
cd spikes/slint   # or spikes/iced
cargo run --release
```

Environment variables (both prototypes):

| Variable | Effect |
|---|---|
| `MOLT_SPIKE_NO_SIM=1` | No engine simulator (idle measurements) |
| `MOLT_SPIKE_FPS=1` | Print rendered frames per second (Slint) or `view()` rebuilds per second (iced) to stderr |
| `MOLT_SPIKE_DETAILS=1` | Start with row 0 selected and the details pane open |
| `MOLT_SPIKE_SHEET=1` | Start with the Add sheet open |
| `MOLT_SPIKE_SORT_STATUS=1` | Sort by status after the first progress batch, so progress bars are on screen |
| `MOLT_SPIKE_SCHEME=light\|dark` | Force the colour scheme (Slint) |
| `ICED_THEME=Light` | Force the theme (iced) |

Slint also honours `SLINT_DEBUG_PERFORMANCE=refresh_full_speed,console` and
`SLINT_STYLE=cupertino` (set at build time; `build.rs` picks the style).

To try the screen-reader path on Linux, start `orca`, run the Slint prototype, then use
`accerciser` or a `pyatspi` script to walk the tree.
