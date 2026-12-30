//! Installs Haymaker for the current user, updates it, and removes it again.
//!
//! `--quiet` asks nothing, `--folder PATH` installs somewhere else, `--remove` takes it away.
#![windows_subsystem = "windows"]

mod dialog;
#[allow(dead_code)]
mod pack;
mod place;
mod running;

use dialog::{Dialog, show};
use std::path::PathBuf;
use std::process::{Command, ExitCode};

static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/files.bin"));

fn main() -> ExitCode {
    let (mut quiet, mut remove, mut folder) = (false, false, None);
    let mut given = std::env::args_os().skip(1);
    while let Some(argument) = given.next() {
        match argument.to_str() {
            Some("--quiet") => quiet = true,
            Some("--remove") => remove = true,
            Some("--folder") => folder = given.next().map(PathBuf::from),
            _ => return ExitCode::from(2),
        }
    }
    let own = std::env::current_exe().unwrap_or_default();
    let folder = match folder {
        Some(folder) => std::path::absolute(&folder).unwrap_or(folder),
        // It is removed from where it is, whatever Windows' list says.
        None if remove => own.with_file_name(""),
        None => place::usual(),
    };
    let done = match pack::unpack(PACKED).filter(|files| !files.is_empty()) {
        None => Err("This file is damaged. Please download it again.".to_owned()),
        Some(files) if remove => take_away(&files, folder, quiet),
        Some(files) => put_there(files, folder, quiet),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            if !quiet {
                show(&Dialog {
                    title: "That did not work",
                    text: &problem,
                    button: None,
                    check: None,
                });
            }
            ExitCode::FAILURE
        }
    }
}

/// Ends what is running. `Ok(false)` when the user would rather not.
fn ended(quiet: bool) -> Result<bool, String> {
    while !running::end() {
        if quiet {
            return Err("Haymaker is still running".into());
        }
        let again = show(&Dialog {
            title: "Haymaker is still open",
            text: "Maybe it is still exporting a video. Close it, and try again.",
            button: Some("Try again"),
            check: None,
        });
        if again.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn put_there(files: pack::Files, folder: PathBuf, quiet: bool) -> Result<(), String> {
    let version = env!("CARGO_PKG_VERSION");
    let mut desktop = false;
    if !quiet {
        let before = place::installed();
        let (title, about, button) = match &before {
            Some(old) if old == version => (
                format!("Install Haymaker {version} again?"),
                String::new(),
                "Install",
            ),
            Some(old) => (
                format!("Update Haymaker to {version}?"),
                format!("You have {old}. "),
                "Update",
            ),
            None => (
                format!("Install Haymaker {version}?"),
                String::new(),
                "Install",
            ),
        };
        let answer = show(&Dialog {
            title: &title,
            text: &format!(
                "{about}Your clips and settings stay as they are.\n\nIt goes to {}",
                folder.display()
            ),
            button: Some(button),
            check: before.is_none().then_some("Put a shortcut on the desktop"),
        });
        match answer {
            Some(checked) => desktop = checked,
            None => return Ok(()),
        }
    }
    let was_running = running::any();
    if !ended(quiet)? {
        return Ok(());
    }
    place::install(files, &folder, desktop)
        .map_err(|e| format!("Haymaker could not be installed.\n\n{e}"))?;
    if !quiet {
        // The shell starts it, so it never gets more rights than a double click gives.
        let _ = Command::new("explorer.exe")
            .arg(folder.join("haymaker.exe"))
            .spawn();
    } else if was_running {
        let _ = Command::new("explorer.exe")
            .arg(folder.join("engine.exe"))
            .spawn();
    }
    Ok(())
}

fn take_away(files: &pack::Files, folder: PathBuf, quiet: bool) -> Result<(), String> {
    if !quiet {
        let answer = show(&Dialog {
            title: "Remove Haymaker?",
            text: "Your clips and settings stay on this PC.",
            button: Some("Remove"),
            check: None,
        });
        if answer.is_none() {
            return Ok(());
        }
    }
    if !ended(quiet)? {
        return Ok(());
    }
    place::remove(files, &folder).map_err(|e| format!("Haymaker could not be removed.\n\n{e}"))?;
    if !quiet {
        show(&Dialog {
            title: "Haymaker is removed",
            text: "Your clips and settings are still there.",
            button: None,
            check: None,
        });
    }
    Ok(())
}
