//! Other programs that record games. Two of them at once cost twice as much.

use crate::controls::{icon, row};
use crate::theme;
use gpui::Div;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::*;

const KNOWN: &[(&str, &str)] = &[
    ("medal.exe", "Medal"),
    ("medalencoder.exe", "Medal"),
    ("obs64.exe", "OBS Studio"),
    ("streamlabs obs.exe", "Streamlabs"),
    ("streamlabs desktop.exe", "Streamlabs"),
    ("overwolf.exe", "Overwolf, which Outplayed is a part of"),
    ("nvidia overlay.exe", "NVIDIA's overlay"),
    ("nvidia share.exe", "NVIDIA ShadowPlay"),
    ("steelseriescaptureservice.exe", "SteelSeries Moments"),
    ("insightscapture.exe", "Insights Capture"),
    ("gamebarftserver.exe", "Xbox Game Bar"),
    ("bdcam.exe", "Bandicam"),
    ("action.exe", "Action!"),
    ("xsplit.core.exe", "XSplit"),
    ("dxtory.exe", "Dxtory"),
    ("fraps.exe", "Fraps"),
];

/// Names of all programs that run right now, in small letters.
fn programs() -> Vec<String> {
    let mut names = Vec::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return names;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(list, &mut entry).is_ok();
        while more {
            let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            names.push(String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase());
            more = Process32NextW(list, &mut entry).is_ok();
        }
        let _ = CloseHandle(list);
    }
    names
}

/// Those that can record games.
fn recorders(running: &[String]) -> Vec<&'static str> {
    let mut found: Vec<&str> = KNOWN
        .iter()
        .filter(|(program, _)| running.iter().any(|name| name == program))
        .map(|known| known.1)
        .collect();
    found.dedup();
    found
}

/// Lines for the page about performance.
pub fn rows() -> Vec<Div> {
    let running = programs();
    let found = recorders(&running);
    let mut rows: Vec<Div> = found
        .iter()
        .map(|name| {
            row(
                *name,
                "Runs right now and may be recording as well. Two recorders cost your game twice",
                icon("warning-circle-fill", 20., theme::accent()),
            )
        })
        .collect();
    if running.iter().any(|name| name == "discord.exe") {
        rows.push(row(
            "Discord",
            "Can record clips, too. If that is on, turn it off in Discord under Settings, Clips",
            icon("info-fill", 20., theme::text_muted()),
        ));
    }
    if found.is_empty() {
        rows.insert(
            0,
            row(
                "No other recorder is running",
                "",
                icon("check-circle-fill", 20., theme::green()),
            ),
        );
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_other_recorders() {
        let running = ["explorer.exe", "medal.exe", "medalencoder.exe", "obs64.exe"];
        let running: Vec<String> = running.map(str::to_owned).to_vec();
        assert_eq!(recorders(&running), ["Medal", "OBS Studio"]);
        assert!(programs().len() > 10, "Windows itself has more");
    }
}
