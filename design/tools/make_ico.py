#!/usr/bin/env python3
"""Write a Windows .ico whose entries are the given square PNG files (PNG-compressed).

    python3 make_ico.py out.ico icon-16.png icon-32.png ... icon-256.png
"""
import struct
import sys


def png_size(blob):
    if blob[:8] != b"\x89PNG\r\n\x1a\n":
        raise SystemExit("not a PNG")
    return struct.unpack(">II", blob[16:24])


def main():
    out, files = sys.argv[1], sys.argv[2:]
    blobs = [open(f, "rb").read() for f in files]
    header = struct.pack("<HHH", 0, 1, len(blobs))
    offset = 6 + 16 * len(blobs)
    entries, data = b"", b""
    for blob in blobs:
        w, h = png_size(blob)
        entries += struct.pack("<BBBBHHII", w % 256, h % 256, 0, 0, 1, 32, len(blob), offset + len(data))
        data += blob
    open(out, "wb").write(header + entries + data)


if __name__ == "__main__":
    main()
