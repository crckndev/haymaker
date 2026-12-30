//! Everything that installing puts on a PC, and taking it away again. Only for the Windows user who
//! runs it, so no administrator is needed. Clips and settings are never touched.

use crate::pack::Files;
use settings::APP_NAME;
use std::path::{Path, PathBuf};
use std::{env, fs, io};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, IPersistFile,
};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT,
    SHGetKnownFolderPath, ShellLink,
};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, w};

const REMOVER: &str = "uninstall.exe";
const LISTED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Haymaker");
const STARTED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const PAGE: &str = "https://github.com/crckndev/haymaker";
/// Removed copies of this program wait in the temporary folder under this name.
const LEFT: &str = "haymaker-removed-";

fn known(folder: &GUID) -> Option<PathBuf> {
    unsafe {
        let text = SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None).ok()?;
        let path = text.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(text.0.cast()));
        path
    }
}

/// Where it is installed already, or the usual place.
pub fn usual() -> PathBuf {
    text(LISTED, w!("InstallLocation"))
        .map(PathBuf::from)
        .filter(|folder| folder.join("haymaker.exe").is_file())
        .unwrap_or_else(|| {
            let base = known(&FOLDERID_LocalAppData).unwrap_or_default();
            base.join("Programs").join(APP_NAME)
        })
}

/// The version that is installed now.
pub fn installed() -> Option<String> {
    let here = usual().join("haymaker.exe").is_file();
    text(LISTED, w!("DisplayVersion")).filter(|_| here)
}

fn text(key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut room = [0u16; 1024];
    let mut size = size_of_val(&room) as u32;
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(room.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    found.ok().ok()?;
    let length = room.iter().position(|c| *c == 0)?;
    Some(String::from_utf16_lossy(&room[..length]))
}

fn write(key: PCWSTR, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> io::Result<()> {
    let name = HSTRING::from(name);
    let size = data.len() as u32;
    let done = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            &name,
            kind.0,
            Some(data.as_ptr().cast()),
            size,
        )
    };
    done.ok().map_err(io::Error::other)
}

fn write_text(key: PCWSTR, name: &str, value: &str) -> io::Result<()> {
    let wide: Vec<u8> = value
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    write(key, name, REG_SZ, &wide)
}

fn write_number(key: PCWSTR, name: &str, value: u32) -> io::Result<()> {
    write(key, name, REG_DWORD, &value.to_le_bytes())
}

fn shortcuts() -> [Option<PathBuf>; 2] {
    [&FOLDERID_Programs, &FOLDERID_Desktop]
        .map(|folder| Some(known(folder)?.join(format!("{APP_NAME}.lnk"))))
}

fn shortcut(file: &Path, program: &Path) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(program))?;
        if let Some(folder) = program.parent() {
            link.SetWorkingDirectory(&HSTRING::from(folder))?;
        }
        link.SetDescription(w!("Game clips"))?;
        link.cast::<IPersistFile>()?
            .Save(&HSTRING::from(file), true)
    }
}

/// Puts all files in place first under other names, so a full drive never leaves half a program.
fn put(files: &Files, folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let half = |name: &str| folder.join(format!("{name}.new"));
    let written = files
        .iter()
        .try_for_each(|(name, data)| fs::write(half(name), data));
    let moved = written.and_then(|()| {
        files
            .iter()
            .try_for_each(|(name, _)| fs::rename(half(name), folder.join(name)))
    });
    if moved.is_err() {
        for (name, _) in files {
            let _ = fs::remove_file(half(name));
        }
    }
    moved
}

