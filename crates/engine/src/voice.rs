//! Listens to the microphone for commands while a game runs. Finding out whether someone speaks
//! costs next to nothing and happens here. Only what was said goes to a process of its own that
//! knows the words, because Windows' speech recognition takes a lot of memory.

use sound::{Capture, Source};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use voice::{Cutter, HERTZ, Heard, Recognizer, Utterance};
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};

/// Windows keeps a second of the microphone, so this is often enough.
const VISIT: Duration = Duration::from_millis(80);

/// A command, or something that sounded like one.
pub struct Spoken {
    pub heard: Heard,
    /// When the first word began, on the performance counter.
    pub time: i64,
}

/// Listens until it is dropped.
pub struct Voice {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Voice {
    pub fn start(
        name: String,
        microphone: Option<String>,
        give: impl Fn(Spoken) + Send + 'static,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let own = stop.clone();
        let thread = std::thread::Builder::new()
            .name("voice".into())
            .stack_size(128 * 1024)
            .spawn(move || listen(&name, microphone, &own, &give))
            .ok();
        Self { stop, thread }
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn listen(name: &str, microphone: Option<String>, stop: &AtomicBool, give: &dyn Fn(Spoken)) {
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let mut open: Option<Capture> = None;
    let mut next_try = Instant::now();
    let mut cutter = Cutter::default();
    let mut said: Vec<Utterance> = Vec::new();
    let mut helper: Option<Helper> = None;
    let mut starts = 0;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(VISIT);
        if open.is_none() && Instant::now() >= next_try {
            next_try = Instant::now() + Duration::from_secs(3);
            open = Capture::open(Source::Microphone(microphone.clone())).ok();
        }
        let Some(capture) = &mut open else {
            continue;
        };
        let read = capture.read(|time, samples| cutter.hear(time, samples, |u| said.push(u)));
        if read.is_err() {
            // It was unplugged.
            open = None;
        }
        for utterance in said.drain(..) {
            if helper.is_none() && starts < 5 {
                starts += 1;
                helper = Helper::start(name);
            }
            let Some(running) = &mut helper else {
                return;
            };
            match running.ask(&utterance.samples) {
                Ok(Some(heard)) => {
                    let time = utterance.time + i64::from(heard.begins_ms) * 10_000;
                    give(Spoken { heard, time });
                }
                Ok(None) => {}
                Err(_) => helper = None,
            }
        }
    }
}

/// The process that knows the words.
struct Helper {
    child: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
}

impl Helper {
    fn start(name: &str) -> Option<Self> {
        let mut child = Command::new(std::env::current_exe().ok()?)
            .args(["--listen", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(BELOW_NORMAL_PRIORITY_CLASS.0 | CREATE_NO_WINDOW.0)
            .spawn()
            .ok()?;
        let (to, from) = (child.stdin.take()?, child.stdout.take()?);
        Some(Self {
            child,
            to,
            from: BufReader::new(from),
        })
    }

    fn ask(&mut self, samples: &[i16]) -> std::io::Result<Option<Heard>> {
        self.to.write_all(&(samples.len() as u32).to_le_bytes())?;
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        self.to.write_all(&bytes)?;
        self.to.flush()?;
        let mut line = String::new();
        if self.from.read_line(&mut line)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        Ok(serde_json::from_str(&line)?)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The other end: gets pieces of sound, and answers each with a line.
pub fn serve(name: &str) -> ExitCode {
    let Ok(recognizer) = Recognizer::new(name) else {
        return ExitCode::FAILURE;
    };
    let mut from = std::io::stdin().lock();
    let mut to = std::io::stdout().lock();
    let mut length = [0u8; 4];
    while from.read_exact(&mut length).is_ok() {
        let count = u32::from_le_bytes(length) as usize;
        // Nobody talks for a minute without a break.
        if count > HERTZ as usize * 60 {
            return ExitCode::FAILURE;
        }
        let mut bytes = vec![0u8; count * 2];
        if from.read_exact(&mut bytes).is_err() {
            break;
        }
        let samples: Vec<i16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        let heard = recognizer.listen(&samples).ok().flatten();
        let line = serde_json::to_string(&heard).unwrap_or_else(|_| "null".into());
        if writeln!(to, "{line}").and_then(|()| to.flush()).is_err() {
            break;
        }
    }
    ExitCode::SUCCESS
}
