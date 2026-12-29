//! The monitors that are connected right now.

use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::core::BOOL;

#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// Windows' name for it, such as `\\.\DISPLAY1`.
    pub id: String,
    pub monitor: HMONITOR,
    pub size: (u32, u32),
    /// Where its left upper corner is, seen from the main one.
    pub corner: (i32, i32),
    pub main: bool,
}

/// All of them, from left to right.
pub fn screens() -> Vec<Screen> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, found: LPARAM) -> BOOL {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let known = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()) };
        if known.as_bool() {
            let area = info.monitorInfo.rcMonitor;
            let end = info.szDevice.iter().position(|&c| c == 0);
            let name = &info.szDevice[..end.unwrap_or(info.szDevice.len())];
            let found = unsafe { &mut *(found.0 as *mut Vec<Screen>) };
            found.push(Screen {
                id: String::from_utf16_lossy(name),
                monitor,
                size: (
                    (area.right - area.left).max(0) as u32,
                    (area.bottom - area.top).max(0) as u32,
                ),
                corner: (area.left, area.top),
                main: (area.left, area.top) == (0, 0),
            });
        }
        true.into()
    }
    let mut found: Vec<Screen> = Vec::new();
    let place = LPARAM(&raw mut found as isize);
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), place) };
    found.sort_by_key(|screen| screen.corner);
    found
}

/// The one with this name, or else the main one.
pub fn screen(id: Option<&str>) -> Option<Screen> {
    let all = screens();
    let named = all.iter().find(|screen| Some(screen.id.as_str()) == id);
    let main = || all.iter().find(|screen| screen.main);
    named.or_else(main).or(all.first()).cloned()
}
