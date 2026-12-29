//! Where games are installed, and where they put their replays.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{ERROR_SUCCESS, FILETIME};
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

pub(crate) fn fill_random(bytes: &mut [u8]) {
    let _ = unsafe { BCryptGenRandom(None, bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
}

fn read_text(root: HKEY, key: &HSTRING, name: PCWSTR) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut bytes = size_of_val(&text) as u32;
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    let read = unsafe {
        RegGetValueW(
            root,
            key,
            name,
            flags,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    let count = (bytes as usize / 2).saturating_sub(1);
    (read == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..count.min(text.len())]))
}

fn sub_keys(root: HKEY, key: &HSTRING) -> Vec<String> {
    let mut names = Vec::new();
    unsafe {
        let mut open = HKEY::default();
        if RegOpenKeyExW(root, key, None, KEY_READ, &mut open) != ERROR_SUCCESS {
            return names;
        }
        for index in 0..512 {
            let mut name = [0u16; 256];
            let mut length = name.len() as u32;
            let found = RegEnumKeyExW(
                open,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut length,
                None,
                None,
                None,
                None,
            );
            if found != ERROR_SUCCESS {
                break;
            }
            names.push(String::from_utf16_lossy(&name[..length as usize]));
        }
        let _ = RegCloseKey(open);
    }
    names
}

/// The folders where Steam puts games, on all drives.
fn steam_libraries() -> Vec<PathBuf> {
    let steam = read_text(
        HKEY_CURRENT_USER,
        &"Software\\Valve\\Steam".into(),
        w!("SteamPath"),
    )
    .or_else(|| {
        let key = "SOFTWARE\\WOW6432Node\\Valve\\Steam".into();
        read_text(HKEY_LOCAL_MACHINE, &key, w!("InstallPath"))
    });
    let Some(steam) = steam.map(PathBuf::from) else {
        return Vec::new();
    };
    let list = steam.join("steamapps").join("libraryfolders.vdf");
    let mut all = libraries_in(&std::fs::read_to_string(list).unwrap_or_default());
    if !all.contains(&steam) {
        all.push(steam);
    }
    all
}

/// The folders that Steam's own list names.
fn libraries_in(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('"').skip(1).step_by(2);
            (parts.next() == Some("path")).then(|| parts.next())?
        })
        .map(|path| PathBuf::from(path.replace("\\\\", "\\")))
        .collect()
}

fn steam_game(folder: &str) -> Option<PathBuf> {
    steam_libraries()
        .into_iter()
        .map(|library| library.join("steamapps").join("common").join(folder))
        .find(|game| game.is_dir())
}

/// Counter-Strike 2's folder for settings.
pub fn cs2() -> Option<PathBuf> {
    let folder = steam_game("Counter-Strike Global Offensive")?;
    let settings = folder.join("game").join("csgo").join("cfg");
    settings.is_dir().then_some(settings)
}

/// The folder where Rainbow Six Siege puts its replays. It exists once there was one.
pub fn siege() -> Option<PathBuf> {
    const INSTALLS: &str = "SOFTWARE\\WOW6432Node\\Ubisoft\\Launcher\\Installs";
    let from_ubisoft = sub_keys(HKEY_LOCAL_MACHINE, &INSTALLS.into())
        .into_iter()
        .filter_map(|id| {
            let key = format!("{INSTALLS}\\{id}").into();
            read_text(HKEY_LOCAL_MACHINE, &key, w!("InstallDir")).map(PathBuf::from)
        });
    let from_steam = [
        "Tom Clancy's Rainbow Six Siege",
        "Tom Clancy's Rainbow Six Siege X",
        "Tom Clancy's Rainbow Six Siege - Test Server",
    ]
    .into_iter()
    .filter_map(steam_game);
    from_ubisoft
        .chain(from_steam)
        .find(|folder| folder.join("RainbowSix.exe").is_file())
        .map(|folder| folder.join("MatchReplay"))
}

fn fortnite() -> Option<PathBuf> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    Some(local.join("FortniteGame").join("Saved"))
}

