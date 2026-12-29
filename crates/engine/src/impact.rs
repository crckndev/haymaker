//! Finds out what the recorder costs in a real game. While someone plays, it is switched on and
//! off in random order, and Windows tells when the game has shown a picture. Windows only tells
//! that to administrators, so this runs as a process of its own that has to be allowed.

use capture::clock_now;
use link::{Client, Event, Impact, Request, Stage, State, Status};
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::System::Diagnostics::Etw::*;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::{GUID, PWSTR, w};

/// The part of Windows that shows pictures of games, and the number of "a picture is shown".
const PICTURES: GUID = GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9);
const SHOWN: u16 = 42;
const EVENTS: u64 = 2;

/// Pairs of one stretch with the recorder and one without.
const PAIRS: u32 = 12;
const STRETCH: Duration = Duration::from_secs(10);
/// What happens right after switching does not count.
const SETTLE: Duration = Duration::from_secs(2);
/// Nobody wants to be measured while the game is still loading.
const WARM_UP: Duration = Duration::from_secs(60);
const PATIENCE: Duration = Duration::from_secs(45 * 60);

type Times = Arc<Mutex<Vec<i64>>>;

/// Collects when a game shows pictures, until it is dropped.
struct Watch {
    session: CONTROLTRACE_HANDLE,
    reading: PROCESSTRACE_HANDLE,
    thread: Option<std::thread::JoinHandle<()>>,
    times: Times,
}

/// The description of a session, with room for its name behind it.
struct Properties(Vec<u64>);

impl Properties {
    fn new() -> Self {
        let size = size_of::<EVENT_TRACE_PROPERTIES>() + 256;
        let mut all = Self(vec![0; size.div_ceil(8)]);
        let inner = unsafe { &mut *all.get() };
        inner.Wnode.BufferSize = size as u32;
        inner.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        // Times from the performance counter.
        inner.Wnode.ClientContext = 1;
        inner.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        inner.FlushTimer = 1;
        inner.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        all
    }

    fn get(&mut self) -> *mut EVENT_TRACE_PROPERTIES {
        self.0.as_mut_ptr().cast()
    }
}

unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    unsafe {
        let Some(record) = record.as_ref() else {
            return;
        };
        let Some(times) = record.UserContext.cast::<Mutex<Vec<i64>>>().as_ref() else {
            return;
        };
        if record.EventHeader.ProviderId == PICTURES
            && record.EventHeader.EventDescriptor.Id == SHOWN
        {
            let mut times = times.lock().unwrap_or_else(PoisonError::into_inner);
            times.push(record.EventHeader.TimeStamp);
        }
    }
}

impl Watch {
    fn start(process: u32) -> Result<Self, String> {
        let name = w!("RecorderCost");
        let failed = |what: &str, code: u32| match code {
            5 => "Windows only tells administrators about this".to_owned(),
            code => format!("{what} does not work, error {code}"),
        };
        unsafe {
            // One from a test that was cut off may still be there.
            let none = CONTROLTRACE_HANDLE::default();
            let _ = ControlTraceW(
                none,
                name,
                Properties::new().get(),
                EVENT_TRACE_CONTROL_STOP,
            );
            let mut session = CONTROLTRACE_HANDLE::default();
            let started = StartTraceW(&mut session, name, Properties::new().get());
            if started != ERROR_SUCCESS {
                return Err(failed("Listening to Windows", started.0));
            }
            let times = Times::default();
            let mut watch = Self {
                session,
                reading: PROCESSTRACE_HANDLE::default(),
                thread: None,
                times: times.clone(),
            };
            // Only this event, and only from this game.
            let only = EVENT_FILTER_EVENT_ID {
                FilterIn: 1,
                Reserved: 0,
                Count: 1,
                Events: [SHOWN],
            };
            let mut filters = [
                EVENT_FILTER_DESCRIPTOR {
                    Ptr: &raw const process as u64,
                    Size: size_of::<u32>() as u32,
                    Type: EVENT_FILTER_TYPE_PID,
                },
                EVENT_FILTER_DESCRIPTOR {
                    Ptr: &raw const only as u64,
                    Size: size_of::<EVENT_FILTER_EVENT_ID>() as u32,
                    Type: EVENT_FILTER_TYPE_EVENT_ID,
                },
            ];
            let parameters = ENABLE_TRACE_PARAMETERS {
                Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
                EnableFilterDesc: filters.as_mut_ptr(),
                FilterDescCount: filters.len() as u32,
                ..Default::default()
            };
            let enabled = EnableTraceEx2(
                session,
                &PICTURES,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0 as u32,
                u8::MAX,
                EVENTS,
                0,
                0,
                Some(&parameters),
            );
            if enabled != ERROR_SUCCESS {
                return Err(failed("Listening to the game", enabled.0));
            }
            let mut text: Vec<u16> = "RecorderCost".encode_utf16().chain([0]).collect();
            let mut log = EVENT_TRACE_LOGFILEW {
                LoggerName: PWSTR(text.as_mut_ptr()),
                Context: Arc::as_ptr(&times).cast_mut().cast(),
                ..Default::default()
            };
            log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME
                | PROCESS_TRACE_MODE_EVENT_RECORD
                | PROCESS_TRACE_MODE_RAW_TIMESTAMP;
            log.Anonymous2.EventRecordCallback = Some(on_event);
            let reading = OpenTraceW(&mut log);
            if reading.Value == u64::MAX {
                let problem = windows::core::Error::from_thread();
                return Err(failed("Reading from Windows", problem.code().0 as u32));
            }
            watch.reading = reading;
            let own = times;
            watch.thread = std::thread::Builder::new()
                .spawn(move || {
                    // Keeps the list alive for as long as events can come.
                    let _own = own;
                    let _ = ProcessTrace(&[reading], None, None);
                })
                .ok();
            Ok(watch)
        }
    }

