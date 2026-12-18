//! `podgo` — one binary for the POD Go and HX / Helix family: CLI and,
//! with the default `gui` feature, the egui desktop editor.

mod cli;
#[cfg(feature = "gui")]
mod gui;

fn main() {
    if let Err(error) = cli::run() {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}
