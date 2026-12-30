//! Puts everything that someone needs to run the program into one zip file, and into an installer.

use crate::audit;
use std::path::Path;
use std::process::{Command, ExitCode};

const PROGRAMS: [&str; 2] = ["haymaker.exe", "engine.exe"];
const TEXTS: [&str; 3] = ["LICENSE", "NOTICES.md", "README.md"];

pub fn run() -> ExitCode {
    match make() {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("package: {problem}");
            ExitCode::FAILURE
        }
    }
}

fn make() -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let cargo = std::env::var_os("CARGO").unwrap_or("cargo".into());
    let built = Command::new(&cargo)
        .args([
            "build",
            "--release",
            "--locked",
            "-p",
            "app",
            "-p",
            "engine",
        ])
        .status()
        .map_err(text)?;
    if !built.success() {
        return Err("the programs could not be built".into());
    }
    let target = Path::new("target");
    let place = target.join("package");
    let folder = place.join("Haymaker");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).map_err(text)?;
    for program in PROGRAMS {
        std::fs::copy(target.join("release").join(program), folder.join(program)).map_err(text)?;
    }
    for file in TEXTS {
        std::fs::copy(file, folder.join(file)).map_err(text)?;
    }
    // Before it is packed, because nothing can be found inside of a zip file.
    let checked = audit::run(&[folder.to_string_lossy().into_owned()]);
    if checked != ExitCode::SUCCESS {
        return Err("this must not be given to anyone".into());
    }
    let packed = Command::new("tar")
        .current_dir(&place)
        .args(["-a", "-c", "-f", "Haymaker.zip", "Haymaker"])
        .status()
        .map_err(text)?;
    if !packed.success() {
        return Err("the zip file could not be made".into());
    }
    println!("{}", place.join("Haymaker.zip").display());

    // The installer holds the same files, so it can only be built after them.
    let built = Command::new(&cargo)
        .args(["build", "--release", "--locked", "-p", "setup"])
        .env(
            "HAYMAKER_FILES",
            std::path::absolute(&folder).map_err(text)?,
        )
        .status()
        .map_err(text)?;
    if !built.success() {
        return Err("the installer could not be built".into());
    }
    let installer = place.join("Haymaker-Setup.exe");
    std::fs::copy(target.join("release").join("setup.exe"), &installer).map_err(text)?;
    let checked = audit::run(&[installer.to_string_lossy().into_owned()]);
    if checked != ExitCode::SUCCESS {
        return Err("this must not be given to anyone".into());
    }
    println!("{}", installer.display());
    Ok(())
}
