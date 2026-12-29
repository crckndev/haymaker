//! Reads the frame numbers back out of a recording.

use crate::Result;
use crate::args::Args;
use std::process::{Command, Stdio};

pub fn run(args: &mut Args) -> Result<()> {
    let fps: usize = args.value("--fps", 60)?;
    let file = args.command().ok_or("which file?")?;
    println!("{}", summary(&file, fps)?);
    Ok(())
}

pub fn summary(file: &str, fps: usize) -> Result<String> {
    let numbers = read_numbers(file)?;
    if numbers.len() < 2 * fps {
        return Err("recording is too short to check".into());
    }
    let distinct = |frames: &[u32]| 1 + frames.windows(2).filter(|w| w[0] != w[1]).count();
    // The first second includes start-up, and the last one is usually cut short.
    let seconds: Vec<usize> = numbers.chunks_exact(fps).skip(1).map(distinct).collect();
    let worst = seconds.iter().min().copied().unwrap_or(0);
    let average = seconds.iter().sum::<usize>() as f64 / seconds.len().max(1) as f64;
    let backwards = numbers.windows(2).filter(|w| w[1] < w[0]).count();
    Ok(format!(
        "frames={} distinct_per_second_avg={average:.1} distinct_per_second_worst={worst} backwards={backwards}",
        numbers.len()
    ))
}

fn read_numbers(file: &str) -> Result<Vec<u32>> {
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-i",
            file,
            "-vf",
            "crop=iw:32:0:16,scale=32:1:flags=area,format=gray",
        ])
        .args(["-fps_mode", "passthrough", "-f", "rawvideo", "-"])
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr)
            .trim()
            .to_owned()
            .into());
    }
    let read = |cells: &[u8; 32]| {
        cells
            .iter()
            .enumerate()
            .fold(0u32, |number, (bit, &level)| {
                number | u32::from(level > 127) << bit
            })
    };
    Ok(output.stdout.as_chunks::<32>().0.iter().map(read).collect())
}
