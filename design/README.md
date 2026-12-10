# Molt Updater design system (WP-U2)

Molt's identity, design tokens, status icons, motion rules and a reference screen.
Branched from `main` @ **`2998261`** (`2998261c1cda45007db43b38bc5aa8fb77812d8a`).
Inputs: `docs/PLAN.md` §4 and §8.3 (U2), the signed-off UX spec in `docs/ux/` (binding on
behaviour and roles), and `docs/decisions/D1-gui-toolkit.md` (Slint 1.19, WP-U2 notes).

![Reference screen, light](screenshots/reference-light.png)

## 1. Index

| Path | What |
|---|---|
| [`brand/`](brand/) | Logo mark, app icon, small-size and symbolic variants, wordmark, exports |
| [`brand/concepts.png`](brand/concepts.png), [`brand/concepts/`](brand/concepts/) | The directions explored, at 128, 32 and 16 px |
| [`../apps/molt-updater/ui/theme.slint`](../apps/molt-updater/ui/theme.slint) | `export global Theme`: every token (colour, type, spacing, radii, elevation, sizes, motion) |
| [`../apps/molt-updater/ui/icons.slint`](../apps/molt-updater/ui/icons.slint), [`../apps/molt-updater/ui/icons/`](../apps/molt-updater/ui/icons/) | `MoltIcons` global and the 25 SVG icons |
| [`contrast.md`](contrast.md) | Generated WCAG contrast table for every pair, both schemes |
| [`motion.md`](motion.md) | Transitions, durations, easings and the reduced-motion rules |
| [`reference/`](reference/) | Standalone Slint project: the main window with every row state, drawn only with the tokens and icons |
| [`screenshots/`](screenshots/) | Reference screen in light and dark, and a reduced-motion detail |
| [`tools/contrast.py`](tools/contrast.py) | Contrast checker (reads `theme.slint`; exits 1 on any failure) |
| [`tools/export_icons.sh`](tools/export_icons.sh), [`tools/make_ico.py`](tools/make_ico.py) | Icon raster export, `.ico` writer |
| [`tools/outline_text.py`](tools/outline_text.py) | TrueType-to-SVG-path converter used for the wordmark |

## 2. Identity

### The idea

A molt is an animal stepping out of the shell it has outgrown into a new one. That is
exactly what Molt does to an app: it builds the new version beside the old one and swaps
the whole thing in one move, keeping the old shell until the new one is safely in place.

### Directions explored ([`brand/concepts.png`](brand/concepts.png))

| | Direction | Verdict |
|---|---|---|
| A | **Split carapace**: the old shell parts down the middle, the new one rises from the gap | Reads as "shell" at 128 px, but at 16 px it turns into a hooded figure, and the new shell sits *inside* the old one, which says "contained" rather than "replaced". |
| **B** | **Lift-off** (chosen): a solid new shell lifts clear of the old one, which has split along its back and lies open below | The story reads in one glance (new above, old below and broken open) and the whole mark is also an upward arrow, the universal "update" cue. Two simple shapes survive 16 px. |
| B′ | Stacked chevrons, the lower one split (first iteration of B) | Clean, but it is just a "scroll up" glyph; nothing says shell. Kept in `concepts/` for the record. |
| C | **m of two arches**: a hollow old arch and a taller solid new one forming the letter m | A neat monogram, but it reads as a letter first, so the idea needs explaining, and an "m" is weak as a symbol in a tray or dock. |

**B, Lift-off** was chosen: it carries the molt idea and the update idea at the same
time, it has two distinct parts that stay distinct at 16 px, and it owes nothing to
git-updater's look or to any third-party mark.

### Colour

| Name | Hex | Use |
|---|---|---|
| Molt Ink | `#0A3236` → `#11545A` | The icon tile (vertical gradient); wordmark "Molt" on light |
| New Shell | `#5EEAD4` (gradient `#8AF7E4` → `#2CCFB8` on the large icon) | The new shell; the mark on dark backgrounds |
| Old Shell | `#7FA9A5` (large) / `#8DB7B3` (small) | The split old shell |
| Deep Teal | `#0F766E` | The mark on light backgrounds |

The teal family is Molt's own. In the UI it appears as the **info** role ("Update
available": a new shell is ready), so the brand colour means the thing Molt exists for.
Everything else in the UI follows the platform (see §3).

### Files