/// The folder where Fortnite puts its replays.
pub fn fortnite_replays() -> Option<PathBuf> {
    fortnite().map(|folder| folder.join("Demos"))
}

/// What Fortnite writes down while it runs. It tells which player of a replay is the own one.
pub(crate) fn fortnite_log() -> Option<PathBuf> {
    fortnite().map(|folder| folder.join("Logs").join("FortniteGame.log"))
}

/// Seconds between local time and UTC.
pub(crate) fn zone() -> f64 {
    let ticks = |time: FILETIME| {
        (u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)) as f64 / 1e7
    };
    let now = unsafe { GetSystemTimeAsFileTime() };
    let mut local = FILETIME::default();
    let _ = unsafe { FileTimeToLocalFileTime(&now, &mut local) };
    ((ticks(local) - ticks(now)) / 900.).round() * 900.
}

/// Seconds since 1970.
pub(crate) fn unix(time: SystemTime) -> f64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0., |t| t.as_secs_f64())
}

/// Files do not say whether a time is local. `written` is a little later than the right one.
pub(crate) fn nearest(naive: f64, written: f64) -> f64 {
    let late = |time: &f64| {
        let late = written - time;
        if late < -5. { f64::MAX } else { late }
    };
    [naive - zone(), naive]
        .into_iter()
        .min_by(|a, b| late(a).total_cmp(&late(b)))
        .unwrap_or(naive)
}

/// Reads "2026-10-18-19-55-48" as seconds since 1970.
pub(crate) fn when(text: &str, written: SystemTime) -> Option<f64> {
    let mut parts = text.split('-').map(|p| p.parse::<i64>().ok());
    let mut next = || parts.next().flatten();
    let (y, m, d) = (next()?, next()?, next()?);
    let (hour, minute, second) = (next()?, next()?, next()?);
    // Days since 1970, counted in years that begin in March.
    let year = if m <= 2 { y - 1 } else { y };
    let month = (m + 9) % 12;
    let days = 365 * year + year / 4 - year / 100 + year / 400 + (month * 306 + 5) / 10 + d - 1;
    let naive = (days - 719_468) * 86_400 + hour * 3600 + minute * 60 + second;
    Some(nearest(naive as f64, unix(written)))
}

/// Files with an ending in a folder and the folders right inside, newest first.
pub fn files(folder: &Path, end: &str) -> Vec<(PathBuf, SystemTime)> {
    let list = |folder: &Path| {
        std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .collect::<Vec<_>>()
    };
    let mut found = Vec::new();
    for entry in list(folder) {
        let inside = if entry.path().is_dir() {
            list(&entry.path())
        } else {
            vec![entry]
        };
        for file in inside {
            let path = file.path();
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(end))
                && let Ok(written) = file.metadata().and_then(|m| m.modified())
            {
                found.push((path, written));
            }
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.1));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list_of_steam() {
        let text = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t\t\
                    \"label\"\t\t\"\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Games\"\n\t}\n}\n";
        assert_eq!(
            libraries_in(text),
            [
                PathBuf::from("C:\\Program Files (x86)\\Steam"),
                PathBuf::from("D:\\Games")
            ]
        );
    }

    #[test]
    fn reads_times_with_and_without_a_zone() {
        // 2026-10-18 19:55:48 in UTC.
        let exact = 1_792_353_348.;
        let written = |seconds: f64| UNIX_EPOCH + std::time::Duration::from_secs_f64(seconds);
        let text = "2026-10-18-19-55-48";
        assert_eq!(when(text, written(exact + 200.)), Some(exact));
        let local = exact - zone();
        assert_eq!(when(text, written(local + 200.)), Some(local));
        assert_eq!(when("2026-10", written(exact)), None);
    }

    #[test]
    fn random_words_differ() {
        let (mut a, mut b) = ([0u8; 16], [0u8; 16]);
        fill_random(&mut a);
        fill_random(&mut b);
        assert_ne!(a, b);
    }
}
