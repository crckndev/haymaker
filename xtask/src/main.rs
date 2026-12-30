//! Project chores: `cargo xtask <command>`.

mod audit;
mod package;

use std::process::ExitCode;

const HELP: &str = "\
cargo xtask audit [FILE or FOLDER]...
    Looks for personal details and secrets. Checks the repository when given nothing.

cargo xtask package
    Builds the programs, checks them, and puts them into a zip file and an installer.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((command, rest)) if command == "audit" => audit::run(rest),
        Some((command, _)) if command == "package" => package::run(),
        _ => {
            println!("{HELP}");
            ExitCode::FAILURE
        }
    }
}