| File | Use |
|---|---|
| `brand/molt-icon.svg` | App icon master, 512 grid (tile 424 with a 44 margin, radius 96, inner rim for dark docks). 48 px and up. |
| `brand/molt-icon-small.svg` | Hand-tuned 32 grid for **16, 24, 32 px**: tile fills the canvas, flat colours, heavier old-shell strokes. |
| `brand/molt-symbolic.svg` | One colour, no tile, 16 grid. Linux symbolic icon (`molt-updater-symbolic.svg`) and source of the macOS menu-bar template images. |
| `brand/molt-mark-light.svg`, `brand/molt-mark-dark.svg` | The mark without its tile, for light and dark backgrounds (README header, website). |
| `brand/molt-wordmark-light.svg`, `brand/molt-wordmark-dark.svg` | Lockup: icon + "Molt Updater", as outlines. |
| `brand/png/molt-icon-{16,24,32,48,64,128,256,512,1024}.png` | Raster exports (16–32 from the small master). |
| `brand/png/MoltTemplate.png`, `MoltTemplate@2x.png` | macOS menu-bar template images (black + alpha, 18 pt @1x/@2x). |
| `brand/png/molt-wordmark-*.png`, `molt-mark-*.png` | Raster lockups and marks (2×). |
| `brand/molt.ico` | Windows icon, 16/24/32/48/64/128/256, PNG-compressed entries (Windows Vista and later). |
| `brand/molt.iconset/` | macOS iconset (all ten `icon_*` files). **`molt.icns` is not built**: see below. |

Regenerate everything with `design/tools/export_icons.sh`.

**Tools.** Found: ImageMagick 7 (`magick`) with librsvg 2.63.2 as its SVG delegate,
Python 3. **Missing: `rsvg-convert`, `inkscape`, `png2icns`, `icnsutil`.** The rasters
use librsvg through `magick`, the same renderer `rsvg-convert` would use. The `.ico` is
written by `tools/make_ico.py`. The `.icns` was **not** produced; build it later with
either:

```sh
iconutil -c icns design/brand/molt.iconset -o design/brand/molt.icns      # on macOS
png2icns design/brand/molt.icns design/brand/png/molt-icon-{16,32,128,256,512,1024}.png
```

(`export_icons.sh` does the `png2icns`/`icnsutil` step itself when either is installed.)

### Wordmark

"Molt Updater" set in **Noto Sans** (Bold for "Molt", Regular for "Updater"), version
2.015, © The Noto Project Authors, licensed under the **SIL Open Font License 1.1**
(OFL lets the outlines be embedded in a logo; "Noto" is a Google trademark, so the
wordmark never names the font). Converted to outlines with `tools/outline_text.py`
(tracking −0.5 px on "Molt" at 56 px), so the SVGs don't need the font installed.

### Usage

- **Clear space**: keep a margin of at least **¼ of the tile's height** around the app
  icon, and at least the **height of the "M"** around the wordmark lockup. Nothing else
  (text, edges, other marks) goes inside it.
- **Minimum size**: app icon **16 px** (use `molt-icon-small.svg` at 16–32 px, never the
  large master); mark without tile **12 px**; lockup **24 px** tall; symbolic icon
  **16 px**.
- **Backgrounds**: the tiled app icon works on any background (its rim keeps the edge
  visible on dark docks). Without the tile, use `molt-mark-light.svg` on light
  backgrounds and `molt-mark-dark.svg` on dark ones; use the wordmark file that matches
  the background. Never place the mint mark on white (1.48:1) or the deep-teal mark on
  near-black.
- **Don't**: recolour the shells, rotate or mirror the mark, separate the two shells,
  add effects, or set "Molt Updater" in another font next to the mark.

## 3. Tokens

All tokens are in `apps/molt-updater/ui/theme.slint` as one `export global Theme`.
Colours are measured in [`contrast.md`](contrast.md): **322 of 322 required checks
pass** in both schemes.

### Colour roles

Light and dark values. The neutrals and the accent are the Slint **Fluent** palette's own
values (background `#FAFAFA`/`#1C1C1C`, accent `#005FB8`/`#60CDFF`) or a step from them,
so custom components sit flush with standard Fluent widgets; they are also checked
against the **Cupertino** palette's backgrounds (`#F0F0F0`/`#262626`, alternate
`#E7E7E7`/`#2C2C2E`). The danger and success roles start from Fluent's critical and
success colours and were darkened slightly in light mode to pass 4.5:1 on selected rows.

