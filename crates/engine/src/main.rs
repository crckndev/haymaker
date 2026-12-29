//! The recorder. It stays out of the way: no window, no console, and as little memory as it can.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod desk;
mod draw;
mod games;
mod impact;
mod keys;
mod note;
mod pack;
mod record;
mod segments;
mod shot;
mod timer;
mod tray;
mod usage;
mod voice;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

/// The name of the pipe that the window connects to.
pub const PIPE: &str = "recorder";

pub struct Arguments {
    settings: PathBuf,
    /// Where the clips are, instead of the place from the settings.
    library: Option<PathBuf>,
    pipe: String,
    no_tray: bool,
    /// Never play a sound.
    silent: bool,
    /// Shows notes where nobody sees them.
    out_of_sight: bool,
    /// Looks at this window right away, without waiting until it is in front.
    window: Option<isize>,
    /// Instead of the file in Counter-Strike's folder, and the folder where replays are.
    cs2_file: Option<PathBuf>,
    replays: Option<PathBuf>,
    /// Do not start anew after a game.
    stay: bool,
}

fn main() -> ExitCode {
    let mut arguments = Arguments {
        settings: settings::Settings::default_path(),
        library: None,
        pipe: PIPE.into(),
        no_tray: false,
        silent: false,
        out_of_sight: false,
        window: None,
        cs2_file: None,
        replays: None,
        stay: false,
    };
    let mut given = std::env::args_os().skip(1);
    while let Some(argument) = given.next() {
        match argument.to_str() {
            Some("--pack") => return pack_file(Path::new(&given.next().unwrap_or_default())),
            Some("--read") => {
                let kind = given.next().unwrap_or_default();
                let file = given.next().unwrap_or_default();
                let Some(text) = desk::read_replay(&kind.to_string_lossy(), Path::new(&file))
                else {
                    return ExitCode::FAILURE;
                };
                println!("{text}");
                return ExitCode::SUCCESS;
            }
            Some("--impact") => {
                let file = PathBuf::from(given.next().unwrap_or_default());
                let pipe = given.next().unwrap_or_else(|| PIPE.into());
                return impact::run(&pipe.to_string_lossy(), &file);
            }
            Some("--listen") => {
                return voice::serve(&given.next().unwrap_or_default().to_string_lossy());
            }
            Some("--cs2-file") => arguments.cs2_file = given.next().map(Into::into),
            Some("--replays") => arguments.replays = given.next().map(Into::into),
            Some("--settings") => arguments.settings = given.next().unwrap_or_default().into(),
            Some("--library") => arguments.library = given.next().map(Into::into),
            Some("--pipe") => {
                arguments.pipe = given
                    .next()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            }
            Some("--after") => wait_for(given.next()),
            Some("--stay") => arguments.stay = true,
            Some("--no-tray") => arguments.no_tray = true,
            Some("--silent") => arguments.silent = true,
            Some("--out-of-sight") => arguments.out_of_sight = true,
            Some("--window") => {
                let number = given.next().unwrap_or_default();
                arguments.window = number.to_string_lossy().parse().ok();
            }
            _ => {}
        }
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Window capture keeps threads of its own. Without this, Windows unloads its library
        // under them as soon as a recording ends.
        let _ = CoIncrementMTAUsage();
    }
    match desk::run(arguments) {
        Ok(()) => ExitCode::SUCCESS,
        // Most likely another recorder is running already.
        Err(_) => ExitCode::from(2),
    }
}

/// Waits until the recorder that this one follows has ended.
fn wait_for(process: Option<std::ffi::OsString>) {
    let id = process.and_then(|id| id.to_str()?.parse().ok());
    if let Some(id) = id {
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, id) {
                WaitForSingleObject(process, 20_000);
                let _ = CloseHandle(process);
            }
        }
    }
}

/// Finishes one clip and ends.
fn pack_file(file: &Path) -> ExitCode {
    let order = std::fs::read(file)
        .ok()
        .and_then(|text| serde_json::from_slice::<pack::Order>(&text).ok());
    let Some(order) = order else {
        eprintln!("the order cannot be read");
        return ExitCode::FAILURE;
    };
    match pack::run(&order) {
        Ok(info) => {
            // A clip without small pictures is still a clip.
            let _ = pack::make_previews(&order, &info);
            ExitCode::SUCCESS
        }
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}
