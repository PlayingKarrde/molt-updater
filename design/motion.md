# Motion and reduced motion (WP-U2)

Molt moves things only to explain a change of place (a toast arriving, a pane sliding in)
or to show that work is happening (a spinner, a filling bar). Nothing pulses, bounces or
loops for decoration. git-updater's pulsing status dot is not carried over
(`docs/ux/accessibility.md` §4).

Every duration lives in `Theme` (`apps/molt-updater/ui/theme.slint`). Components use the
tokens in their `animate` blocks, never literal numbers, so one property switches the
whole app to reduced motion.

## The property

`Theme.reduced-motion: bool` (in-out, default `false`). When it is `true`:

- every `motion-*` duration that moves something becomes `0ms` (the change is instant);
- `motion-fade` becomes `100ms` (the spec allows "instantly or ≤ 100 ms fade");
- slide distances (`motion-toast-rise`, `motion-pane-slide`, `motion-sheet-rise`) become
  `0px`, so even a component that forgot the duration token doesn't travel;
- `MoltIcons.family(IconFamily.spinner, true)` returns the **static** dotted circle
  (`icons/spinner-static.svg`) instead of the rotating arc, and the row stops rotating it.

### Who sets it (O7)

| Platform | Source | Notes |
|---|---|---|
| Windows | Slint's own `MotionPreference` | The winit backend reads "Animation effects" (`SPI_GETCLIENTAREAANIMATION`) at start and on settings change (`i-slint-backend-winit` 1.19.1, `windows_settings.rs`). Slint then makes its *built-in* animations jump to the end, but that state is not exposed through the public API, so O7 must still set `Theme.reduced-motion` from the same Windows setting for Molt's custom animations and the static spinner. |
| macOS | O7 probe | `NSWorkspace.shared.accessibilityDisplayShouldReduceMotion`; listen for `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification` and update live. |
| Linux (GNOME and portal-aware desktops) | O7 probe | Prefer the XDG Settings portal if it offers a reduced-motion key in the `org.freedesktop.appearance` namespace (newer portal versions; not verified here). Otherwise read `org.gnome.desktop.interface enable-animations` (false → reduced) through GSettings or the portal's `org.gnome.desktop.interface` namespace, and watch for changes. |
| Linux (KDE Plasma) | O7 probe | `kdeglobals` `[KDE] AnimationDurationFactor` = 0 → reduced; watch the file or the `org.kde.kdeglobals` portal setting. |
| Anywhere | Molt setting (optional) | A "Reduce motion" override in Settings › General could force it on; the spec does not ask for one, so U2 does not require it. |

Expected behaviour: the property follows the OS **live** (no restart), defaults to
`false` when the probe can't tell, and a change takes effect on the next animation (an
animation already running may finish at its old duration).

## Transitions

| # | Transition | Normal | Easing | Reduced motion | Token(s) |
|---|---|---|---|---|---|
| M1 | Hover and pressed backgrounds (rows, chips, buttons, nav items) | 100 ms colour | `ease-out` | instant | `motion-hover` |
| M2 | Download bar fill (row and details pane) | 120 ms per update (events arrive ≤ 10 Hz, so the bar glides between them) | `ease-out` | no easing: jumps to each new value, still updates on every event (`interactions.md` §8) | `motion-progress` |
| M3 | Indeterminate bar (details pane, working states without a percentage) | a 30%-wide segment sweeps left to right every 1.2 s | linear | static: a full-width track at 40% opacity with the phase text; no sweep | `indeterminate-period` |
| M4 | Spinner (`checking`, `verifying`, `installing`, `moving`, `closing-app`, `loading`) | one full turn every 900 ms, rotating the `spinner` arc | linear | the `spinner-static` dotted circle, not rotating | `spinner-period` |
| M5 | Toast in | rises 12 px and fades in over 200 ms | `ease-out` | appears in place, no rise; 100 ms fade at most | `motion-toast-in`, `motion-toast-rise`, `motion-fade` |
| M6 | Toast out (timeout, ✕, or pushed out by a 4th) | fades out over 150 ms, the stack closes up over 150 ms | `ease-in` for the fade, `ease-out` for the stack | disappears; the stack closes up at once | `motion-toast-out` |
| M7 | Docked details pane open/close (`Ctrl+I`, ✕) | width animates over 200 ms; the table reflows with it | `ease-out` (open), `ease-in` (close) | instant | `motion-pane` |
| M8 | Overlay details pane and overlay sidebar (narrow windows) | slides 24 px in from its edge with a fade, 200 ms; the shadow fades with it | `ease-out` (in), `ease-in` (out) | appears in place, ≤ 100 ms fade | `motion-pane`, `motion-pane-slide` |
| M9 | Sheet (Add apps, download chooser) and dialogs | scrim fades in over 150 ms; the card rises 16 px and fades in over 250 ms | `ease-out` | scrim and card appear at once (card ≤ 100 ms fade) | `motion-sheet`, `motion-sheet-rise`, `motion-fade` |
| M10 | Sheet and dialog close | scrim and card fade out over 150 ms | `ease-in` | instant | `motion-sheet-out` |
| M11 | Group collapse/expand (table) | chevron rotates 90° over 100 ms; rows appear/disappear without animating height (virtualised list) | `ease-out` | chevron flips instantly | `motion-hover` |
| M12 | Advanced disclosure, Show more (details pane) | chevron rotates over 100 ms; content appears without height animation | `ease-out` | chevron flips instantly | `motion-hover` |
| M13 | Banners | never animate (spec: `main-window.md` §3) | — | — | — |
| M14 | Row state changes (text, icon, colour) | never animate: a phase change applies immediately; a phase once shown stays ≥ 300 ms (`interactions.md` §8, a timing rule, not an animation) | — | — | — |
| M15 | Focus ring | appears instantly (never animated, so it can't lag behind keyboard focus) | — | — | — |

Exit transitions are shorter than entrances (150 ms vs 200–250 ms) so dismissing feels
immediate. Nothing in the list moves more than 24 px, and nothing flashes; WCAG 2.3.1
(three flashes) cannot be triggered.

### Slint notes for O7

- Easing literals are fine (`ease-out`, `ease-in`, `linear`); Slint has no easing
  property type in a global, so only durations and distances are tokens.
- A slide-in is a `y`/`x` offset plus `opacity`, both animated with the same duration
  token; with reduced motion the offset token is `0px` and the duration `0ms`.
- Spinner: `transform-rotation` driven by `animation-tick()` modulo `Theme.spinner-period`,
  gated on `!Theme.reduced-motion` (see `design/reference/ui/reference.slint`,
  `StatusIcon`). `animation-tick()` keeps the window redrawing while a spinner is
  visible, so only bind it on rows that are actually spinning.
- Progress: `animate width { duration: Theme.motion-progress; easing: ease-out; }`. With
  `0ms` Slint applies the new value immediately.

## Not verified

- Behaviour under the real OS settings on Windows, macOS and Linux: the probes are O7's.
  The reference screen sets `Theme.reduced-motion` from an environment variable
  (`MOLT_REF_REDUCED_MOTION=1`); `design/screenshots/reference-dark-reduced-motion-detail.png`
  shows the static spinner form.
- Whether Slint's built-in widgets (std `ProgressIndicator`, `Spinner`) honour
  `MotionPreference` on macOS and Linux: they will not until the backend reads it there,
  which is why Molt's own components use `Theme.reduced-motion` rather than relying on it.