| Token | Light | Dark | Role |
|---|---|---|---|
| `surface-sunken` | `#F3F3F3` | `#202020` | Sidebar, status bar |
| `surface` | `#FBFBFB` | `#272727` | Toolbar, table, details pane |
| `surface-raised` | `#FFFFFF` | `#2E2E2E` | Toasts, menus, popovers, sheets, dialogs, inputs |
| `row-hover` | `#F0F0F0` | `#313131` | Row and item hover |
| `row-selected` / `-hover` | `#E2ECF7` / `#DAE6F5` | `#1C3A55` / `#22435F` | Selected row tint (with the accent bar) |
| `badge` | `#EAEAEA` | `#3A3A3A` | Type/Beta/Paused badges, shortcut hints |
| `code-block` | `#F0F0F0` | `#1E1E1E` | Release-notes code |
| `scrim` | `#00000066` | `#00000099` | Behind sheets and dialogs |
| `text` | `#1B1B1B` | `#F3F3F3` | Primary text |
| `text-secondary` | `#545454` | `#C8C8C8` | Owner, released, labels, help |
| `text-tertiary` | `#616161` | `#ADADAD` | Placeholders, hints, counts (still 4.5:1) |
| `text-disabled` | `#A3A3A3` | `#6E6E6E` | Disabled labels only (exempt) |
| `text-on-accent` | `#FFFFFF` | `#000000` | Label on accent fills |
| `link` | `#005FB8` | `#60CDFF` | Links and link buttons |
| `border` | `#E0E0E0` | `#3B3B3B` | Decorative dividers |
| `border-strong` | `#7A7A7A` | `#8F8F8F` | Inputs, checkboxes, chips (3:1) |
| `accent` / `accent-hover` | `#005FB8` / `#0A6BC7` | `#60CDFF` / `#7CD6FF` | Primary fills, selection bar, checked boxes |
| `accent-subtle` | `#E2ECF7` | `#1C3A55` | Active chip and nav item, accent banner |
| `focus-ring` | `#005FB8` | `#60CDFF` | 2 px focus ring |
| `progress-track` | `#D4D4D4` | `#4D4D4D` | Progress bar track |
| `muted` | `#545454` | `#C8C8C8` | Role: idle, queued, skipped, paused, stale |
| `working` | `#005FB8` | `#60CDFF` | Role: checking, downloading, verifying, installing… |
| `success` | `#0B6E0B` | `#6CCB5F` | Role: up to date, updated, installed |
| `info` | `#006C66` | `#4FD8C8` | Role: update available, available to install (brand teal) |
| `warning` | `#8A5300` | `#F2C14E` | Role: attention states, not installed |
| `danger` | `#B8261A` | `#FF99A4` | Role: failed, token rejected, repo missing, no releases |
| `*-subtle` | info `#DEF4F1`, success `#DFF3DC`, warning `#FBEFD5`, danger `#FBE5E7` | `#13393A`, `#213A1F`, `#3F321A`, `#46262A` | Banner, notice and toast-icon plates |
| `brand-ink`, `brand-shell` | `#0A3236`, `#0F766E` | `#0A3236`, `#5EEAD4` | Logo, About, first run only |
| `shadow` | `#00000029` | `#00000080` | Drop shadows |

`Theme.role-color(StatusRole)` and `Theme.role-subtle(StatusRole)` map the spec's roles
(`muted`, `working`, `success`, `info`, `warning`, `danger`, `accent`) to these.

### Type, spacing, shape, size, motion

| Group | Tokens |
|---|---|
| Type (`relative-font-size`, 1rem = 14 px) | `font-caption` 12 · `font-label` 11 semibold caps (+0.6 px tracking) · `font-body` 14 · `font-subtitle` 16 semibold · `font-title` 20 semibold · `font-display` 28 semibold · weights 400/600/700 · `font-mono`. System UI font. |
| Spacing (4 px grid) | `space-0-5` 2 · `space-1` 4 · `space-2` 8 · `space-3` 12 · `space-4` 16 · `space-5` 20 · `space-6` 24 · `space-8` 32 · `space-12` 48 |
| Radii | `radius-sm` 4 (badges, checkboxes) · `radius-md` 6 (buttons, nav items, row focus ring) · `radius-lg` 8 (toasts, banners, menus) · `radius-xl` 12 (sheets, dialogs) · `radius-pill` 14 (chips) |
| Elevation | menu blur 8 / y 2 · toast blur 16 / y 4 · sheet blur 32 / y 8 · colour `shadow`; raised surfaces also get a 1 px `border` |
| Heights | toolbar 48 · status bar 28 · banner 40 · table header 32 · **row 40** · group header 32 · nav item 28 · chip 28 · row button 28 · toolbar button 32 · min target 24 |
| Widths | sidebar 200 · details 340 · toast 360 · dialog 440 · sheet 640 · selection bar 3 · focus ring 2 |
| Icons | `icon-sm` 16 (rows, buttons) · `icon-md` 20 (details status, banners, toasts) · `icon-lg` 32 (empty states) |
| Density | One density. The spec fixes the row at 40 px and asks for no compact mode. |
| Motion | `motion-hover` 100 · `motion-fade` 150 (100 reduced) · `motion-toast-in` 200 · `motion-toast-out` 150 · `motion-pane` 200 · `motion-sheet` 250 · `motion-sheet-out` 150 · `motion-progress` 120 · `spinner-period` 900 · `indeterminate-period` 1200 · slide distances 12/24/16 px · all moving ones 0 under `reduced-motion`. See [`motion.md`](motion.md). |

