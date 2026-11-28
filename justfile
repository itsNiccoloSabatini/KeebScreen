# KeebDisplay task runner — `just --list` for an overview.

# Board profile under boards/ to build/link/flash.
board := "khor_mtt"

# Vial keymap name inside the board profile.
# TODO: confirm once the board profile has a real keymap.
keymap := "vial"

qmk_dir := justfile_directory() / "firmware/vial-qmk"
cli := "cargo run --quiet --release -p keebdisplay-cli --"

default:
    @just --list

# Init the vial-qmk submodule and its own nested submodules (slow: ChibiOS, pico-sdk, ...).
submodules:
    git submodule update --init firmware/vial-qmk
    make -C {{qmk_dir}} git-submodule

# Symlink boards/<board> into vial-qmk/keyboards/ (the submodule itself stays untouched).
link:
    ln -sfn ../../../boards/{{board}} {{qmk_dir}}/keyboards/{{board}}
    @echo "linked boards/{{board}} -> firmware/vial-qmk/keyboards/{{board}}"

# Build the Vial firmware for <board>.
fw: link
    make -C {{qmk_dir}} {{board}}:{{keymap}}

# Flash a UF2 with picotool. Put the board in BOOTSEL mode first (hold BOOT while plugging in).
flash file=(qmk_dir / (board + "_" + keymap + ".uf2")):
    @echo "Flashing {{file}} — the board must be in BOOTSEL mode."
    picotool load -x "{{file}}"

# (`picotool save -a` would dump the whole flash instead of the program region.)
# Back up the program flash of a board in BOOTSEL mode to backups/<timestamp>.bin.
backup:
    mkdir -p backups
    picotool save -p "backups/$(date +%Y%m%d-%H%M%S).bin"

# Show everything picotool knows about the connected board (BOOTSEL mode).
info:
    picotool info -a

# Render a firmware dump as SSD1306 page-format PNGs (default: latest backup).
render width file="":
    #!/usr/bin/env bash
    set -euo pipefail
    f="{{file}}"
    if [ -z "$f" ]; then f="$(ls -1t backups/*.bin | head -n1)"; fi
    {{cli}} dump render "$f" --width {{width}}

# Extract a region of a dump to assets/private/ (.bin + preview PNG). Offsets accept 0x-hex.
extract offset len width file="":
    #!/usr/bin/env bash
    set -euo pipefail
    f="{{file}}"
    if [ -z "$f" ]; then f="$(ls -1t backups/*.bin | head -n1)"; fi
    {{cli}} dump extract "$f" --offset {{offset}} --len {{len}} --width {{width}}

# Run the Rust test suite.
test:
    cargo test --workspace
