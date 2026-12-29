use gpu::Result;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::*;
use windows::core::PCWSTR;

/// The performance counter in 100 ns units, the same clock Windows stamps frames with.
pub fn clock_now() -> i64 {
    let (mut now, mut frequency) = (0, 0);
    unsafe {
        let _ = QueryPerformanceCounter(&mut now);
        let _ = QueryPerformanceFrequency(&mut frequency);
    }
    (i128::from(now) * 10_000_000 / i128::from(frequency.max(1))) as i64
}

/// One step of the constant frame rate grid.
pub struct Tick {
    pub index: u64,
    /// Steps that passed while the thread was held up. They still need a picture.
    pub missed: u64,
}

/// Wakes a thread at a steady rate without raising the system timer resolution.
pub struct Ticker {
    timer: HANDLE,
    start: i64,
    fps: u32,
    next: u64,
}

impl Ticker {
    pub fn new(fps: u32) -> Result<Self> {
        let timer = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )?
        };
        Ok(Self {
            timer,
            start: clock_now(),
            fps,
            next: 1,
        })
    }

    fn due(&self, index: u64) -> i64 {
        self.start + (index as i128 * 10_000_000 / i128::from(self.fps)) as i64
    }

    pub fn wait(&mut self) -> Result<Tick> {
        let remaining = self.due(self.next) - clock_now();
        if remaining > 0 {
            let relative = -remaining;
            unsafe {
                SetWaitableTimer(self.timer, &relative, 0, None, None, false)?;
                WaitForSingleObject(self.timer, 1000);
            }
        }
        let now = clock_now();
        let first = self.next;
        let mut index = first;
        while self.due(index + 1) <= now {
            index += 1;
        }
        self.next = index + 1;
        Ok(Tick {
            index: index - 1,
            missed: index - first,
        })
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.timer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_every_step_exactly_once() {
        let mut ticker = Ticker::new(200).unwrap();
        let mut expected = 0;
        for round in 0..20 {
            if round == 10 {
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            let tick = ticker.wait().unwrap();
            assert_eq!(tick.index - tick.missed, expected);
            expected = tick.index + 1;
        }
    }

    #[test]
    fn keeps_the_requested_rate() {
        let mut ticker = Ticker::new(100).unwrap();
        let start = clock_now();
        let mut last = 0;
        for _ in 0..25 {
            last = ticker.wait().unwrap().index;
        }
        let expected = (last + 1) as f64 * 0.01;
        let actual = (clock_now() - start) as f64 / 1e7;
        // A busy computer may wake this up late, but the count must not drift.
        assert!((actual - expected).abs() < 0.05, "{actual} vs {expected}");
    }
}