## 4. Status iconography

16 × 16 grid, 1.5 px stroke, round caps and joins, drawn in black and tinted with
`colorize`. Each family has its own silhouette, so status never depends on colour
(WCAG 1.4.1).

| Family (`IconFamily`) | File | Shape | Row states (role) |
|---|---|---|---|
| `idle` | `idle.svg` | hollow circle | not checked (muted), not installed (warning) |
| `spinner` | `spinner.svg` → `spinner-static.svg` under reduced motion | ¾ arc, rotating → 8-dot circle | loading (muted); checking, verifying, installing, moving, closing app (working) |
| `queued` | `queued.svg` | clock | queued (muted), waiting for GitHub (warning) |
| `progress` | — | inline determinate bar replaces the icon | downloading (working) |
| `hourglass` | `hourglass.svg` | hourglass | waiting for installer (working) |
| `check` | `check.svg` | check mark, no circle | up to date, updated, installed (success) |
| `update` | `update.svg` | upward arrow | update available (info) |
| `download` | `download.svg` | arrow into a tray | available to install (info) |
| `pause` | `pause.svg` | two bars | update paused (muted) |
| `skip` | `skip.svg` | arrow arcing over a bar | skipped (muted) |
| `attention` | `attention.svg` | triangle with ! | app running, choose a download, rate limited, type unavailable, installer unfinished, finish by hand (warning) |
| `error` | `error.svg` | circle with × | failed, token rejected, repo missing, no releases (danger) |

Interface icons: `refresh`, `search`, `close`, `more`, `chevron-down`, `chevron-right`,
`lock` (the `locked` flag), `external`, `plus`, `activity`, `menu`, `info`, `settings`.
The `notice` flag is an 8 px `info`-role dot (its accessible name comes from the row).

## 5. How O7 consumes the theme

```slint
import { Theme, ThemeMode, StatusRole } from "theme.slint";
import { MoltIcons, IconFamily } from "icons.slint";

export component AppRow inherits Rectangle {
    in property <RowModel> item;           // "row" is reserved in Slint
    height: Theme.row-height;
    background: item.selected ? Theme.row-selected : touch.has-hover ? Theme.row-hover : transparent;
    animate background { duration: Theme.motion-hover; }
    Image {
        source: MoltIcons.family(item.family, Theme.reduced-motion);
        colorize: Theme.role-color(item.role);
        width: Theme.icon-sm; height: Theme.icon-sm;
    }
    // ...
}
```

1. **Window.** Set `default-font-size: 14px` on the main window (the type scale is in
   `rem`, and `docs/ux/window-sizing.md` assumes 14 px body text) and
   `background: Theme.surface`.
2. **Scheme.** Do nothing for "System": `Theme.dark` follows the OS live. For the user's
   Appearance setting, set `Theme.mode` (`ThemeMode.system | light | dark`, persisted in
   config). Theme's `changed mode` handler forces `Palette.color-scheme` so standard
   widgets switch too, and hands control back to the OS (`ColorScheme.unknown`) for
   System. `Theme.dark` is read from the resolved `Palette.background`, which is the
   only value that still tracks the OS after that reset. Verified on Linux with the OS
   in dark mode: Fluent through System → Dark → Light → System, and Cupertino
   following the OS at start.
3. **Reduced motion.** Set `Theme.reduced-motion` from the platform probe (`motion.md`).
4. **Components.** Custom components (rows, chips, nav items, badges, banners, toasts,
   status bar) read only `Theme` and `MoltIcons`; no literal colours or sizes. Standard
   widgets (`Button`, `LineEdit`, `CheckBox`, `ComboBox`, `ScrollView`) keep the
   platform style; don't restyle them.
5. **Rules the tokens can't enforce:**
   - Selected rows show **tint + 3 px `accent` bar at the leading edge + ticked box**.
   - Status text and icon use `Theme.role-color(role)`; with the `stale` flag both use
     `muted`.
   - Focus: a 2 px `focus-ring` stroke inside rows (`radius-md`, inset 1 px); on a custom
     accent-filled control draw it 2 px **outside** the control, because an accent ring
     on an accent fill has no contrast.
   - Placeholders that carry information use `text-tertiary`.
   - Every `StyledText` (release notes) gets `default-color: Theme.text` and
     `link-color: Theme.link`.
