//! Project chores: `cargo xtask <command>`.

mod audit;

use std::process::ExitCode;

const HELP: &str = "\
cargo xtask audit [FILE or FOLDER]...
    Looks for personal details and secrets. Checks the repository when given nothing.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((command, rest)) if command == "audit" => audit::run(rest),
        _ => {
            println!("{HELP}");
            ExitCode::FAILURE
        }
    }
}
