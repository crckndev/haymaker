//! Switches a recorder on and off in random order next to the stand-in game.

use crate::Result;
use crate::args::Args;
use crate::usage::{GpuEngines, Memory, Process, SystemLoad};
use capture::clock_now;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

/// Left out at the start of each block, while the recorder starts or stops.
const SETTLE: Duration = Duration::from_millis(900);

struct Block {
    pair: usize,
    on: bool,
    from: i64,
    to: i64,
}

#[derive(Default)]
struct Load {
    cpu: f64,
    memory: Memory,
    engines: Vec<(String, f64)>,
    desktop_3d: f64,
}

/// The complete comparison: capture methods first, then conversions, then presets.
pub fn full(args: &mut Args) -> Result<()> {
    let runs = [
        "queue:2/pixel/4",
        "queue:3/pixel/4",
        "gap:14.6/pixel/4",
        "monitor:2/pixel/4",
        "screen/pixel/4",
        "queue:2/compute/4",
        "queue:2/video/4",
        "queue:2/pixel/1",
    ];
    let busy = SystemLoad::new();
    std::thread::sleep(Duration::from_secs(2));
    let busy = busy.percent();
    println!("the rest of the PC is {busy:.0}% busy");
    if busy > 15.0 && !args.flag("--anyway") {
        return Err(
            "too much else is running for a fair result (--anyway to run regardless)".into(),
        );
    }
    for run in runs {
        args.add(&["--run", run]);
    }
    args.add(&["--main-screen", "--pairs", "8", "--block", "3.5"]);
    self::run(args)
}

pub fn run(args: &mut Args) -> Result<()> {
    let ms: f64 = args.value("--ms", 4.0)?;
    let cap: f64 = args.value("--cap", 0.0)?;
    let pairs: usize = args.value("--pairs", 6)?;
    let block = Duration::from_secs_f64(args.value("--block", 4.0)?);
    let mut runs = args.all("--run");
    if runs.is_empty() {
        runs.push("single/pixel/4".into());
    }
    let main_screen = args.flag("--main-screen");
    let mut seed = clock_now() as u64 | 1;
    let folder = std::env::temp_dir().join("recorder-bench");
    std::fs::create_dir_all(&folder)?;
    let log = folder.join("game.log");

    let (ms, cap, log_name) = (
        ms.to_string(),
        cap.to_string(),
        log.to_string_lossy().into_owned(),
    );
    let mut game_args = vec!["game", "--ms", &ms, "--cap", &cap, "--log", &log_name];
    if main_screen {
        game_args.push("--main-screen");
    }
    let mut game = Program::spawn(&game_args)?;
    let ready = game.line()?;
    let window = ready
        .split(' ')
        .nth(1)
        .ok_or("the game did not start")?
        .to_owned();
    std::thread::sleep(Duration::from_secs(1));

    let mut results = Vec::new();
    for name in &runs {
        game.check("game")?;
        match measure(name, &window, pairs, block, &folder, &mut seed) {
            Ok(result) => results.push(result),
            Err(error) => println!("{name}: {error}"),
        }
    }
    game.check("game")?;
    game.say("quit")?;
    game.child.wait()?;

    let text = std::fs::read_to_string(&log)?;
    let (mut presents, mut modes) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let mut fields = line.split(' ');
        match (
            fields.next(),
            fields.next().and_then(|t| t.parse::<i64>().ok()),
            fields.next(),
        ) {
            (Some("p"), Some(time), _) => presents.push(time),
            (Some("m"), Some(time), Some(mode)) => modes.push((time, mode.to_owned())),
            _ => {}
        }
    }
    println!(
        "game: {ready}, seed {seed}, {pairs} pairs of {:.0} s blocks",
        block.as_secs_f64()
    );
    for Measured {
        name,
        blocks,
        loads,
        report,
        check,
    } in &results
    {
        print_result(name, blocks, loads, &presents, &modes);
        println!("  recorder: {report}\n  video:    {check}");
    }
    std::fs::remove_dir_all(&folder)?;
    Ok(())
}

struct Measured {
    name: String,
    blocks: Vec<Block>,
    loads: Vec<Load>,
    report: String,
    check: String,
}

