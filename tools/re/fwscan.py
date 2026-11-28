#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Static helpers for RP2040 QMK firmware dumps (flash image based at 0x10000000).

Usage:
    fwscan.py pins     <dump.bin> [--end 0xB300]   # candidate pin_t arrays (uint32 < 30)
    fwscan.py refs     <dump.bin> <value> [...]    # aligned literal-pool words == value
    fwscan.py xz       <dump.bin> <out.json>       # find + decompress the Vial definition
    fwscan.py words    <dump.bin> <offset> <count> # hex dump as uint32 / uint16
"""

import argparse
import lzma
import struct
import sys

FLASH_BASE = 0x10000000
XZ_MAGIC = b"\xfd7zXZ\x00"


def load(path):
    with open(path, "rb") as f:
        return f.read()


def firmware_end(data, limit=0x200000):
    """Offset one past the last non-0xFF byte of the first contiguous image."""
    end = 0
    run = 0
    for i, b in enumerate(data[:limit]):
        if b != 0xFF:
            end = i + 1
            run = 0
        else:
            run += 1
            if run > 0x1000 and end:
                break
    return end


def cmd_pins(args):
    data = load(args.file)
    end = args.end or firmware_end(data)
    words = [struct.unpack_from("<I", data, o)[0] for o in range(0, end - 3, 4)]
    for n in (3, 4, 7, 12):
        for i in range(len(words) - n + 1):
            run = words[i : i + n]
            if all(w < 30 for w in run) and len(set(run)) == n:
                before = words[i - 1] if i else None
                after = words[i + n] if i + n < len(words) else None
                # only report maximal runs of exactly n small words
                if (before is not None and before < 30) or (after is not None and after < 30):
                    continue
                print(f"{n} pins @ {i * 4:#07x}: {run}")


def cmd_refs(args):
    data = load(args.file)
    end = firmware_end(data)
    for value in args.values:
        v = int(value, 0)
        hits = [o for o in range(0, end - 3, 4) if struct.unpack_from("<I", data, o)[0] == v]
        print(f"{v:#010x}: " + (", ".join(f"{FLASH_BASE + o:#010x}" for o in hits) or "-"))


def cmd_xz(args):
    data = load(args.file)
    start = data.find(XZ_MAGIC)
    if start < 0:
        sys.exit("no xz stream found")
    dec = lzma.LZMADecompressor(format=lzma.FORMAT_XZ)
    out = dec.decompress(data[start:])
    used = len(data) - start - len(dec.unused_data)
    with open(args.out, "wb") as f:
        f.write(out)
    print(f"xz stream @ {start:#x}, {used} bytes compressed -> {len(out)} bytes -> {args.out}")


def cmd_words(args):
    data = load(args.file)
    off = int(args.offset, 0)
    for i in range(int(args.count, 0)):
        o = off + i * 4
        w = struct.unpack_from("<I", data, o)[0]
        lo, hi = struct.unpack_from("<HH", data, o)
        print(f"{o:#07x} {FLASH_BASE + o:#010x}: {w:#010x}  u16 {lo:#06x} {hi:#06x}")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("pins")
    s.add_argument("file")
    s.add_argument("--end", type=lambda x: int(x, 0))
    s.set_defaults(fn=cmd_pins)
    s = sub.add_parser("refs")
    s.add_argument("file")
    s.add_argument("values", nargs="+")
    s.set_defaults(fn=cmd_refs)
    s = sub.add_parser("xz")
    s.add_argument("file")
    s.add_argument("out")
    s.set_defaults(fn=cmd_xz)
    s = sub.add_parser("words")
    s.add_argument("file")
    s.add_argument("offset")
    s.add_argument("count")
    s.set_defaults(fn=cmd_words)
    args = p.parse_args()
    args.fn(args)


if __name__ == "__main__":
    main()
