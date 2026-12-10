# Window sizing and adaptive layout

All sizes are **logical pixels** (scaled by the OS display scale). Text sizes come from
U2; if U2's body text is larger than 14 px, U2 rescales these numbers proportionally.

## 1. Sizes

| | Width × height |
|---|---|
| Minimum window | **720 × 480** |
| Default (first run) | 1200 × 760, centred on the primary display; capped to 90% of the display's work area |
| Remembered | size, position, maximized state (window state file, not config) |

Fixed heights: toolbar 48, status bar 28, banner 40 each (max 2 visible), table header
32, row 40, group header 32.

## 2. Breakpoints (window width)

| Window width | Sidebar | Details pane | Toolbar |
|---|---|---|---|
| ≥ 1180 | Docked, 200 (user-resizable 160–320) | Docked, 340 (280–520) | Chips shown in full |
| 960 – 1179 | Docked | **Overlay**: hidden until opened (`Enter`, `Ctrl+I`, double-click on a row, or a row's Show details); slides over the table's right side, 340 wide, with a shadow and ✕; `Esc` closes. Selecting another row while it is open updates it. | Chips shown in full if they fit, else collapsed (below) |
| 720 – 959 | **Overlay**: hidden; `[≡]` toolbar button (and `Ctrl+Shift+B` / `Ctrl+Cmd+S`) opens it over the left of the table, 240 wide; choosing a scope closes it | Overlay, 320 wide | Chips collapse to a "Show: {filter} ({n}) ▾" dropdown; Check/Update/Install keep their labels; Settings stays |

If the user has hidden the docked details pane (✕ or `Ctrl+I`) it stays hidden at all
widths. If the user resizes the sidebar or details pane so that the table would be
narrower than 440, the pane being resized stops growing.

When the toolbar is still too narrow at 720 (long localized labels), batch button labels
drop their icons first, then "Check all" shortens to "Check".

## 3. Table columns (table width)

The table measures **its own** width (container query, like git-updater's), not the
window's. Columns hide in this order as the table narrows, and come back in reverse:

| Table width | Columns shown | What happens to the hidden data |
|---|---|---|
| ≥ 900 | Select · App · Owner · Current · Available · Released · Status · Action | — |
| 760 – 899 | Released hidden | Release date in the Available cell's tooltip and the details pane |
| 640 – 759 | Owner hidden | Owner in the App cell's tooltip and the details pane |
| 540 – 639 | Current hidden; Available becomes **Version** showing "{cur} → {new}" when an update exists, else "{cur}" | — |
| < 540 | Status narrows to icon + 10 characters (ellipsized; full text in tooltip and details); Select column hidden (selection still works by click/keyboard and is shown by row highlight) | — |

App (min 160), Status (min 120 at the narrowest step) and Action (124) never hide. The
Action column never drops its primary button; the ⋯ button stays too.

## 4. Height

- Below 600 tall, banners collapse to one line each and only one is shown with
  "+{n} more".
- The details pane scrolls; its header and status block stay pinned until the pane is
  shorter than 360, then only the header is pinned.
- Sheets cap at window height − 48 and scroll their content area; their title and
  button rows stay pinned.

## 5. Zoom and text scaling

Molt follows the OS text-scale setting. At 200% text scale (WCAG 1.4.4) on a
1280 × 800 display, the layout falls into the 720–959 band and remains usable: no
clipped text, no overlapping controls; columns hide per §3. Text never truncates
without a tooltip or details-pane equivalent.
