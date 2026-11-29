# KeebScreen task runner — `just --list` for an overview.

# Board profile under boards/ to build/link/flash.
board := "khor_mtt"

# Vial keymap name inside the board profile.
keymap := "vial"

qmk_dir := justfile_directory() / "firmware/vial-qmk"
cli := "cargo run --quiet --release -p keebscreen-cli --"

default: check

# Run linters and tests. Better to be done before commit
check: spell lint test fw-test
    @ echo -n "Ready to commit! "
    @ echo -n "🎆🎇🎉🎊🚀🎯🏅🥂🍾🍻" | grep -o . | shuf -n1

# Find common misspellings
spell:
    codespell

# Fix common misspellings
spell-fix:
    @ echo "In case of false positives: add exceptions to `.codespellrc`"
    codespell -wi3

# Run all git hooks on all files, then clippy (native and wasm)
lint:
    prek run --all-files
    just clippy
    just clippy-web

# Format Rust code
fmt:
    cargo fmt --all

# Check Rust formatting
fmt-check:
    cargo fmt --all --check

# Lint Rust code, warnings are errors
clippy:
    cargo clippy --workspace --all-targets -- -D warnings

# Lint the web build of the GUI (WebHID code only compiles for wasm)
clippy-web:
    cargo clippy -p keebscreen-gui --target wasm32-unknown-unknown -- -D warnings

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

# Run the firmware module's host tests (fake OLED + fake flash, no hardware).
fw-test:
    make -C firmware/modules/keebscreen/tests

# Turn a 512-byte SSD1306 logo (from your own backup) into the git-ignored logo_private.h.
logo src="assets/private/khor_fw_full_0x9712_w128.bin":
    python3 tools/logo_header.py "{{src}}" "boards/{{board}}/keymaps/{{keymap}}/logo_private.h"
    @# make's dependency files don't know about a header that didn't exist: force a rebuild.
    touch "boards/{{board}}/keymaps/{{keymap}}/keymap.c"

# Flash a UF2 with picotool. Put the board in BOOTSEL mode first (hold BOOT while plugging in).
flash file=(qmk_dir / (board + "_" + keymap + ".uf2")):
    @echo "Flashing {{file}} — the board must be in BOOTSEL mode."
    picotool load -x "{{file}}"

# (QMK images carry no binary info, so `save -p` finds nothing: dump the whole flash.)
# Back up the entire flash of a board in BOOTSEL mode to backups/<timestamp>.bin.
backup:
    mkdir -p backups
    picotool save -a "backups/$(date +%Y%m%d-%H%M%S).bin"

# Print (does NOT run) the commands that restore a full-flash backup made with `just backup`.
restore file:
    @echo "WARNING: this overwrites the ENTIRE 2 MB flash (firmware and saved keymap)."
    @echo "Put the board in BOOTSEL mode, then run:"
    @echo
    @echo "  picotool load -t bin -o 0x10000000 \"{{file}}\""
    @echo "  picotool reboot"

# Show everything picotool knows about the connected board (BOOTSEL mode).
info:
    picotool info -a

# (`len` limits the bytes rendered, "" = whole file; extra options go to `keebscreen dump render`.)
# Render a dump as SSD1306 pages, e.g. `just render backups/x.bin 128 0x40000 --scale 2`.
render file width len="" *opts:
    {{cli}} dump render "{{file}}" --width {{width}} {{ if len == "" { "" } else { "--len " + len } }} {{opts}}

# Extract a region of a dump to assets/private/ (.bin + preview PNG). Offsets accept 0x-hex.
extract file offset len width *opts:
    mkdir -p assets/private
    {{cli}} dump extract "{{file}}" --offset {{offset}} --len {{len}} --width {{width}} {{opts}}

# Run the desktop GUI.
gui:
    KEEBSCREEN_BACKUPS="{{ justfile_directory() }}/backups" cargo run --release -p keebscreen-gui

# Serve the web GUI (wasm + WebHID, Chromium-based browsers) on http://127.0.0.1:8080.
web:
    cd crates/keebscreen-gui && trunk serve --address 127.0.0.1 --port 8080

# Build the web GUI into crates/keebscreen-gui/dist/.
web-build:
    cd crates/keebscreen-gui && trunk build --release

# Run the Rust test suite.
test:
    cargo test --workspace

# Remove unused devenv files
clean:
    devenv gc

# Update development environment and commit changes to devenv.lock
update-devenv:
    devenv update
    -prek run -qq --no-progress --files devenv.lock
    git add devenv.lock
    git status --short
    @echo 'Now commit with: git commit -m "chore(devenv): update"'

# Print help about 'just'
help:
    @ just --list
    @ echo "More help: https://just.systems/man/en"