    /// All times so far, in units of 100 ns.
    fn times(&self) -> Vec<i64> {
        let mut frequency = 0;
        let _ = unsafe {
            windows::Win32::System::Performance::QueryPerformanceFrequency(&mut frequency)
        };
        let times = self.times.lock().unwrap_or_else(PoisonError::into_inner);
        times
            .iter()
            .map(|t| (i128::from(*t) * 10_000_000 / i128::from(frequency.max(1))) as i64)
            .collect()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            let _ = ControlTraceW(
                self.session,
                None,
                Properties::new().get(),
                EVENT_TRACE_CONTROL_STOP,
            );
            if self.reading.Value != 0 {
                let _ = CloseTrace(self.reading);
            }
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Runs the whole test, and writes down after every step how far it is.
pub fn run(pipe: &str, file: &Path) -> ExitCode {
    let write = |impact: &Impact| {
        let _ = std::fs::write(file, serde_json::to_vec(impact).unwrap_or_default());
    };
    let mut impact = Impact {
        all: PAIRS * 2,
        ..Default::default()
    };
    write(&impact);
    match measure(pipe, &mut impact, &write) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            impact.stage = Stage::Failed(problem);
            write(&impact);
            ExitCode::FAILURE
        }
    }
}

/// What the recorder says about itself. The newest is the one that counts.
struct Told {
    events: Receiver<Option<Event>>,
    now: Status,
}

impl Told {
    fn wait(&mut self, time: Duration) -> Result<(), String> {
        let until = Instant::now() + time;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(Some(Event::Status(status))) => self.now = status,
                Ok(Some(Event::CancelImpact)) => return Err("it was cancelled".into()),
                Ok(Some(_)) => {}
                Ok(None) => return Err("the recorder has ended".into()),
                Err(_) => return Ok(()),
            }
        }
    }

    fn plays(&self) -> bool {
        self.now.process != 0 && matches!(self.now.state, State::Replay | State::Paused)
    }
}

fn is_in_front(process: u32) -> bool {
    let mut front = 0;
    let window: HWND = unsafe { GetForegroundWindow() };
    unsafe { GetWindowThreadProcessId(window, Some(&mut front)) };
    front == process
}