fn measure(
    name: &str,
    window: &str,
    pairs: usize,
    block: Duration,
    folder: &std::path::Path,
    seed: &mut u64,
) -> Result<Measured> {
    let parts: Vec<&str> = name.split('/').collect();
    let [capture, convert, preset] = parts[..] else {
        return Err(format!("bad run \"{name}\"").into());
    };
    let video = folder.join("run.h264");
    let mut recorder = Program::spawn(&[
        "record",
        "--control",
        "--window",
        window,
        "--capture",
        capture,
        "--convert",
        convert,
        "--preset",
        preset,
        "--out",
        &video.to_string_lossy(),
    ])?;
    recorder.line()?;
    let process = Process::open(recorder.child.id())?;
    let desktop = desktop_pid();
    let engines = GpuEngines::new()?;
    let (mut blocks, mut loads, mut report) = (Vec::new(), Vec::new(), String::new());
    for pair in 0..pairs {
        let first = random(seed).is_multiple_of(2);
        for on in [first, !first] {
            recorder.check("recorder")?;
            if on {
                recorder.say("on")?;
            }
            std::thread::sleep(SETTLE);
            engines.collect()?;
            let (from, cpu) = (clock_now(), process.cpu_time()?);
            std::thread::sleep(block);
            engines.collect()?;
            let (to, cpu_after) = (clock_now(), process.cpu_time()?);
            if on {
                let mut load = Load {
                    memory: process.memory()?,
                    ..Default::default()
                };
                load.cpu = (cpu_after - cpu) as f64 / (to - from) as f64 * 100.0 / threads();
                for ((pid, engine), value) in engines.read()? {
                    if pid == recorder.child.id() {
                        load.engines.push((engine, value));
                    } else if Some(pid) == desktop && engine == "3d" {
                        load.desktop_3d = value;
                    }
                }
                loads.push(load);
                recorder.say("off")?;
                report = recorder.line()?;
            }
            blocks.push(Block { pair, on, from, to });
        }
    }
    recorder.say("quit")?;
    recorder.child.wait()?;
    let check = crate::check::summary(&video.to_string_lossy(), 60)
        .unwrap_or_else(|e| format!("check failed: {e}"));
    Ok(Measured {
        name: name.into(),
        blocks,
        loads,
        report,
        check,
    })
}

fn print_result(
    name: &str,
    blocks: &[Block],
    loads: &[Load],
    presents: &[i64],
    modes: &[(i64, String)],
) {
    let measured: Vec<(usize, bool, f64, f64)> = blocks
        .iter()
        .filter_map(|b| {
            let times = &presents[presents.partition_point(|&t| t < b.from)
                ..presents.partition_point(|&t| t <= b.to)];
            let mut frames: Vec<f64> = times
                .windows(2)
                .map(|w| (w[1] - w[0]) as f64 / 10_000.0)
                .collect();
            if frames.is_empty() {
                return None;
            }
            let average = 1000.0 * frames.len() as f64 / frames.iter().sum::<f64>();
            frames.sort_by(|a, b| b.total_cmp(a));
            let worst = &frames[..(frames.len() / 100).max(1)];
            let low = 1000.0 * worst.len() as f64 / worst.iter().sum::<f64>();
            Some((b.pair, b.on, average, low))
        })
        .collect();
    let change = |pick: fn(&(usize, bool, f64, f64)) -> f64| {
        let pairs = blocks.iter().map(|b| b.pair).max().unwrap_or(0) + 1;
        let differences: Vec<f64> = (0..pairs)
            .filter_map(|p| {
                let on = measured.iter().find(|m| m.0 == p && m.1)?;
                let off = measured.iter().find(|m| m.0 == p && !m.1)?;
                Some((pick(on) - pick(off)) / pick(off) * 100.0)
            })
            .collect();
        interval(&differences)
    };
    let mean = |on: bool, pick: fn(&(usize, bool, f64, f64)) -> f64| {
        let values: Vec<f64> = measured.iter().filter(|m| m.1 == on).map(pick).collect();
        values.iter().sum::<f64>() / values.len().max(1) as f64
    };
    let (fps, fps_range) = change(|m| m.2);
    let (low, low_range) = change(|m| m.3);
    println!("\n{name}");
    println!(
        "  average:  {:.1} fps off, {:.1} on: {fps:+.2}% (95%: {:+.2} to {:+.2})",
        mean(false, |m| m.2),
        mean(true, |m| m.2),
        fps - fps_range,
        fps + fps_range
    );
    println!(
        "  1% low:   {:.1} fps off, {:.1} on: {low:+.2}% (95%: {:+.2} to {:+.2})",
        mean(false, |m| m.3),
        mean(true, |m| m.3),
        low - low_range,
        low + low_range
    );
    let count = loads.len().max(1) as f64;
    let engine = |name: &str| {
        loads
            .iter()
            .flat_map(|l| &l.engines)
            .filter(|(e, _)| e.starts_with(name))
            .map(|(_, v)| v)
            .sum::<f64>()
            / count
    };
    let megabytes = |pick: fn(&Memory) -> u64| {
        loads.iter().map(|l| pick(&l.memory)).max().unwrap_or(0) as f64 / 1048576.0
    };
    println!(
        "  cost:     cpu {:.3}%, ram {:.1} MB, committed {:.0} MB, gpu 3d {:.2}%, compute {:.2}%, video {:.2}%, encoder {:.1}%, desktop 3d {:.2}%",
        loads.iter().map(|l| l.cpu).sum::<f64>() / count,
        megabytes(|m| m.private_working_set),
        megabytes(|m| m.committed),
        engine("3d"),
        engine("compute"),
        engine("videoprocessing"),
        engine("videoencode"),
        loads.iter().map(|l| l.desktop_3d).sum::<f64>() / count,
    );
    let paths = |on: bool| {
        let mut counts = [0usize; 4];
        for (time, mode) in modes {
            if blocks
                .iter()
                .any(|b| b.on == on && *time >= b.from && *time <= b.to)
                && let Some(slot) = mode.parse::<usize>().ok().and_then(|m| counts.get_mut(m))
            {
                *slot += 1;
            }
        }
        format!(
            "composed {} overlay {} direct {}",
            counts[0], counts[1], counts[2]
        )
    };
    println!("  screen:   off [{}], on [{}]", paths(false), paths(true));
}