pub fn install(mut files: Files, folder: &Path, desktop: bool) -> io::Result<()> {
    forget_old_copies();
    let own = env::current_exe()?;
    let remover = folder.join(REMOVER);
    files.push((REMOVER.to_owned(), fs::read(&own)?));
    put(&files, folder)?;
    let program = folder.join("haymaker.exe");
    let [menu, on_desktop] = shortcuts();
    if let Some(menu) = menu {
        shortcut(&menu, &program).map_err(io::Error::other)?;
    }
    if let Some(on_desktop) = on_desktop.filter(|_| desktop) {
        shortcut(&on_desktop, &program).map_err(io::Error::other)?;
    }
    // Whoever had the recorder start with Windows wants the new one to do that.
    if text(STARTED, w!("Haymaker")).is_some() {
        let recorder = folder.join("engine.exe");
        write_text(STARTED, APP_NAME, &format!("\"{}\"", recorder.display()))?;
    }
    let size: usize = files.iter().map(|(_, data)| data.len()).sum();
    let remove = format!("\"{}\" --remove", remover.display());
    for (name, value) in [
        ("DisplayName", APP_NAME),
        ("DisplayVersion", env!("CARGO_PKG_VERSION")),
        ("Publisher", "crckndev"),
        ("DisplayIcon", &program.to_string_lossy()),
        ("InstallLocation", &folder.to_string_lossy()),
        ("UninstallString", &remove),
        ("QuietUninstallString", &format!("{remove} --quiet")),
        ("URLInfoAbout", PAGE),
        ("HelpLink", &format!("{PAGE}/issues")),
    ] {
        write_text(LISTED, name, value)?;
    }
    write_number(LISTED, "EstimatedSize", (size / 1024) as u32)?;
    write_number(LISTED, "NoModify", 1)?;
    write_number(LISTED, "NoRepair", 1)
}

/// Takes away what `install` has put there, and nothing else.
pub fn remove(files: &Files, folder: &Path) -> io::Result<()> {
    forget_old_copies();
    for (name, _) in files {
        gone(fs::remove_file(folder.join(name)))?;
    }
    let program = folder.join("haymaker.exe");
    for file in shortcuts().into_iter().flatten() {
        if target(&file).is_some_and(|t| same(&t, &program)) {
            gone(fs::remove_file(file))?;
        }
    }
    let recorder = format!("\"{}\"", folder.join("engine.exe").display());
    if text(STARTED, w!("Haymaker")).is_some_and(|now| now.eq_ignore_ascii_case(&recorder)) {
        let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, STARTED, w!("Haymaker")) };
    }
    let remover = folder.join(REMOVER);
    // A program that runs cannot be deleted, but it can be moved out of the way.
    if fs::remove_file(&remover).is_err() && remover.exists() {
        let away = env::temp_dir().join(format!("{LEFT}{}.exe", std::process::id()));
        fs::rename(&remover, away)?;
    }
    let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, LISTED) };
    // Only works when nothing else is in there.
    let _ = fs::remove_dir(folder);
    Ok(())
}

fn gone(done: io::Result<()>) -> io::Result<()> {
    match done {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b)
}

/// The program that a shortcut starts.
fn target(file: &Path) -> Option<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(file), Default::default())
            .ok()?;
        let mut room = [0u16; 1024];
        link.GetPath(&mut room, std::ptr::null_mut(), 0).ok()?;
        let length = room.iter().position(|c| *c == 0)?;
        Some(PathBuf::from(String::from_utf16_lossy(&room[..length])))
    }
}

fn forget_old_copies() {
    for entry in fs::read_dir(env::temp_dir())
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(LEFT) && name.ends_with(".exe") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_update_leaves_the_old_files() {
        let folder = env::temp_dir().join(format!("setup-test-{}", std::process::id()));
        let files = |text: &str| vec![("a.exe".to_owned(), text.as_bytes().to_vec())];
        put(&files("old"), &folder).unwrap();
        put(&files("new"), &folder).unwrap();
        assert_eq!(fs::read(folder.join("a.exe")).unwrap(), b"new");
        let mut bad = files("newer");
        bad.push(("no/such/folder.exe".to_owned(), Vec::new()));
        assert!(put(&bad, &folder).is_err());
        assert_eq!(fs::read(folder.join("a.exe")).unwrap(), b"new");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
    }
}
