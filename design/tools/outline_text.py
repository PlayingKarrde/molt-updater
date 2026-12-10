#!/usr/bin/env python3
"""Turn a line of text into SVG path data using a TrueType (glyf) font.

Used to build the Molt Updater wordmark as outlines, so the SVG does not depend on the
font being installed. Standard library only. Supports simple and composite glyphs and
cmap format 4; ignores hinting and GPOS kerning (pass manual kerning with --kern).

    python3 outline_text.py FONT.ttf "Molt" --size 64 [--x 0] [--y 64] [--tracking 0]
        [--kern "lt=-10"]

Prints one SVG <path d="..."> value on stdout and the advance width on stderr.
"""

import argparse
import struct
import sys


class Font:
    def __init__(self, path):
        self.data = open(path, "rb").read()
        num = struct.unpack(">H", self.data[4:6])[0]
        self.tables = {}
        for i in range(num):
            tag, _, off, length = struct.unpack(">4sIII", self.data[12 + 16 * i : 28 + 16 * i])
            self.tables[tag.decode("latin-1")] = (off, length)
        head = self.tables["head"][0]
        self.upem = struct.unpack(">H", self.data[head + 18 : head + 20])[0]
        self.loc_long = struct.unpack(">h", self.data[head + 50 : head + 52])[0] == 1
        maxp = self.tables["maxp"][0]
        self.num_glyphs = struct.unpack(">H", self.data[maxp + 4 : maxp + 6])[0]
        hhea = self.tables["hhea"][0]
        self.num_hmetrics = struct.unpack(">H", self.data[hhea + 34 : hhea + 36])[0]
        self._read_cmap()

    def _u16(self, off):
        return struct.unpack(">H", self.data[off : off + 2])[0]

    def _i16(self, off):
        return struct.unpack(">h", self.data[off : off + 2])[0]

    def _read_cmap(self):
        base = self.tables["cmap"][0]
        n = self._u16(base + 2)
        sub = None
        for i in range(n):
            plat, enc, off = struct.unpack(">HHI", self.data[base + 4 + 8 * i : base + 12 + 8 * i])
            if (plat, enc) in ((3, 1), (0, 3)) and self._u16(base + off) == 4:
                sub = base + off
                break
        if sub is None:
            raise SystemExit("no cmap format 4 subtable")
        segx2 = self._u16(sub + 6)
        ends = sub + 14
        starts = ends + segx2 + 2
        deltas = starts + segx2
        ranges = deltas + segx2
        self.cmap = {}
        for s in range(segx2 // 2):
            end = self._u16(ends + 2 * s)
            start = self._u16(starts + 2 * s)
            delta = self._i16(deltas + 2 * s)
            roff = self._u16(ranges + 2 * s)
            for c in range(start, end + 1):
                if c == 0xFFFF:
                    continue
                if roff == 0:
                    g = (c + delta) & 0xFFFF
                else:
                    addr = ranges + 2 * s + roff + 2 * (c - start)
                    g = self._u16(addr)
                    if g:
                        g = (g + delta) & 0xFFFF
                self.cmap[c] = g

    def advance(self, gid):
        base = self.tables["hmtx"][0]
        i = min(gid, self.num_hmetrics - 1)
        return self._u16(base + 4 * i)

    def _glyph_range(self, gid):
        loca = self.tables["loca"][0]
        if self.loc_long:
            a, b = struct.unpack(">II", self.data[loca + 4 * gid : loca + 4 * gid + 8])
        else:
            a, b = struct.unpack(">HH", self.data[loca + 2 * gid : loca + 2 * gid + 4])
            a, b = a * 2, b * 2
        glyf = self.tables["glyf"][0]
        return glyf + a, b - a

    def contours(self, gid):
        """Return a list of contours; each is a list of (x, y, on_curve)."""
        off, length = self._glyph_range(gid)
        if length == 0:
            return []
        ncont = self._i16(off)
        if ncont < 0:
            return self._composite(off)
        p = off + 10
        end_pts = [self._u16(p + 2 * i) for i in range(ncont)]
        p += 2 * ncont
        ilen = self._u16(p)
        p += 2 + ilen
        npts = end_pts[-1] + 1 if end_pts else 0
        flags = []
        while len(flags) < npts:
            f = self.data[p]
            p += 1
            flags.append(f)
            if f & 8:
                r = self.data[p]
                p += 1
                flags.extend([f] * r)
        flags = flags[:npts]
        xs, ys = [], []
        v = 0
        for f in flags:
            if f & 2:
                d = self.data[p]
                p += 1
                v += d if f & 16 else -d
            elif not f & 16:
                v += self._i16(p)
                p += 2
            xs.append(v)
        v = 0
        for f in flags:
            if f & 4:
                d = self.data[p]
                p += 1
                v += d if f & 32 else -d
            elif not f & 32:
                v += self._i16(p)
                p += 2
            ys.append(v)
        out, start = [], 0
        for e in end_pts:
            out.append([(xs[i], ys[i], bool(flags[i] & 1)) for i in range(start, e + 1)])
            start = e + 1
        return out

    def _composite(self, off):
        p = off + 10
        out = []
        while True:
            flags, gid = struct.unpack(">HH", self.data[p : p + 4])
            p += 4
            if flags & 1:
                dx, dy = struct.unpack(">hh", self.data[p : p + 4])
                p += 4
            else:
                dx, dy = struct.unpack(">bb", self.data[p : p + 2])
                p += 2
            a, b, c, d = 1.0, 0.0, 0.0, 1.0
            if flags & 8:
                a = d = self._i16(p) / 16384
                p += 2
            elif flags & 0x40:
                a, d = self._i16(p) / 16384, self._i16(p + 2) / 16384
                p += 4
            elif flags & 0x80:
                a, b, c, d = (self._i16(p + 2 * i) / 16384 for i in range(4))
                p += 8
            for cont in self.contours(gid):
                out.append([(a * x + c * y + dx, b * x + d * y + dy, on) for x, y, on in cont])
            if not flags & 0x20:
                break
        return out


def contour_to_path(cont, sx, ox, oy):
    """Quadratic TrueType contour to SVG path commands (y flipped)."""

    def pt(x, y):
        return f"{ox + x * sx:.2f} {oy - y * sx:.2f}"

    n = len(cont)
    if n == 0:
        return ""
    # Start on an on-curve point (or the midpoint of two off-curve points).
    start = next((i for i, c in enumerate(cont) if c[2]), None)
    if start is None:
        x = (cont[0][0] + cont[1][0]) / 2
        y = (cont[0][1] + cont[1][1]) / 2
        pts = [(x, y, True)] + cont
    else:
        pts = cont[start:] + cont[:start]
    cmds = [f"M{pt(pts[0][0], pts[0][1])}"]
    i = 1
    pts = pts + [pts[0]]
    while i < len(pts):
        x, y, on = pts[i]
        if on:
            cmds.append(f"L{pt(x, y)}")
            i += 1
        else:
            nx, ny, non = pts[i + 1] if i + 1 < len(pts) else pts[0]
            if non:
                cmds.append(f"Q{pt(x, y)} {pt(nx, ny)}")
                i += 2
            else:
                mx, my = (x + nx) / 2, (y + ny) / 2
                cmds.append(f"Q{pt(x, y)} {pt(mx, my)}")
                i += 1
    cmds.append("Z")
    return "".join(cmds)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("font")
    ap.add_argument("text")
    ap.add_argument("--size", type=float, default=64)
    ap.add_argument("--x", type=float, default=0)
    ap.add_argument("--y", type=float, default=64, help="baseline")
    ap.add_argument("--tracking", type=float, default=0, help="extra px between glyphs")
    ap.add_argument("--kern", default="", help="comma list like 'lt=-4,Mo=-2' in px")
    args = ap.parse_args()

    font = Font(args.font)
    scale = args.size / font.upem
    kern = {}
    for item in filter(None, args.kern.split(",")):
        pair, val = item.split("=")
        kern[pair] = float(val)

    x = args.x
    parts = []
    for i, ch in enumerate(args.text):
        gid = font.cmap.get(ord(ch), 0)
        for cont in font.contours(gid):
            parts.append(contour_to_path(cont, scale, x, args.y))
        x += font.advance(gid) * scale + args.tracking
        if i + 1 < len(args.text):
            x += kern.get(ch + args.text[i + 1], 0)
    print("".join(parts))
    print(f"advance {x - args.x - args.tracking:.2f}", file=sys.stderr)


if __name__ == "__main__":
    main()
