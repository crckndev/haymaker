//! The bare recorder: capture, convert, encode, and nothing else.

use crate::Result;
use crate::args::Args;
use crate::usage::{Process, Steps, SystemLoad, thread_times};
use capture::{Limit, ScreenCapture, Source, Ticker, WindowCapture};
use encode::nvenc::{Nvenc, pictures as in_flight};
use encode::{Packet, Settings};
use gpu::{Converter, Gpu, GpuTimer, Method};
use std::fs::File;
use std::io::{BufRead, BufWriter, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromWindow};
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

#[derive(Clone, Copy, Debug)]
pub enum Capture {
    Window(Limit),
    Monitor(Limit),
    Screen,
}

#[derive(Clone, Debug)]
pub struct Options {
    window: usize,
    capture: Capture,
    method: Method,
    preset: u8,
    fps: u32,
    out: Option<String>,
    trim: bool,
    /// Measure the conversion on the GPU. Costs a little processor time itself.
    gpu_time: bool,
}

pub fn parse_capture(text: &str) -> Result<Capture> {
    let (kind, value) = text.split_once(':').unwrap_or((text, "0"));
    let value: f64 = value.parse()?;
    Ok(match kind {
        "queue" => Capture::Window(Limit::Queue(value as i32)),
        "gap" => Capture::Window(Limit::MinInterval(Duration::from_secs_f64(value / 1000.0))),
        "monitor" => Capture::Monitor(Limit::Queue(value as i32)),
        "screen" => Capture::Screen,
        _ => return Err(format!("unknown capture \"{text}\"").into()),
    })
}

pub fn parse_method(text: &str) -> Result<Method> {
    Ok(match text {
        "pixel" => Method::Pixel,
        "compute" => Method::Compute,
        "video" => Method::Video,
        _ => return Err(format!("unknown conversion \"{text}\"").into()),
    })
}

pub fn command(args: &mut Args) -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Window capture keeps threads of its own. Without this, Windows unloads its library
        // under them as soon as the recording thread ends, which crashes the process.
        CoIncrementMTAUsage()?;
    }
    let options = Options {
        window: args.value("--window", 0)?,
        capture: parse_capture(&args.text("--capture").unwrap_or_else(|| "queue:2".into()))?,
        method: parse_method(&args.text("--convert").unwrap_or_else(|| "pixel".into()))?,
        preset: args.value("--preset", 4)?,
        fps: args.value("--fps", 60)?,
        out: args.text("--out"),
        trim: !args.flag("--no-trim"),
        gpu_time: args.flag("--gpu-time"),
    };
    if args.flag("--profile") {
        return profile(options);
    }
    if !args.flag("--control") {
        let seconds: f64 = args.value("--seconds", 5.0)?;
        let recording = Recording::start(options);
        std::thread::sleep(Duration::from_secs_f64(seconds));
        println!("{}", recording.stop()?);
        return Ok(());
    }
    // Driven over standard input by the A/B test.
    println!("ready {}", std::process::id());
    std::io::stdout().flush()?;
    let mut recording = None;
    for line in std::io::stdin().lock().lines() {
        match line?.as_str() {
            "on" => recording = Some(Recording::start(options.clone())),
            "off" => {
                let report = recording.take().map(Recording::stop).transpose()?;
                println!("{}", report.unwrap_or_default());
                std::io::stdout().flush()?;
            }
            _ => break,
        }
    }
    Ok(())
}

/// Shows where memory and processor time go while recording.
fn profile(options: Options) -> Result<()> {
    let process = Process::open(std::process::id())?;
    let recording = Recording::start(options);
    std::thread::sleep(Duration::from_millis(1200));
    let busy_before = SystemLoad::new();
    let (before, start, cpu) = (thread_times()?, Instant::now(), process.cpu_time()?);
    std::thread::sleep(Duration::from_secs(4));
    let (after, seconds) = (thread_times()?, start.elapsed().as_secs_f64());
    let cpu = (process.cpu_time()? - cpu) as f64 / 10_000.0 / seconds;
    println!(
        "total {cpu:.1} ms of processor time per second, whole PC {:.0}% busy",
        busy_before.percent()
    );
    // The cycle counter runs at a fixed rate, so its share of the total gives milliseconds.
    let mut busy: Vec<_> = after
        .iter()
        .map(|(id, module, cycles)| {
            let earlier = before.iter().find(|t| t.0 == *id).map_or(0, |t| t.2);
            (cycles - earlier, module)
        })
        .collect();
    busy.sort_by_key(|b| std::cmp::Reverse(b.0));
    let sum = busy.iter().map(|b| b.0).sum::<u64>().max(1) as f64;
    for (cycles, module) in busy.iter().take(8) {
        println!(
            "  {:5.1} ms  thread started by {module}",
            *cycles as f64 / sum * cpu
        );
    }
    println!("  {} threads in total", busy.len());
    println!("{}", recording.stop()?);
    Ok(())
}

/// Prints memory after a setup step, when profiling.
fn stage(name: &str) {
    if std::env::var_os("BENCH_STAGES").is_some()
        && let Ok(memory) = Process::open(std::process::id()).and_then(|p| p.memory())
    {
        let mb = |bytes: u64| bytes as f64 / 1_048_576.0;
        println!(
            "  ram {:5.1} MB, committed {:5.1} MB  {name}",
            mb(memory.private_working_set),
            mb(memory.committed)
        );
    }
}

struct Recording {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<std::result::Result<String, String>>,
}

