//! Memory, processor time and GPU engine load of a process.

use crate::Result;
use std::collections::HashMap;
use windows::Wdk::System::Threading::{NtQueryInformationThread, THREADINFOCLASS};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HMODULE};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
use windows::core::{PCWSTR, w};

pub struct Process {
    handle: HANDLE,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Memory {
    /// What Task Manager shows by default.
    pub private_working_set: u64,
    pub committed: u64,
}

impl Process {
    pub fn open(pid: u32) -> Result<Self> {
        let handle = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
                false,
                pid,
            )?
        };
        Ok(Self { handle })
    }

    /// Processor time used so far, in 100 ns units.
    pub fn cpu_time(&self) -> Result<u64> {
        let mut times = [FILETIME::default(); 4];
        let [created, exited, kernel, user] = &mut times;
        unsafe { GetProcessTimes(self.handle, created, exited, kernel, user)? };
        let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        Ok(ticks(times[2]) + ticks(times[3]))
    }

    pub fn memory(&self) -> Result<Memory> {
        let mut counters = PROCESS_MEMORY_COUNTERS_EX2::default();
        let size = size_of_val(&counters) as u32;
        counters.cb = size;
        unsafe { GetProcessMemoryInfo(self.handle, (&raw mut counters).cast(), size)? };
        Ok(Memory {
            private_working_set: counters.PrivateWorkingSetSize as u64,
            committed: counters.PrivateUsage as u64,
        })
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

/// How busy the whole PC has been, to spot runs disturbed by other programs.
pub struct SystemLoad(u64, u64);

impl SystemLoad {
    pub fn new() -> Self {
        let mut times = [FILETIME::default(); 3];
        let [idle, kernel, user] = &mut times;
        let _ = unsafe { GetSystemTimes(Some(idle), Some(kernel), Some(user)) };
        let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        Self(ticks(times[0]), ticks(times[1]) + ticks(times[2]))
    }

    /// Percent busy since this was created.
    pub fn elsewhere(&self) -> f64 {
        let now = Self::new();
        let (idle, total) = (now.0 - self.0, (now.1 - self.1).max(1));
        100.0 - idle as f64 / total as f64 * 100.0
    }
}

/// Splits the processor time of one thread between named steps.
#[derive(Default)]
pub struct Steps {
    last: u64,
    totals: Vec<(&'static str, u64)>,
}

impl Steps {
    fn now() -> u64 {
        let mut cycles = 0;
        let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
        cycles
    }

    pub fn start(&mut self) {
        self.last = Self::now();
    }

    /// Books everything since the previous mark under `name`.
    pub fn mark(&mut self, name: &'static str) {
        let now = Self::now();
        let spent = now - self.last;
        match self.totals.iter_mut().find(|(n, _)| *n == name) {
            Some((_, total)) => *total += spent,
            None => self.totals.push((name, spent)),
        }
        self.last = Self::now();
    }

    pub fn share(&self) -> String {
        let sum = self.totals.iter().map(|t| t.1).sum::<u64>().max(1) as f64;
        let parts = self
            .totals
            .iter()
            .map(|(n, t)| format!("{n} {:.0}%", *t as f64 / sum * 100.0));
        parts.collect::<Vec<_>>().join(", ")
    }
}

/// Processor time of each thread of this process, with the library that started it.
pub fn thread_times() -> Result<Vec<(u32, String, u64)>> {
    let modules = modules()?;
    let mut threads = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)?;
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut more = Thread32First(snapshot, &mut entry).is_ok();
        while more {
            if entry.th32OwnerProcessID == std::process::id()
                && let Ok(thread) = OpenThread(THREAD_QUERY_INFORMATION, false, entry.th32ThreadID)
            {
                let (mut cycles, mut start) = (0u64, 0usize);
                let _ = QueryThreadCycleTime(thread, &mut cycles);
                let info = THREADINFOCLASS(9); // the address the thread was started with
                let _ = NtQueryInformationThread(
                    thread,
                    info,
                    (&raw mut start).cast(),
                    8,
                    std::ptr::null_mut(),
                );
                let module = modules
                    .iter()
                    .find(|(base, size, _)| (*base..base + size).contains(&start));
                threads.push((
                    entry.th32ThreadID,
                    module.map_or("?".into(), |m| m.2.clone()),
                    cycles,
                ));
                let _ = CloseHandle(thread);
            }
            more = Thread32Next(snapshot, &mut entry).is_ok();
        }
        CloseHandle(snapshot)?;
    }
    Ok(threads)
}

fn modules() -> Result<Vec<(usize, usize, String)>> {
    let mut handles = vec![HMODULE::default(); 512];
    let mut needed = 0;
    let mut list = Vec::new();
    unsafe {
        let process = GetCurrentProcess();
        let bytes = size_of_val(&handles[..]) as u32;
        EnumProcessModules(process, handles.as_mut_ptr(), bytes, &mut needed)?;
        for &module in &handles[..needed as usize / size_of::<HMODULE>()] {
            let mut info = MODULEINFO::default();
            GetModuleInformation(process, module, &mut info, size_of::<MODULEINFO>() as u32)?;
            let mut name = [0u16; 64];
            let length = GetModuleBaseNameW(process, Some(module), &mut name) as usize;
            let name = String::from_utf16_lossy(&name[..length]);
            list.push((info.lpBaseOfDll as usize, info.SizeOfImage as usize, name));
        }
    }
    Ok(list)
}

/// Average load of every GPU engine between two calls to `collect`.
pub struct GpuEngines {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl GpuEngines {
    pub fn new() -> Result<Self> {
        let (mut query, mut counter) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
        let path = w!("\\GPU Engine(*)\\Utilization Percentage");
        unsafe {
            pdh(PdhOpenQueryW(PCWSTR::null(), 0, &mut query))?;
            pdh(PdhAddEnglishCounterW(query, path, 0, &mut counter))?;
        }
        Ok(Self { query, counter })
    }

    pub fn collect(&self) -> Result<()> {
        pdh(unsafe { PdhCollectQueryData(self.query) })
    }

    /// Load in percent, by process and engine type.
    pub fn read(&self) -> Result<HashMap<(u32, String), f64>> {
        let (mut size, mut count) = (0, 0);
        let status = unsafe {
            PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, None)
        };
        if status != PDH_MORE_DATA {
            pdh(status)?;
        }
        let items = (size as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
        let mut buffer = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); items];
        let first = Some(buffer.as_mut_ptr());
        pdh(unsafe {
            PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, first)
        })?;
        let mut load = HashMap::new();
        for item in &buffer[..count as usize] {
            let name = unsafe { item.szName.to_string() }?;
            let value = unsafe { item.FmtValue.Anonymous.doubleValue };
            // pid_1234_luid_0x..._phys_0_eng_3_engtype_VideoEncode
            let pid = name
                .strip_prefix("pid_")
                .and_then(|n| n.split('_').next()?.parse().ok());
            let engine = name.rsplit_once("engtype_").map(|(_, e)| e.to_lowercase());
            if let (Some(pid), Some(engine)) = (pid, engine)
                && value > 0.0
            {
                *load.entry((pid, engine)).or_insert(0.0) += value;
            }
        }
        Ok(load)
    }
}

impl Drop for GpuEngines {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

fn pdh(status: u32) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("performance counter error {status:#x}").into())
    }
}
