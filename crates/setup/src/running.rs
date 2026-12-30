//! Ends a Haymaker that is running, because Windows does not let go of files in use.

use link::{Client, Event, Request};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};
use windows::core::{BOOL, PWSTR};

const PATIENCE: Duration = Duration::from_secs(20);

fn program(process: u32) -> Option<PathBuf> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let mut name = [0u16; 1024];
        let mut length = name.len() as u32;
        let found = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(name.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        found.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(
            &name[..length as usize],
        )))
    }
}

/// Other programs may be called "engine.exe" too. Ours has the window's program next to it.
fn is_ours(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default();
    name.eq_ignore_ascii_case("haymaker.exe")
        || name.eq_ignore_ascii_case("engine.exe") && path.with_file_name("haymaker.exe").is_file()
}

/// The numbers of all our programs that are running, no matter from which folder.
fn ours() -> Vec<u32> {
    let mut found = Vec::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return found;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(list, &mut entry).is_ok();
        while more {
            if program(entry.th32ProcessID).is_some_and(|path| is_ours(&path)) {
                found.push(entry.th32ProcessID);
            }
            more = Process32NextW(list, &mut entry).is_ok();
        }
        let _ = CloseHandle(list);
    }
    found
}

unsafe extern "system" fn close(window: HWND, ours: LPARAM) -> BOOL {
    unsafe {
        let ours = &*(ours.0 as *const Vec<u32>);
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        if ours.contains(&process) && IsWindowVisible(window).as_bool() {
            let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    true.into()
}

pub fn any() -> bool {
    !ours().is_empty()
}

/// Asks windows and recorder to end, and waits for them. `false` if one of them stays, for example
/// because it is still exporting a video.
pub fn end() -> bool {
    let running = ours();
    if running.is_empty() {
        return true;
    }
    // The windows first, because they start the recorder again when it is gone.
    let _ = unsafe { EnumWindows(Some(close), LPARAM(&raw const running as isize)) };
    let began = Instant::now();
    let is_window = |process: &u32| {
        program(*process).is_some_and(|path| path.file_name() == Some("haymaker.exe".as_ref()))
    };
    while ours().iter().any(is_window) {
        if began.elapsed() > PATIENCE {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Ok(recorder) = Client::connect("haymaker", |_: Option<Event>| {}) {
        recorder.send(&Request::Quit);
        recorder.finish();
    }
    while !ours().is_empty() {
        if began.elapsed() > PATIENCE {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}
