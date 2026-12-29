//! Measures what recording costs a game.
//!
//! `bench ab` runs a stand-in game that keeps the GPU full, switches a recorder on and off in
//! random order, and reports the difference with its uncertainty.

mod ab;
mod args;
mod check;
mod clicks;
mod game;
mod record;
mod usage;

use args::Args;
use std::process::ExitCode;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const HELP: &str = "\
bench game    [--ms 4] [--cap FPS] [--log FILE] [--clicks] [--out-of-sight] [--main-screen]
bench record  --window HWND [--capture queue:N|gap:MS|monitor:N|screen]
              [--convert pixel|compute|video] [--preset 1-7] [--fps 60] [--out FILE] [--seconds N | --control] [--gpu-time]
bench ab      [--ms 4] [--pairs 6] [--block 4] [--main-screen] [--run CAPTURE/CONVERT/PRESET]...
bench full    Every method on the main screen, about ten minutes. Leave the PC alone meanwhile.
bench check   FILE [--fps 60]";

fn main() -> ExitCode {
    let mut args = Args::from_env();
    let result = match args.command().as_deref() {
        Some("game") => game::run(&mut args),
        Some("record") => record::command(&mut args),
        Some("ab") => ab::run(&mut args),
        Some("full") => ab::full(&mut args),
        Some("check") => check::run(&mut args),
        _ => {
            println!("{HELP}");
            return ExitCode::FAILURE;
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
