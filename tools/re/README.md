# Reverse-engineering helpers

Static-analysis scripts for QMK/Vial firmware dumps of RP2040 boards (flash
image based at `0x10000000`). They only read files; nothing talks to a
device.

| Script            | Purpose                                                       |
| ----------------- | ------------------------------------------------------------- |
| `fwscan.py pins`  | candidate `pin_t` arrays (runs of small `uint32`)             |
| `fwscan.py refs`  | literal-pool words equal to an address/value                  |
| `fwscan.py xz`    | find and decompress the Vial keyboard definition              |
| `fwscan.py words` | dump a region as `uint32`/`uint16`                            |
| `keymap.py`       | decode a `keymaps[][rows][cols]` array into QMK keycode names |

Write every output (disassembly, extracted JSON, keymaps) to `backups/` or
`assets/private/`, which are git-ignored: dumps contain third-party code
and trademarks.

See [`boards/khor_mtt/README.md`](../../boards/khor_mtt/README.md) for a
worked example.
