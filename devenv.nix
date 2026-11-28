{ pkgs, config, ... }:

{
  # Rust stable (via rust-overlay, declared in devenv.yaml) with the wasm
  # target needed later by the egui/WebHID build.
  languages.rust = {
    enable = true;
    channel = "stable";
    targets = [ "wasm32-unknown-unknown" ];
    components = [ "rustc" "cargo" "clippy" "rustfmt" "rust-analyzer" "rust-src" ];
  };

  packages = with pkgs; [
    # firmware
    qmk
    gcc-arm-embedded
    picotool
    # host tool (hidapi needs libudev via pkg-config)
    pkg-config
    udev
    # wasm GUI (later phases)
    trunk
    # task runner
    just
  ];

  # QMK CLI operates on the vial-qmk submodule.
  env.QMK_HOME = "${config.devenv.root}/firmware/vial-qmk";

  enterShell = ''
    echo "keebdisplay dev shell — run 'just --list' for available recipes"
  '';
}
