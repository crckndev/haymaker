//! Small pictures and waveforms made once per clip, so the library never opens the video.

use crate::scale::{Scaler, bgra_texture};
use crate::{AudioReader, MS, RATE, VideoReader};
use gpu::{Error, Gpu, Result};
use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};
use std::fs;
use std::path::{Path, PathBuf};
use windows::Win32::Graphics::Direct3D11::*;

/// Pictures in a scrub strip, side by side in rows of `STRIP_COLUMNS`.
pub const STRIP_FRAMES: u32 = 30;
const STRIP_COLUMNS: u32 = 6;
pub const STRIP_SIZE: (u32, u32) = (320, 180);
const POSTER_SIZE: (u32, u32) = (640, 360);
/// Loudness values per second and track.
pub const WAVE_RATE: u32 = 50;

/// Where a clip's small files are.
pub struct Preview {
    pub poster: PathBuf,
    pub strip: PathBuf,
    pub waves: PathBuf,
}

impl Preview {
    pub fn for_clip(video: &Path) -> Self {
        let beside = |end: &str| video.with_extension(end);
        Self {
            poster: beside("poster.jpg"),
            strip: beside("strip.jpg"),
            waves: beside("waves"),
        }
    }
}

/// Makes the poster at `poster_at`, the strip, and the waveforms of `audio_tracks` tracks.
pub fn make_preview(
    gpu: &Gpu,
    video: &Path,
    length: i64,
    poster_at: i64,
    audio_tracks: u32,
) -> Result<Preview> {
    let preview = Preview::for_clip(video);
    let mut reader = VideoReader::open(gpu, video)?;
    let source = (reader.width, reader.height);

    let mut shrink = Shrink::new(gpu, source, POSTER_SIZE)?;
    let picture = shrink.picture_at(&mut reader, poster_at)?;
    write_jpeg(&preview.poster, &picture, POSTER_SIZE)?;

    let mut shrink = Shrink::new(gpu, source, STRIP_SIZE)?;
    let sheet = (
        STRIP_SIZE.0 * STRIP_COLUMNS,
        STRIP_SIZE.1 * STRIP_FRAMES.div_ceil(STRIP_COLUMNS),
    );
    let mut pixels = vec![0u8; (sheet.0 * sheet.1 * 3) as usize];
    for index in 0..STRIP_FRAMES {
        // Keyframes come once a second, so taking the nearest one is quick and close enough.
        let time = length * i64::from(index) / i64::from(STRIP_FRAMES);
        let picture = shrink.keyframe_near(&mut reader, time)?;
        let (column, row) = (index % STRIP_COLUMNS, index / STRIP_COLUMNS);
        let width = STRIP_SIZE.0 as usize * 3;
        for (y, line) in picture.chunks_exact(width).enumerate() {
            let at = ((row * STRIP_SIZE.1) as usize + y) * sheet.0 as usize * 3
                + column as usize * width;
            pixels[at..at + width].copy_from_slice(line);
        }
    }
    write_jpeg(&preview.strip, &pixels, sheet)?;

    let waves = (0..audio_tracks)
        .map(|track| loudness(video, track, length))
        .collect::<Result<Vec<_>>>()?;
    let mut bytes = Vec::new();
    for wave in &waves {
        bytes.extend((wave.len() as u32).to_le_bytes());
        bytes.extend(wave);
    }
    fs::write(&preview.waves, bytes).map_err(|_| Error::Unsupported("writing next to the clip"))?;
    Ok(preview)
}

/// Loudness of each track, `WAVE_RATE` values a second from 0 to 255.
pub fn read_waves(path: &Path) -> Vec<Vec<u8>> {
    let bytes = fs::read(path).unwrap_or_default();
    let mut rest = &bytes[..];
    let mut waves = Vec::new();
    while let Some((length, after)) = rest.split_first_chunk::<4>() {
        let length = (u32::from_le_bytes(*length) as usize).min(after.len());
        waves.push(after[..length].to_vec());
        rest = &after[length..];
    }
    waves
}

