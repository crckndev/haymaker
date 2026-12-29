//! Microphones, and programs by name.

use crate::capture::taken;
use gpu::Result;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, STGM_READ,
};
use windows::Win32::System::Diagnostics::ToolHelp::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub default: bool,
}

/// All microphones that are plugged in.
pub fn microphones() -> Result<Vec<Device>> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let default = all
            .GetDefaultAudioEndpoint(eCapture, eConsole)
            .and_then(|d| d.GetId())
            .map(|id| taken(id))
            .ok();
        let list = all.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        let mut found = Vec::new();
        for index in 0..list.GetCount()? {
            let device = list.Item(index)?;
            let id = taken(device.GetId()?);
            let name = device
                .OpenPropertyStore(STGM_READ)
                .and_then(|p| p.GetValue(&PKEY_Device_FriendlyName));
            let name = name.map_or_else(|_| "Microphone".into(), |name| name.to_string());
            found.push(Device {
                default: default.as_ref() == Some(&id),
                id,
                name,
            });
        }
        Ok(found)
    }
}

/// Ids of the outermost process of every program with one of these names. What they start is
/// recorded along with them.
pub fn programs(names: &[String]) -> Vec<(u32, String)> {
    let mut all: Vec<(u32, u32, String)> = Vec::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return Vec::new();
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(list, &mut entry).is_ok();
        while more {
            let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                all.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
            }
            more = Process32NextW(list, &mut entry).is_ok();
        }
        let _ = CloseHandle(list);
    }
    let outer = all.iter().filter(|(_, parent, name)| {
        !all.iter()
            .any(|other| other.0 == *parent && other.2 == *name)
    });
    outer.map(|(id, _, name)| (*id, name.clone())).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_this_program_once() {
        let own = std::env::current_exe().unwrap();
        let name = own.file_name().unwrap().to_string_lossy().into_owned();
        let found = super::programs(&[name.to_uppercase()]);
        assert!(found.iter().any(|(id, _)| *id == std::process::id()));
        assert!(super::programs(&["no such program.exe".into()]).is_empty());
    }
}