/// Mean and the half width of its 95% range.
fn interval(values: &[f64]) -> (f64, f64) {
    const T95: [f64; 15] = [
        12.71, 4.30, 3.18, 2.78, 2.57, 2.45, 2.36, 2.31, 2.26, 2.23, 2.20, 2.18, 2.16, 2.14, 2.13,
    ];
    let n = values.len();
    let mean = values.iter().sum::<f64>() / n.max(1) as f64;
    if n < 2 {
        return (mean, f64::INFINITY);
    }
    let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1) as f64;
    (
        mean,
        T95.get(n - 2).unwrap_or(&2.0) * (variance / n as f64).sqrt(),
    )
}

struct Program {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Program {
    fn spawn(args: &[&str]) -> Result<Self> {
        let mut child = Command::new(std::env::current_exe()?)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().ok_or("no input")?;
        let output = BufReader::new(child.stdout.take().ok_or("no output")?);
        Ok(Self {
            child,
            input,
            output,
        })
    }

    fn check(&mut self, name: &str) -> Result<()> {
        match self.child.try_wait()? {
            Some(status) => Err(format!("the {name} closed early ({status})").into()),
            None => Ok(()),
        }
    }

    fn say(&mut self, text: &str) -> Result<()> {
        match writeln!(self.input, "{text}").and_then(|()| self.input.flush()) {
            Ok(()) => Ok(()),
            Err(_) => Err(self.ended()),
        }
    }

    fn ended(&mut self) -> Box<dyn std::error::Error> {
        match self.child.wait() {
            Ok(status) => format!("a helper process ended early ({status})").into(),
            Err(error) => error.into(),
        }
    }

    fn line(&mut self) -> Result<String> {
        let mut line = String::new();
        if self.output.read_line(&mut line)? == 0 {
            return Err(self.ended());
        }
        Ok(line.trim().to_owned())
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        // Closing its input makes the helper leave on its own. This covers a stuck one.
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
        }
    }
}

fn desktop_pid() -> Option<u32> {
    let output = Command::new("tasklist")
        .args(["/fi", "imagename eq dwm.exe", "/fo", "csv", "/nh"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .split("\",\"")
        .nth(1)?
        .parse()
        .ok()
}

fn threads() -> f64 {
    std::thread::available_parallelism().map_or(1, usize::from) as f64
}

fn random(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state >> 20
}

#[cfg(test)]
mod tests {
    use super::interval;

    #[test]
    fn range_matches_a_worked_example() {
        let (mean, half) = interval(&[1.0, 2.0, 3.0, 4.0]);
        assert!((mean - 2.5).abs() < 1e-9);
        assert!((half - 2.053).abs() < 0.01, "{half}");
    }
}