fn measure(pipe: &str, impact: &mut Impact, write: &dyn Fn(&Impact)) -> Result<(), String> {
    let (send, events) = channel();
    let client = Client::connect(pipe, move |event| drop(send.send(event)))
        .map_err(|_| "the recorder is not running")?;
    client.send(&Request::Hello);
    let mut told = Told {
        events,
        now: Status::default(),
    };
    // Someone who has just started the test still has to go back to the game.
    let begun = Instant::now();
    let mut ready: Option<Instant> = None;
    while ready.is_none_or(|since| since.elapsed() < WARM_UP) {
        told.wait(Duration::from_secs(1))?;
        if !told.plays() || !is_in_front(told.now.process) {
            ready = None;
        } else if ready.is_none() {
            ready = Some(Instant::now());
        }
        if begun.elapsed() > PATIENCE {
            return Err("no game was played".into());
        }
    }
    let process = told.now.process;
    impact.game = told.now.game.clone().unwrap_or_default();
    impact.stage = Stage::Running;
    write(impact);
    let watch = Watch::start(process)?;
    client.send(&Request::Note(
        "Measuring the cost".into(),
        "Clips cannot be saved for four minutes".into(),
    ));

    let mut pairs: Vec<[(i64, i64); 2]> = Vec::new();
    let mut tries = 0;
    while pairs.len() < PAIRS as usize {
        tries += 1;
        if tries > PAIRS * 3 {
            return Err("the game was not in front for long enough".into());
        }
        let mut order = [0u8];
        let _ = unsafe { BCryptGenRandom(None, &mut order, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
        let first_on = order[0] & 1 == 0;
        // With the recorder first, then without it.
        let mut pair = [(0, 0); 2];
        let mut good = true;
        for on in [first_on, !first_on] {
            if !on {
                // Goes on by itself if this process is stopped.
                client.send(&Request::Rest(STRETCH.as_millis() as u32));
            }
            told.wait(SETTLE)?;
            let from = clock_now();
            let until = Instant::now() + STRETCH - SETTLE - Duration::from_millis(100);
            while Instant::now() < until {
                told.wait(Duration::from_millis(500))?;
                good &= is_in_front(process);
            }
            pair[usize::from(!on)] = (from, clock_now());
            told.wait(Duration::from_millis(100))?;
            if !told.plays() {
                return Err("the game was closed".into());
            }
        }
        if good {
            pairs.push(pair);
            impact.done = pairs.len() as u32 * 2;
            write(impact);
        }
    }
    // Windows hands out events about once a second.
    std::thread::sleep(Duration::from_millis(2500));
    let times = watch.times();
    drop(watch);
    let rates: Vec<[(f64, f64); 2]> = pairs
        .iter()
        .map(|pair| pair.map(|(from, to)| rates(&times, from, to)))
        .collect();
    if rates.iter().flatten().any(|rate| rate.0 < 1.) {
        return Err("this game does not tell Windows about its pictures".into());
    }
    finish(impact, &rates);
    write(impact);
    client.send(&Request::Note(
        format!("{:+.1}% pictures per second", impact.average.0),
        "The test is finished, see Settings, Performance".into(),
    ));
    client.finish();
    Ok(())
}

/// Pictures per second between two times, on average and in the slowest hundredth.
fn rates(times: &[i64], from: i64, to: i64) -> (f64, f64) {
    let inside = &times[times.partition_point(|t| *t < from)..times.partition_point(|t| *t < to)];
    let mut gaps: Vec<i64> = inside.windows(2).map(|w| w[1] - w[0]).collect();
    if gaps.len() < 10 {
        return (0., 0.);
    }
    gaps.sort_unstable();
    let slowest = &gaps[gaps.len() - gaps.len().div_ceil(100)..];
    let mean = |gaps: &[i64]| gaps.iter().sum::<i64>() as f64 / gaps.len() as f64;
    (1e7 / mean(&gaps), 1e7 / mean(slowest))
}

/// Works out the change in percent, with the range in which it lies with 95% certainty.
fn finish(impact: &mut Impact, rates: &[[(f64, f64); 2]]) {
    let mean = |values: &mut dyn Iterator<Item = f64>| {
        let all: Vec<f64> = values.collect();
        (all.iter().sum::<f64>() / all.len().max(1) as f64) as f32
    };
    impact.with = mean(&mut rates.iter().map(|r| r[0].0));
    impact.without = mean(&mut rates.iter().map(|r| r[1].0));
    let changes = |pick: fn(&(f64, f64)) -> f64| -> Vec<f64> {
        rates
            .iter()
            .map(|r| (pick(&r[0]) / pick(&r[1]) - 1.) * 100.)
            .collect()
    };
    impact.average = range(&changes(|r| r.0));
    impact.lows = range(&changes(|r| r.1));
    impact.when = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_secs() as i64);
    impact.stage = Stage::Done;
}

/// The middle and both ends of the 95% range.
fn range(values: &[f64]) -> (f32, f32, f32) {
    // Student's factors for 2 to 16 values.
    const FACTORS: [f64; 15] = [
        12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228, 2.201, 2.179, 2.16,
        2.145, 2.131,
    ];
    let count = values.len();
    let mean = values.iter().sum::<f64>() / count.max(1) as f64;
    if count < 2 {
        return (mean as f32, f32::NEG_INFINITY, f32::INFINITY);
    }
    let spread = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (count - 1) as f64;
    let half = FACTORS.get(count - 2).unwrap_or(&2.) * (spread / count as f64).sqrt();
    (mean as f32, (mean - half) as f32, (mean + half) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_pictures() {
        // 200 a second, and every hundredth takes three times as long.
        let mut time = 0;
        let times: Vec<i64> = (0..2000)
            .map(|n| {
                time += if n % 100 == 50 { 150_000 } else { 50_000 };
                time
            })
            .collect();
        let (average, low) = rates(&times, 0, time + 1);
        assert!((average - 196.).abs() < 1., "{average}");
        assert!((low - 66.7).abs() < 4., "{low}");
        assert_eq!(rates(&times, time + 5, time + 10), (0., 0.));
    }

    #[test]
    fn tells_how_certain_a_result_is() {
        let (mean, low, high) = range(&[-1., -1.2, -0.8, -1., -1.1, -0.9]);
        assert!((mean + 1.).abs() < 0.01);
        assert!(low > -1.2 && high < -0.8, "{low} to {high}");
        let mut impact = Impact::default();
        finish(
            &mut impact,
            &[
                [(198., 99.), (200., 100.)],
                [(297., 148.5), (300., 150.)],
                [(99., 49.5), (100., 50.)],
            ],
        );
        assert!((impact.average.0 + 1.).abs() < 0.01);
        assert_eq!(impact.stage, Stage::Done);
        assert_eq!((impact.with, impact.without), (198., 200.));
    }

    #[test]
    fn needs_permission() {
        // Without it, there is an answer that people understand. With it, it works.
        if let Err(problem) = Watch::start(std::process::id()) {
            assert!(problem.contains("administrators"), "{problem}");
        }
    }
}
