//! `podgo` — one binary for the POD Go and HX / Helix family: CLI and,
//! with the default `gui` feature, the egui desktop editor.

// Clap's generated `Command` builder for the growing CLI is stack-heavy in
// debug builds; the CLI process starts once and this is not a hot path.
#![allow(unknown_lints, clippy::large_unopt_stack_frames)]

mod cli;
#[cfg(feature = "gui")]
mod gui;

fn main() {
    if let Err(error) = cli::run() {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}