impl Recording {
    fn start(options: Options) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn({
            let stop = stop.clone();
            move || record(&options, &stop).map_err(|e| e.to_string())
        });
        Self { stop, thread }
    }

    fn stop(self) -> Result<String> {
        self.stop.store(true, Ordering::Relaxed);
        Ok(self
            .thread
            .join()
            .map_err(|_| "recorder thread panicked")??)
    }
}

fn record(options: &Options, stop: &AtomicBool) -> Result<String> {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let window = HWND(options.window as *mut _);
    let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTOPRIMARY) };
    stage("process started");
    let gpu = Gpu::for_monitor(monitor)?;
    stage("+ Direct3D device");
    let started = Instant::now();

    let mut source: Box<dyn Source> = match options.capture {
        Capture::Window(limit) => Box::new(WindowCapture::new(&gpu, window, limit)?),
        Capture::Monitor(limit) => {
            Box::new(WindowCapture::for_monitor(&gpu, monitor, limit, false)?)
        }
        Capture::Screen => Box::new(ScreenCapture::new(&gpu, monitor, Default::default())?),
    };
    let first = loop {
        if let Some(frame) = source.next()? {
            break frame;
        }
        if started.elapsed() > Duration::from_secs(2) {
            return Err("nothing to capture".into());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let (width, height) = (first.width & !1, first.height & !1);
    drop(first);
    source.release();
    stage("+ capture");

    let mut converter = Converter::new(&gpu, options.method, (width, height), (width, height))?;
    let pictures = (0..in_flight(120))
        .map(|_| converter.create_output(width, height))
        .collect::<gpu::Result<_>>()?;
    stage("+ converter and 6 pictures");
    let settings = Settings {
        width,
        height,
        fps: options.fps,
        bitrate: 25_000_000,
        max_bitrate: 40_000_000,
    };
    let bytes = Arc::new(AtomicU64::new(0));
    let mut file = options
        .out
        .as_ref()
        .map(File::create)
        .transpose()?
        .map(|f| BufWriter::with_capacity(1 << 20, f));
    let sink = {
        let bytes = bytes.clone();
        move |packet: Packet| {
            bytes.fetch_add(packet.data.len() as u64, Ordering::Relaxed);
            if let Some(file) = &mut file {
                let _ = file.write_all(packet.data);
            }
        }
    };
    let mut encoder = Nvenc::new(&gpu, &settings, options.preset, pictures, sink)?;
    let setup = started.elapsed();
    stage("+ encoder");

    let mut timer = GpuTimer::new(&gpu.device, &gpu.context);
    let mut ticker = Ticker::new(options.fps)?;
    let mut times: Vec<i64> = Vec::new();
    let (mut ticks, mut late) = (0u64, 0u64);
    let mut steps = Steps::default();
    steps.start();
    while !stop.load(Ordering::Relaxed) {
        let tick = ticker.wait()?;
        if tick.index == u64::from(options.fps) && options.trim {
            // Start-up touches far more memory than recording does. Hand it back once.
            let _ = unsafe { K32EmptyWorkingSet(GetCurrentProcess()) };
        }
        steps.mark("wait");
        ticks += 1 + tick.missed;
        late += tick.missed;
        for index in tick.index - tick.missed..tick.index {
            encoder.repeat(index)?;
        }
        let frame = source.next()?;
        steps.mark("take frame");
        let Some(frame) = frame else {
            encoder.repeat(tick.index)?;
            continue;
        };
        let Some(index) = encoder.acquire(None)? else {
            source.release();
            encoder.skip();
            continue;
        };
        steps.mark("find picture");
        if options.gpu_time {
            timer.begin()?;
        }
        converter.convert(&frame.texture, (width, height), encoder.picture(index))?;
        if options.gpu_time {
            timer.end();
        }
        steps.mark("convert");
        times.push(frame.time);
        // Handing the picture to the encoder also sends the conversion to the GPU, so the
        // frame can go back right after without a separate flush.
        encoder.submit(index, tick.index)?;
        steps.mark("encode call");
        source.release();
        steps.mark("give frame back");
        timer.collect();
    }
    stage("after recording");
    if std::env::var_os("BENCH_STAGES").is_some() {
        println!("  recording thread: {}", steps.share());
    }
    let stats = encoder.finish()?;

    let gaps: Vec<f64> = times
        .windows(2)
        .map(|w| (w[1] - w[0]) as f64 / 10_000.0)
        .collect();
    let mean = gaps.iter().sum::<f64>() / gaps.len().max(1) as f64;
    let spread =
        (gaps.iter().map(|g| (g - mean).powi(2)).sum::<f64>() / gaps.len().max(1) as f64).sqrt();
    let worst = gaps.iter().copied().fold(0.0, f64::max);
    let convert = timer.results.iter().sum::<f64>() / timer.results.len().max(1) as f64;
    let seconds = ticks as f64 / f64::from(options.fps);
    Ok(format!(
        "size={width}x{height} setup_ms={:.0} ticks={ticks} fresh={} repeated={} skipped={} late={late} \
         gap_ms={mean:.2} gap_spread_ms={spread:.2} gap_worst_ms={worst:.1} convert_gpu_ms={convert:.3} \
         encode_ms={:.1} encode_worst_ms={:.1} mbps={:.1}",
        setup.as_secs_f64() * 1000.0,
        stats.encoded,
        stats.repeated,
        stats.skipped,
        stats.average().as_secs_f64() * 1000.0,
        stats.slowest.as_secs_f64() * 1000.0,
        bytes.load(Ordering::Relaxed) as f64 * 8.0 / 1e6 / seconds.max(0.001),
    ))
}