fn loudness(video: &Path, track: u32, length: i64) -> Result<Vec<u8>> {
    let mut reader = AudioReader::open(video, track)?;
    let mut peaks = vec![0f32; (length * i64::from(WAVE_RATE) / (1000 * MS)) as usize + 1];
    let mut samples = Vec::new();
    while let Some(time) = reader.read(&mut samples)? {
        let first = time * i64::from(RATE) / (1000 * MS);
        for (index, frame) in samples.as_chunks::<2>().0.iter().enumerate() {
            let slot = (first + index as i64) * i64::from(WAVE_RATE) / i64::from(RATE);
            if let Some(peak) = peaks.get_mut(slot.max(0) as usize) {
                *peak = peak.max(frame[0].abs()).max(frame[1].abs());
            }
        }
        samples.clear();
    }
    // Ears judge loudness by ratio, so a curve shows quiet speech next to gunfire.
    Ok(peaks
        .into_iter()
        .map(|p| (p.min(1.0).powf(0.6) * 255.0) as u8)
        .collect())
}

/// Shrinks single pictures and brings them back to normal memory as RGB.
struct Shrink {
    gpu: Gpu,
    scaler: Scaler,
    target: ID3D11Texture2D,
    view: ID3D11VideoProcessorOutputView,
    staging: ID3D11Texture2D,
    size: (u32, u32),
}

impl Shrink {
    fn new(gpu: &Gpu, source: (u32, u32), size: (u32, u32)) -> Result<Self> {
        let scaler = Scaler::new(gpu, source, size)?;
        let target = bgra_texture(gpu, size, false)?;
        let view = scaler.output(&target)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        let mut staging = None;
        unsafe {
            target.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            gpu.device
                .CreateTexture2D(&desc, None, Some(&mut staging))?;
        }
        let staging = staging.ok_or(Error::Unsupported("picture memory"))?;
        Ok(Self {
            gpu: gpu.clone(),
            scaler,
            target,
            view,
            staging,
            size,
        })
    }

    fn keyframe_near(&mut self, reader: &mut VideoReader, time: i64) -> Result<Vec<u8>> {
        reader.seek(time)?;
        let decoded = reader.read()?.ok_or(Error::Unsupported("an empty video"))?;
        self.take(&decoded)
    }

    fn picture_at(&mut self, reader: &mut VideoReader, time: i64) -> Result<Vec<u8>> {
        reader.seek(time)?;
        let mut last = reader.read()?.ok_or(Error::Unsupported("an empty video"))?;
        while last.time < time {
            let Some(next) = reader.read()? else { break };
            last = next;
        }
        self.take(&last)
    }

    fn take(&mut self, decoded: &crate::Decoded) -> Result<Vec<u8>> {
        self.scaler.run(decoded, &self.view)?;
        let context = &self.gpu.context;
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        let mut rgb = Vec::with_capacity((self.size.0 * self.size.1 * 3) as usize);
        unsafe {
            context.CopyResource(&self.staging, &self.target);
            context.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            for y in 0..self.size.1 {
                let line = map.pData.cast::<u8>().add((y * map.RowPitch) as usize);
                let line = std::slice::from_raw_parts(line, self.size.0 as usize * 4);
                rgb.extend(
                    line.as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|&[b, g, r, _]| [r, g, b]),
                );
            }
            context.Unmap(&self.staging, 0);
        }
        Ok(rgb)
    }
}

fn write_jpeg(path: &Path, rgb: &[u8], size: (u32, u32)) -> Result<()> {
    const FAILED: Error = Error::Unsupported("writing next to the clip");
    let mut bytes = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut bytes, 88);
    encoder
        .write_image(rgb, size.0, size.1, ExtendedColorType::Rgb8)
        .map_err(|_| FAILED)?;
    fs::write(path, bytes).map_err(|_| FAILED)
}
