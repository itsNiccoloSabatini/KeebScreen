use clap::Parser;

/// Configure the display on your QMK/Vial keyboard at runtime.
#[derive(Parser)]
#[command(name = "keebdisplay", version, about)]
struct Cli {}

fn main() -> anyhow::Result<()> {
    let _cli = Cli::parse();
    Ok(())
}
