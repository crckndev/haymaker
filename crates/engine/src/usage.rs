//! How much of the PC this program uses itself.

use std::time::Instant;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{
    K32EmptyWorkingSet, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

pub struct Usage {
    since: Instant,
    cores: f32,
    busy: u64,
    shown: (f32, f32),
}

/// Processor time so far, in 100 ns units.
fn busy() -> u64 {
    let mut times = [FILETIME::default(); 4];
    let [made, ended, kernel, user] = &mut times;
    let _ = unsafe { GetProcessTimes(GetCurrentProcess(), made, ended, kernel, user) };
    let whole = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    whole(times[2]) + whole(times[3])
}

/// Memory that only this program has, the number that the Task Manager shows.
fn memory() -> f32 {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX2::default();
    let size = size_of_val(&memory) as u32;
    memory.cb = size;
    let known = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(),
            size,
        )
    };
    if known.as_bool() {
        memory.PrivateWorkingSetSize as f32 / 1_048_576.
    } else {
        0.
    }
}

impl Usage {
    pub fn new() -> Self {
        Self {
            since: Instant::now(),
            cores: std::thread::available_parallelism().map_or(1, usize::from) as f32,
            busy: busy(),
            shown: (0., 0.),
        }
    }

    /// Percent of all processors since the last measurement, and megabytes of memory. Measured
    /// only every few seconds, because numbers that jump say nothing.
    pub fn now(&mut self) -> (f32, f32) {
        let passed = self.since.elapsed();
        if passed.as_secs() >= 3 {
            let now = busy();
            let share = (now - self.busy) as f32 / 1e5 / passed.as_secs_f32() / self.cores;
            self.shown = ((share * 100.).round() / 100., memory().round());
            (self.since, self.busy) = (Instant::now(), now);
        }
        self.shown
    }
}

/// Hands memory back that was only needed for a moment.
pub fn give_back_memory() {
    let _ = unsafe { K32EmptyWorkingSet(GetCurrentProcess()) };
}