6. **Contrast gate.** After changing any colour, run
   `python3 design/tools/contrast.py --write design/contrast.md`; it exits 1 on any
   failure, so it can run in CI.

The reference screen (`design/reference`, `cargo run` there) shows all of this with
static data. `MOLT_REF_SCHEME=light|dark`, `MOLT_REF_REDUCED_MOTION=1` and
`MOLT_REF_SNAPSHOT=file.png` (renders through Slint's own `take_snapshot`, no screen
capture) control it; screenshots were made with the last.

## 6. Slint attribution (D1)

The Slint Royalty-free licence 2.0 requires attribution; D1 recommends both forms:

- **`AboutSlint` in the app.** U2 expects it at the end of **Settings › General › About**
  (`docs/ux/screens/settings.md` §1), below "Molt Updater {version}", the OS line and
  the links, separated by a `border` divider and `space-4` above. It is a standard
  widget: leave its own colours alone. On macOS, **Molt Updater › About Molt Updater**
  opens Settings at that group, so the widget is reachable from the top-level menu as
  the licence asks; on Windows and Linux the toolbar's Settings button is the top-level
  entry.
- **"Made with Slint" badge on the download page.** On the GitHub README and the
  releases page, in the download section beside the platform downloads (not in the
  footer), at the badge's own size and colours. The Molt wordmark goes at the top of
  the README; the badge never sits inside the Molt lockup's clear space.

## 7. Spec notes

The spec is binding on behaviour and roles. Where it asked for something the visuals
can't deliver, U2 chose the conservative option:

1. **Selected-row indication vs. "low-emphasis" tint.** `accessibility.md` §3 asks for
   3:1 on selected-row indication; `main-window.md` §5.3 asks for a low-emphasis accent
   background. A tint can't reach 3:1 against the surface and still carry 4.5:1 text, and
   below 540 px table width the checkbox column is hidden. **Choice:** keep the tint and
   add a 3 px `accent` bar at the row's leading edge (≥ 3:1 in both schemes; the
   checkbox stays where shown). The active sidebar item uses the same bar.
2. **Action column 124 px is too narrow.** At 14 px body text, "Change repo…" (≈ 118 px
   as a button) plus the 28 px ⋯ button doesn't fit, and the `locked` glyph needs 18 px
   more. **Choice:** the reference uses **152 px** so primary labels are never truncated.
   U1/O7 should adopt 152 (the `window-sizing.md` §3 thresholds then move up by 28) or
   shorten the longest labels.
3. **Status column 168 px cuts the countdown.** "Waiting for GitHub · 04:12" ellipsizes
   before the countdown, which is the useful part (visible in the screenshots). The
   tooltip and details pane still have it. Suggest Status 200 px, or a shorter row form
   such as "GitHub wait · 04:12" (U3's call).
4. **Platform placeholders on macOS.** The spec wants placeholders at 4.5:1. Slint's
   Cupertino `LineEdit` placeholder measures **4.32:1** (light) and **3.06:1** (dark);
   Fluent's passes (5.72 / 9.55). On macOS, fields whose placeholder carries a default
   (Advanced overrides) should draw their own placeholder in `text-tertiary`, or the
   default should also appear as help text. Cupertino's primary button label is
   **4.06:1** (Slint's `#E7E7E7` on `#326CCF`); U4 should check it on a real Mac.
5. **Compact density** is not specified, so none is provided.
6. **Info vs. accent.** The spec names both roles. Molt uses its teal for `info` (update
   available) and the Fluent blue for `accent`/`working`, so "update available" and
   "working" differ in colour as well as shape.

## 8. Not verified

- Looks on Windows and macOS. Everything was built and captured on Linux (KDE Plasma,
  Wayland, 1.25 scale) with the Fluent style; the Cupertino build was compiled and seen to
  follow the OS scheme, but not looked at on a Mac. Font rendering there will differ.
- The `.ico` in Explorer and the iconset/`.icns` in Finder and the Dock.
- OS accent colours. Slint's styles re-tint their accent from the OS accent at run time
  (`accentify`); Molt's `accent` token stays the Fluent default, so a user with, say, a
  green Windows accent will see standard buttons in green and Molt's chips and selection
  in blue. Following the OS accent would need every accent pair re-measured per accent;
  left as a possible follow-up.
- The reduced-motion probes on macOS and Linux (O7).
- Screen-reader behaviour: the reference screen is visual only.
