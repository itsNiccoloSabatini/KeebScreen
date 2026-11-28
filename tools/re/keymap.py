#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Decode a QMK keymap array (uint16 keycodes) from a firmware dump.

Keycode names come from the vial-qmk submodule's quantum/keycodes.h, so they
match the QMK version the firmware was built with.

Usage:
    keymap.py <dump.bin> --offset 0x96fa --layers 1 --rows 3 --cols 4
        [--keycodes firmware/vial-qmk/quantum/keycodes.h] [--json out.json]
"""

import argparse
import json
import re
import struct
from pathlib import Path

DEFAULT_KEYCODES = Path(__file__).resolve().parents[2] / "firmware/vial-qmk/quantum/keycodes.h"

MODS = ["LCTL", "LSFT", "LALT", "LGUI"]


def load_keycodes(path):
    """Map value -> shortest name, plus name -> value for range bases."""
    text = Path(path).read_text()
    values = {}
    for name, value in re.findall(r"^\s+(\w+)\s*=\s*(0x[0-9A-Fa-f]+),", text, re.M):
        values[name] = int(value, 16)
    for alias, target in re.findall(r"^#define\s+(\w+)\s+(\w+)\s*$", text, re.M):
        if target in values:
            values.setdefault(alias, values[target])
    names = {}
    for name, value in values.items():
        current = names.get(value)
        if current is None or len(name) < len(current) or (
            len(name) == len(current) and name < current
        ):
            names[value] = name
    return names, values


def mod_name(bits):
    right = bits & 0x10
    parts = [m for i, m in enumerate(MODS) if bits & (1 << i)]
    if right:
        parts = ["R" + p[1:] for p in parts]
    return "|".join(f"MOD_{p}" for p in parts) or "0"


def decode(kc, names, base):
    if kc in names:
        return names[kc]

    def basic(k):
        return names.get(k, f"{k:#06x}")

    ranges = [
        ("QK_MODS", 0x1FFF, lambda o: f"MODS({mod_name(o >> 8)}, {basic(o & 0xFF)})"),
        ("QK_MOD_TAP", 0x1FFF, lambda o: f"MT({mod_name(o >> 8)}, {basic(o & 0xFF)})"),
        ("QK_LAYER_TAP", 0x0FFF, lambda o: f"LT({o >> 8}, {basic(o & 0xFF)})"),
        ("QK_LAYER_MOD", 0x01FF, lambda o: f"LM({o >> 5}, {mod_name(o & 0x1F)})"),
        ("QK_TO", 0x1F, lambda o: f"TO({o})"),
        ("QK_MOMENTARY", 0x1F, lambda o: f"MO({o})"),
        ("QK_DEF_LAYER", 0x1F, lambda o: f"DF({o})"),
        ("QK_TOGGLE_LAYER", 0x1F, lambda o: f"TG({o})"),
        ("QK_ONE_SHOT_LAYER", 0x1F, lambda o: f"OSL({o})"),
        ("QK_LAYER_TAP_TOGGLE", 0x1F, lambda o: f"TT({o})"),
        ("QK_MACRO", 0x7F, lambda o: f"M{o}"),
        ("QK_KB", 0x3F, lambda o: f"QK_KB_{o}"),
        ("QK_USER", 0x3F, lambda o: f"QK_USER_{o}"),
    ]
    for name, span, fmt in ranges:
        start = base.get(name)
        if start is not None and start <= kc <= start + span:
            return fmt(kc - start)
    return f"{kc:#06x}"


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("file")
    p.add_argument("--offset", type=lambda x: int(x, 0), required=True)
    p.add_argument("--layers", type=int, default=1)
    p.add_argument("--rows", type=int, required=True)
    p.add_argument("--cols", type=int, required=True)
    p.add_argument("--keycodes", default=DEFAULT_KEYCODES)
    p.add_argument("--json", help="also write the decoded layers here")
    args = p.parse_args()

    data = Path(args.file).read_bytes()
    names, base = load_keycodes(args.keycodes)
    per_layer = args.rows * args.cols
    layers = []
    for layer in range(args.layers):
        start = args.offset + layer * per_layer * 2
        raw = struct.unpack_from(f"<{per_layer}H", data, start)
        grid = [
            [decode(raw[r * args.cols + c], names, base) for c in range(args.cols)]
            for r in range(args.rows)
        ]
        layers.append({"layer": layer, "offset": start, "raw": list(raw), "keys": grid})
        print(f"layer {layer} @ {start:#x}")
        width = max(len(k) for row in grid for k in row)
        for row in grid:
            print("  " + " ".join(k.ljust(width) for k in row))
    if args.json:
        Path(args.json).write_text(json.dumps(layers, indent=2) + "\n")
        print(f"wrote {args.json}")


if __name__ == "__main__":
    main()
