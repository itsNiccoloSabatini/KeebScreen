# https://devenv.sh/getting-started
{
  pkgs,
  lib,
  config,
  ...
}:
let
  # Loaded at runtime (dlopen) by the native GUI (winit + wgpu).
  guiRuntimeLibs = with pkgs; [
    dbus # rfd opens libdbus-1 at runtime for the xdg-desktop-portal file dialogs
    libGL
    libxkbcommon
    vulkan-loader
    wayland
    libx11
    libxcursor
    libxi
    libxrandr
  ];
in
{
  # https://devenv.sh/languages/
  # Rust stable via rust-overlay (devenv.yaml), with the wasm target needed
  # later by the egui/WebHID build.
  languages.rust = {
    enable = true;
    channel = "stable";
    targets = [ "wasm32-unknown-unknown" ];
    components = [
      "rustc"
      "cargo"
      "clippy"
      "rustfmt"
      "rust-analyzer"
      "rust-src"
    ];
  };

  # https://devenv.sh/basics/
  env = {
    # Faster linking, dev shell only
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS = "-C link-arg=-fuse-ld=lld";
    # QMK CLI operates on the vial-qmk submodule
    QMK_HOME = "${config.devenv.root}/firmware/vial-qmk";
    # Native GUI: windowing/graphics libs, plus the host GPU driver on NixOS.
    LD_LIBRARY_PATH = "${lib.makeLibraryPath guiRuntimeLibs}:/run/opengl-driver/lib";
  };

  # https://devenv.sh/packages/
  packages = with pkgs; [
    codespell
    git
    just
    onefetch
    python3
    tinyxxd
    # Rust
    bacon
    cargo-audit
    cargo-machete
    cargo-outdated
    lld
    # Host tool (hidapi needs libudev via pkg-config)
    pkg-config
    udev
    # Firmware
    qmk
    gcc-arm-embedded
    picotool
    # Wasm GUI (later phases)
    trunk
  ];

  # https://devenv.sh/git-hooks/
  git-hooks.hooks = {
    # Files
    check-symlinks.enable = true;
    # Rust
    rustfmt.enable = true;
    # Shell
    shellcheck.enable = true;
    # Nix
    deadnix.enable = true;
    nil.enable = true;
    nixfmt.enable = true;
    statix.enable = true;
    # TOML
    taplo.enable = true;
    check-toml.enable = true;
    # YAML
    check-yaml.enable = true;
    yamlfmt = {
      enable = true;
      settings.lint-only = false;
    };
    # Misc. formats
    check-json.enable = true;
    markdownlint = {
      enable = true;
      settings.configuration = {
        # https://github.com/DavidAnson/markdownlint/blob/main/schema/.markdownlint.jsonc
        MD013 = {
          # MD013/line-length : Line length : https://github.com/DavidAnson/markdownlint/blob/v0.40.0/doc/md013.md
          line_length = 100;
          code_blocks = false;
          tables = false;
          headings = false;
        };
      };
    };
    # Hyperlinks
    check-vcs-permalinks.enable = true;
    # EditorConfig
    editorconfig-checker.enable = true; # https://EditorConfig.org
    end-of-file-fixer.enable = true;
    trim-trailing-whitespace.enable = true;
    mixed-line-endings.enable = true;
    # Git
    commitizen.enable = true; # https://www.conventionalcommits.org/en/v1.0.0/#summary
    check-merge-conflicts.enable = true;
    check-added-large-files.enable = true;
    # Security
    ripsecrets.enable = true;
    detect-private-keys.enable = true;
  };

  enterShell = ''
    # set -x  # for debugging

    onefetch --no-color-palette --no-title --exclude "firmware/vial-qmk/**"

    echo "Run 'just' often, to catch problems before committing."
    echo ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~
  '';
}
