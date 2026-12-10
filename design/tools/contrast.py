#!/usr/bin/env python3
"""WCAG 2.2 contrast check for Molt Updater's design tokens.

Reads every colour token from apps/molt-updater/ui/theme.slint (lines of the form
`out property <color> name: dark ? #DARK : #LIGHT;`), adds the Fluent and Cupertino
palettes of Slint 1.19.1 (copied from i-slint-compiler-1.19.1/widgets/*/styling.slint),
and checks every pair below in both schemes.

    python3 design/tools/contrast.py                 # table on stdout, exit 1 on failure
    python3 design/tools/contrast.py --write design/contrast.md

Targets (docs/ux/accessibility.md §3, never loosened here):
    text   4.5:1   body, status, table, muted-but-informative and placeholder text
    large  3:1     text >= 18.66 px bold or >= 24 px
    ui     3:1     state icons, focus rings, input/checkbox outlines, progress fill vs
                   track, selection indication (WCAG 1.4.11)
    info   none    informative only (brand, platform widgets we don't control)
Colours with alpha are composited over the pair's background first.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
THEME = ROOT / "apps/molt-updater/ui/theme.slint"
TARGET = {"text": 4.5, "large": 3.0, "ui": 3.0, "info": 0.0}

# Slint 1.19.1 style palettes (light, dark). Only the entries the pairs use.
PLATFORM = {
    "fluent.background": ("#FAFAFA", "#1C1C1C"),
    "fluent.alternate-background": ("#F0F0F0", "#2C2C2C"),
    "fluent.foreground": ("#000000E6", "#FFFFFF"),
    "fluent.text-secondary": ("#00000099", "#FFFFFFC9"),  # LineEdit placeholder
    "fluent.accent-background": ("#005FB8", "#60CDFF"),
    "fluent.accent-foreground": ("#FFFFFF", "#000000"),
    "fluent.control-background": ("#FFFFFFB3", "#FFFFFF0F"),  # over fluent.background
    "cupertino.background": ("#F0F0F0", "#262626"),
    "cupertino.alternate-background": ("#E7E7E7", "#2C2C2E"),
    "cupertino.foreground": ("#1C1C1E", "#F2F2F7"),
    "cupertino.foreground-secondary": ("#1C1C1E99", "#F2F2F799"),  # LineEdit placeholder
    "cupertino.control-background": ("#F2F2F7", "#636366"),
    "cupertino.accent-background": ("#326CCF", "#326CCF"),
    "cupertino.accent-foreground": ("#E7E7E7", "#E7E7E7"),
    # Brand art (design/brand), constant in both schemes.
    "brand.tile": ("#0E454A", "#0E454A"),
    "brand.mint": ("#5EEAD4", "#5EEAD4"),
    "brand.sage": ("#8DB7B3", "#8DB7B3"),
    "brand.tile-top": ("#11545A", "#11545A"),  # lightest stop of the large icon's tile
    "brand.mint-low": ("#2CCFB8", "#2CCFB8"),  # darkest stop of the large icon's new shell
    "brand.sage-large": ("#7FA9A5", "#7FA9A5"),
    "brand.wordmark-light": ("#0A3236", "#0A3236"),
    "brand.wordmark-light-2": ("#33585B", "#33585B"),
    "brand.wordmark-dark": ("#F2FBFA", "#F2FBFA"),
    "brand.wordmark-dark-2": ("#A9CBC7", "#A9CBC7"),
    "white": ("#FFFFFF", "#FFFFFF"),
    "near-black": ("#1C1C1C", "#1C1C1C"),
}

SURFACES = ["surface-sunken", "surface", "surface-raised", "row-hover", "row-selected", "row-selected-hover"]
PLATFORM_SURFACES = [
    "fluent.background",
    "fluent.alternate-background",
    "cupertino.background",
    "cupertino.alternate-background",
]
ALL_SURFACES = SURFACES + PLATFORM_SURFACES

# (group, foreground, [backgrounds], kind, where it is used)
PAIRS = [
    ("Text", "text", ALL_SURFACES, "text", "primary text"),
    ("Text", "text-secondary", ALL_SURFACES, "text", "owner, versions' context, ages, help"),
    ("Text", "text-tertiary", ALL_SURFACES, "text", "placeholders, shortcut hints, counts"),
    ("Text", "link", ALL_SURFACES, "text", "links, link buttons"),
    ("Text", "text", ["badge", "code-block", "accent-subtle"], "text", "badge, code, active chip"),
    ("Text", "text-secondary", ["badge", "code-block"], "text", "type badge label, code comments"),
    ("Text", "text-on-accent", ["accent", "accent-hover"], "text", "custom accent button label"),
    ("Status text", "muted", ALL_SURFACES, "text", "muted role (idle, queued, skipped, paused)"),
    ("Status text", "working", ALL_SURFACES, "text", "working role (checking, downloading...)"),
    ("Status text", "success", ALL_SURFACES, "text", "success role (up to date, updated)"),
    ("Status text", "info", ALL_SURFACES, "text", "info role (update available)"),
    ("Status text", "warning", ALL_SURFACES, "text", "warning role (attention states)"),
    ("Status text", "danger", ALL_SURFACES, "text", "danger role (failed, bad token)"),
    ("Banners and notices", "text", ["info-subtle", "success-subtle", "warning-subtle", "danger-subtle"], "text", "banner and notice body"),
    ("Banners and notices", "info", ["info-subtle"], "text", "info banner icon and title"),
    ("Banners and notices", "success", ["success-subtle"], "text", "success notice icon and title"),
    ("Banners and notices", "warning", ["warning-subtle"], "text", "warning banner icon and title"),
    ("Banners and notices", "danger", ["danger-subtle"], "text", "danger banner icon and title"),
    ("Banners and notices", "accent", ["accent-subtle"], "text", "accent banner (Molt update) icon and title"),
    ("Non-text", "focus-ring", SURFACES + ["accent-subtle", "badge"], "ui", "2 px focus ring"),
    ("Non-text", "border-strong", SURFACES + PLATFORM_SURFACES, "ui", "input, checkbox, chip outline"),
    ("Non-text", "accent", SURFACES, "ui", "selection bar, checked box, active chip border"),
    ("Non-text", "text-on-accent", ["accent"], "ui", "check mark inside a checked box"),
    ("Non-text", "working", ["progress-track"], "ui", "progress fill vs track"),
    ("Non-text", "accent", ["row-selected"], "ui", "selection bar vs the selected row tint"),
    ("Platform widgets", "fluent.foreground", SURFACES, "text", "Fluent widget text on our surfaces"),
    ("Platform widgets", "cupertino.foreground", SURFACES, "text", "Cupertino widget text on our surfaces"),
    ("Platform widgets", "fluent.accent-foreground", ["fluent.accent-background"], "info", "Fluent primary button (not ours)"),
    ("Platform widgets", "cupertino.accent-foreground", ["cupertino.accent-background"], "info", "Cupertino primary button (not ours)"),
    ("Platform widgets", "fluent.text-secondary", ["fluent.control-background"], "info", "Fluent LineEdit placeholder (not ours)"),
    ("Platform widgets", "cupertino.foreground-secondary", ["cupertino.control-background"], "info", "Cupertino LineEdit placeholder (not ours)"),
    ("Brand", "brand.mint", ["brand.tile"], "ui", "new shell on the icon tile"),
    ("Brand", "brand.sage", ["brand.tile"], "ui", "old shell on the icon tile"),
    ("Brand", "brand.mint-low", ["brand.tile-top"], "ui", "large icon: new shell, worst stops"),
    ("Brand", "brand.sage-large", ["brand.tile-top"], "ui", "large icon: old shell, worst stop"),
    ("Brand", "brand-shell", ["white", "near-black"], "info", "mark without tile (light file on white, dark file on near-black)"),
    ("Brand", "brand.wordmark-light", ["white"], "large", "wordmark on light"),
    ("Brand", "brand.wordmark-light-2", ["white"], "large", "wordmark 'Updater' on light"),
    ("Brand", "brand.wordmark-dark", ["near-black"], "large", "wordmark on dark"),
    ("Brand", "brand.wordmark-dark-2", ["near-black"], "large", "wordmark 'Updater' on dark"),
]

LINE = re.compile(r"out property <color>\s+([a-z0-9-]+):\s*dark \? (#[0-9A-Fa-f]{6,8}) : (#[0-9A-Fa-f]{6,8});")


def load_tokens():
    tokens = {}
    for m in LINE.finditer(THEME.read_text()):
        tokens[m.group(1)] = (m.group(3), m.group(2))  # (light, dark)
    tokens.update(PLATFORM)
    return tokens


def rgba(hexstr):
    h = hexstr.lstrip("#")
    r, g, b = (int(h[i : i + 2], 16) / 255 for i in (0, 2, 4))
    a = int(h[6:8], 16) / 255 if len(h) == 8 else 1.0
    return r, g, b, a


def over(fg, bg):
    r, g, b, a = fg
    br, bgc, bb, _ = bg
    return (r * a + br * (1 - a), g * a + bgc * (1 - a), b * a + bb * (1 - a), 1.0)


def luminance(c):
    def ch(v):
        return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4

    r, g, b, _ = c
    return 0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)


def resolve(tokens, name, scheme, base=None):
    value = tokens[name][scheme]
    c = rgba(value)
    if c[3] < 1.0:
        if base is None:
            # Translucent backgrounds sit on their style's window background.
            base = rgba(tokens["cupertino.background" if name.startswith("cupertino") else "fluent.background"][scheme])
        c = over(c, base)
    return c


def ratio(a, b):
    la, lb = luminance(a), luminance(b)
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


def hexof(c):
    return "#" + "".join(f"{round(v * 255):02X}" for v in c[:3])


def run():
    tokens = load_tokens()
    rows, failures = [], []
    lowest = {0: (99, None), 1: (99, None)}
    for group, fg, bgs, kind, use in PAIRS:
        for bg in bgs:
            res = []
            for scheme in (0, 1):
                b = resolve(tokens, bg, scheme)
                f = resolve(tokens, fg, scheme, b)
                r = ratio(f, b)
                ok = r >= TARGET[kind]
                res.append((r, ok, hexof(f), hexof(b)))
                if not ok:
                    failures.append((group, fg, bg, ("light", "dark")[scheme], r, TARGET[kind]))
                if kind != "info" and r < lowest[scheme][0]:
                    lowest[scheme] = (r, f"{fg} on {bg}")
            rows.append((group, fg, bg, kind, use, res))
    return rows, failures, lowest


def render(rows, failures, lowest):
    out = []
    out.append("# Contrast evidence (WP-U2)\n")
    out.append("Generated by `python3 design/tools/contrast.py --write design/contrast.md` from")
    out.append("`apps/molt-updater/ui/theme.slint` and the Slint 1.19.1 Fluent and Cupertino palettes.")
    out.append("Do not edit by hand. WCAG 2.2 relative-luminance contrast; translucent colours are")
    out.append("composited over the pair's background first.\n")
    out.append("Targets: **text** 4.5:1 · **large** 3:1 · **ui** (non-text, WCAG 1.4.11) 3:1 · **info**: reported, no target (brand art, or platform widgets Molt doesn't draw).\n")
    req = [r for r in rows if r[3] != "info"]
    n = sum(2 for _ in req)
    out.append(f"**Result: {n - len([f for f in failures if f[5] > 0])} of {n} required checks pass.**  ")
    out.append(f"Lowest required ratio, light: **{lowest[0][0]:.2f}:1** ({lowest[0][1]}).  ")
    out.append(f"Lowest required ratio, dark: **{lowest[1][0]:.2f}:1** ({lowest[1][1]}).\n")
    for kind, label in (("text", "text (4.5:1)"), ("ui", "non-text (3:1)")):
        for scheme, name in ((0, "light"), (1, "dark")):
            r, fg, bg = min((row[5][scheme][0], row[1], row[2]) for row in rows if row[3] == kind)
            out.append(f"- Lowest {label}, {name}: {r:.2f}:1 (`{fg}` on `{bg}`)")
    out.append("")
    if failures:
        out.append("## Failures\n")
        for g, fg, bg, sch, r, t in failures:
            out.append(f"- {sch}: `{fg}` on `{bg}` = {r:.2f}:1 (needs {t}:1)")
        out.append("")
    group = None
    for g, fg, bg, kind, use, res in rows:
        if g != group:
            group = g
            out.append(f"\n## {g}\n")
            out.append("| Foreground | Background | Kind | Light | Dark | Used for |")
            out.append("|---|---|---|---|---|---|")
        cells = []
        for r, ok, f, b in res:
            mark = "" if kind == "info" else (" ✓" if ok else " **✗**")
            cells.append(f"{r:.2f}{mark} <sub>{f}/{b}</sub>")
        out.append(f"| `{fg}` | `{bg}` | {kind} | {cells[0]} | {cells[1]} | {use} |")
    out.append("")
    return "\n".join(out)


def main():
    rows, failures, lowest = run()
    text = render(rows, failures, lowest)
    required_failures = [f for f in failures if f[5] > 0]
    if "--write" in sys.argv:
        Path(sys.argv[sys.argv.index("--write") + 1]).write_text(text)
        print(f"wrote; {len(required_failures)} failures; lowest light {lowest[0][0]:.2f} ({lowest[0][1]}), dark {lowest[1][0]:.2f} ({lowest[1][1]})")
    else:
        print(text)
    for f in required_failures:
        print(f"FAIL {f[3]}: {f[1]} on {f[2]} = {f[4]:.2f} (needs {f[5]})", file=sys.stderr)
    sys.exit(1 if required_failures else 0)


if __name__ == "__main__":
    main()
