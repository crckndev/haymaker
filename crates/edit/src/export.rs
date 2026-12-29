//! Turns an edit into a video file, with whatever video chip the PC has.

use crate::copy::copy;
use crate::model::*;
use crate::render::{Canvas, Renderer};
use crate::sound::Mixer;
use gpu::{Converter, Error, Gpu, Method, Result};
use media::RATE;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, HSTRING, Interface};

const MISSING: Error = Error::Unsupported("Windows media features");
/// Bits per second for the sound.
const SOUND: u32 = 192_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    /// As good as the footage. A clip that was only cut is copied without any loss. For
    /// everything else the encoder gets far more than the footage has.
    Original,
    /// Bits per second for the picture.
    Bitrate(u32),
    /// Bytes for the whole file, which are never exceeded.
    Size(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportSettings {
    pub file: PathBuf,
    pub size: (u32, u32),
    pub fps: u32,
    pub limit: Limit,
    /// Smaller files at the same quality, but fewer programs can play them.
    pub hevc: bool,
    pub range: Option<(Time, Time)>,
}

#[derive(Clone, Debug)]
pub struct ExportReport {
    pub bytes: u64,
    pub length: Time,
    pub took: Duration,
}

/// A sensible picture for a file size: height, pictures per second, and bits per second.
pub fn fitting(bytes: u64, length: Time, height: u32, fps: u32) -> (u32, u32, u32) {
    let seconds = (length as f64 / SECOND as f64).max(0.1);
    let sound = f64::from(sound_rate(Limit::Size(bytes), length));
    // The container needs a little for its index.
    let rate = ((bytes as f64 * 8. * 0.965 - 60_000.) / seconds - sound).max(150_000.);
    // Bits per pixel below which a game picture falls apart.
    let good = |h: u32, fps: u32| {
        rate / (f64::from(h) * f64::from(h) * 16. / 9. * f64::from(fps)) >= 0.045
    };
    let sizes = [2160, 1440, 1080, 900, 720, 540, 480, 360];
    let low = fps.min(30);
    let choices = sizes.iter().filter(|&&h| h <= height).flat_map(|&h| {
        // Smooth motion matters more than the last bit of sharpness.
        if h >= 720 {
            vec![(h, fps)]
        } else {
            vec![(h, fps), (h, low)]
        }
    });
    let (h, f) = choices
        .into_iter()
        .find(|&(h, f)| good(h, f))
        .unwrap_or((height.min(360), low));
    (h, f, rate.min(60e6) as u32)
}

fn sound_rate(limit: Limit, length: Time) -> u32 {
    match limit {
        Limit::Size(bytes)
            if bytes as f64 * 8. / (length as f64 / SECOND as f64).max(0.1) < 1.6e6 =>
        {
            96_000
        }
        _ => SOUND,
    }
}

/// Bits per second that keep everything that is visible in the footage of a project.
pub fn original_rate(project: &Project, (width, height): (u32, u32), fps: u32) -> u32 {
    let items = project.tracks.iter().flat_map(|t| &t.items);
    let rates = items.filter_map(|item| match &item.content {
        Content::Video(v) if v.full > 0 => {
            let bytes = std::fs::metadata(&v.file).map_or(0, |m| m.len());
            // A larger picture than the footage needs more, a smaller one less.
            let larger = f64::from(width) * f64::from(height)
                / (f64::from(v.size.0) * f64::from(v.size.1)).max(1.);
            Some(bytes as f64 * 8. * SECOND as f64 / v.full as f64 * larger.max(0.25))
        }
        _ => None,
    });
    // Encoding a second time costs a little every time, unless there is plenty of room.
    let footage = rates.fold(0f64, f64::max) * 1.8;
    let pixels = f64::from(width) * f64::from(height) * f64::from(fps);
    footage.max(pixels * 0.2).clamp(8e6, 160e6) as u32
}

/// Makes the file. `progress` gets numbers from 0 to 1 and returns whether to go on.
pub fn export(
    gpu: &Gpu,
    project: &Project,
    settings: &ExportSettings,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<ExportReport> {
    let started = Instant::now();
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let (from, to) = settings.range.unwrap_or((0, project.length()));
    let length = (to - from).max(project.frame());
    let half = settings.file.with_extension("part.mp4");
    if settings.limit == Limit::Original && settings.range.is_none() {
        let copied = copy(gpu, project, &half, &mut progress);
        if !matches!(copied, Ok(true)) {
            let _ = std::fs::remove_file(&half);
        }
        if copied? {
            let bytes = std::fs::metadata(&half).map_or(0, |m| m.len());
            std::fs::rename(&half, &settings.file)
                .map_err(|_| Error::Unsupported("writing to that folder"))?;
            progress(1.);
            return Ok(ExportReport {
                bytes,
                length,
                took: started.elapsed(),
            });
        }
    }
    let mut rate = match settings.limit {
        Limit::Original => original_rate(project, settings.size, settings.fps),
        Limit::Bitrate(rate) => rate,
        Limit::Size(bytes) => {
            let sound = f64::from(sound_rate(settings.limit, length));
            let seconds = length as f64 / SECOND as f64;
            ((bytes as f64 * 8. * 0.95 - 60_000.) / seconds - sound).clamp(80_000., 80e6) as u32
        }
    };
    for attempt in 0..5 {
        let done = write(
            gpu,
            project,
            settings,
            &half,
            (from, length),
            rate,
            &mut progress,
        );
        let finished = match done {
            Ok(finished) => finished,
            Err(error) => {
                let _ = std::fs::remove_file(&half);
                return Err(error);
            }
        };
        if !finished {
            let _ = std::fs::remove_file(&half);
            return Err(Error::Unsupported("a cancelled export"));
        }
        let bytes = std::fs::metadata(&half).map_or(0, |m| m.len());
        if let Limit::Size(limit) = settings.limit
            && bytes > limit
            && attempt < 4
        {
            // The encoder took more than it was told. Tell it less.
            rate = (f64::from(rate) * (limit as f64 / bytes as f64) * 0.93) as u32;
            continue;
        }
        std::fs::rename(&half, &settings.file)
            .map_err(|_| Error::Unsupported("writing to that folder"))?;
        return Ok(ExportReport {
            bytes,
            length,
            took: started.elapsed(),
        });
    }
    let _ = std::fs::remove_file(&half);
    Err(Error::Unsupported("a file this small"))
}

fn media_type(major: &GUID, sub: &GUID) -> Result<IMFMediaType> {
    unsafe {
        let made = MFCreateMediaType()?;
        made.SetGUID(&MF_MT_MAJOR_TYPE, major)?;
        made.SetGUID(&MF_MT_SUBTYPE, sub)?;
        Ok(made)
    }
}

fn pair(a: u32, b: u32) -> u64 {
    u64::from(a) << 32 | u64::from(b)
}

/// Opens the file and describes what goes into it. The video chip is tried first.
fn open(
    gpu: &Gpu,
    settings: &ExportSettings,
    file: &Path,
    rate: u32,
    sound: u32,
    chip: bool,
) -> Result<(IMFSinkWriter, u32, u32)> {
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 6)?;
        let attributes: IMFAttributes = attributes.ok_or(MISSING)?;
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager: IMFDXGIDeviceManager = manager.ok_or(MISSING)?;
        manager.ResetDevice(&gpu.device, token)?;
        attributes.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?;
        attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, u32::from(chip))?;
        attributes.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 0)?;
        attributes.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(file), None, &attributes)?;

        let (width, height) = settings.size;
        let coded = media_type(
            &MFMediaType_Video,
            if settings.hevc {
                &MFVideoFormat_HEVC
            } else {
                &MFVideoFormat_H264
            },
        )?;
        coded.SetUINT32(&MF_MT_AVG_BITRATE, rate)?;
        coded.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        if !settings.hevc {
            coded.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        }
        let raw = media_type(&MFMediaType_Video, &MFVideoFormat_NV12)?;
        raw.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        for kind in [&coded, &raw] {
            kind.SetUINT64(&MF_MT_FRAME_SIZE, pair(width, height))?;
            kind.SetUINT64(&MF_MT_FRAME_RATE, pair(settings.fps, 1))?;
            kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
            kind.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
            kind.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
            kind.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            kind.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        }
        let video = writer.AddStream(&coded)?;
        writer.SetInputMediaType(video, &raw, None)?;
        let mut codec = std::ptr::null_mut();
        if writer
            .GetServiceForStream(video, &GUID::zeroed(), &ICodecAPI::IID, &mut codec)
            .is_ok()
        {
            // Wishes. Encoders that do not know one of them go on without it.
            let codec = ICodecAPI::from_raw(codec);
            let peak = (f64::from(rate) * 1.35) as u32;
            let set = |key: &GUID, value: u32| {
                let _ = codec.SetValue(key, &VARIANT::from(value));
            };
            set(
                &CODECAPI_AVEncCommonRateControlMode,
                eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32,
            );
            set(&CODECAPI_AVEncCommonMeanBitRate, rate);
            set(&CODECAPI_AVEncCommonMaxBitRate, peak);
            set(&CODECAPI_AVEncMPVGOPSize, settings.fps * 2);
            set(&CODECAPI_AVEncCommonQualityVsSpeed, 70);
            let _ = codec.SetValue(
                &CODECAPI_AVEncH264CABACEnable,
                &VARIANT::from(VARIANT_BOOL::from(true).as_bool()),
            );
        }

        let coded = media_type(&MFMediaType_Audio, &MFAudioFormat_AAC)?;
        let raw = media_type(&MFMediaType_Audio, &MFAudioFormat_PCM)?;
        coded.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, sound / 8)?;
        for kind in [&coded, &raw] {
            kind.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
            kind.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            kind.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        }
        raw.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        raw.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4)?;
        let audio = writer.AddStream(&coded)?;
        writer.SetInputMediaType(audio, &raw, None)?;
        writer.BeginWriting()?;
        Ok((writer, video, audio))
    }
}

/// Writes the whole file once. Returns `false` when it was cancelled.
fn write(
    gpu: &Gpu,
    project: &Project,
    settings: &ExportSettings,
    file: &Path,
    (from, length): (Time, Time),
    rate: u32,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<bool> {
    let sound = sound_rate(settings.limit, length);
    let (writer, video, audio) = open(gpu, settings, file, rate, sound, true)
        .or_else(|_| open(gpu, settings, file, rate, sound, false))?;
    let (width, height) = settings.size;
    let mut renderer = Renderer::new(gpu, settings.size)?;
    let canvas = Canvas::new(gpu, settings.size, false)?;
    let mut converter = Converter::new(gpu, Method::Pixel, settings.size, settings.size)?;
    let mut mixer = Mixer::default();
    let fps = i64::from(settings.fps.max(1));
    let count = ((length * fps + SECOND / 2) / SECOND).max(1);
    let total = length * i64::from(RATE) / SECOND;
    let mut mixed = 0i64;
    // Windows' own time unit is 100 nanoseconds.
    let ticks = |n: i64, per_second: i64| n * 10_000_000 / per_second;
    for frame in 0..count {
        let time = from + frame * SECOND / fps;
        renderer.draw(project, time, &canvas.target, settings.size)?;
        // The encoder may keep a picture for a while, so each gets a texture of its own.
        let picture = converter.create_output(width, height)?;
        converter.convert(&canvas.texture, settings.size, &picture)?;
        unsafe {
            let buffer = MFCreateDXGISurfaceBuffer(
                &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D::IID,
                &picture.texture,
                0,
                false,
            )?;
            buffer.SetCurrentLength(buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(ticks(frame, fps))?;
            sample.SetSampleDuration(ticks(frame + 1, fps) - ticks(frame, fps))?;
            writer.WriteSample(video, &sample)?;
        }
        // Sound stays a little ahead of the picture.
        let until = ((frame + 1) * i64::from(RATE) / fps + 4800).min(total);
        while mixed < until {
            let frames = (until - mixed).min(4800);
            let mut samples = vec![0.; frames as usize * 2];
            mixer.mix(
                project,
                from * i64::from(RATE) / SECOND + mixed,
                &mut samples,
            );
            let bytes: Vec<u8> = samples
                .iter()
                .flat_map(|s| ((s.clamp(-1., 1.) * 32767.) as i16).to_le_bytes())
                .collect();
            unsafe {
                let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
                let mut data = std::ptr::null_mut();
                buffer.Lock(&mut data, None, None)?;
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
                buffer.Unlock()?;
                buffer.SetCurrentLength(bytes.len() as u32)?;
                let sample = MFCreateSample()?;
                sample.AddBuffer(&buffer)?;
                sample.SetSampleTime(ticks(mixed, i64::from(RATE)))?;
                sample.SetSampleDuration(ticks(frames, i64::from(RATE)))?;
                writer.WriteSample(audio, &sample)?;
            }
            mixed += frames;
        }
        if frame % 6 == 0 && !progress(frame as f32 / count as f32) {
            return Ok(false);
        }
    }
    unsafe { writer.Finalize()? };
    drop(writer);
    // So that players and Discord can start before they have the whole file. Windows can do this
    // as well, but the files it makes that way are damaged.
    mp4::index_first(file).map_err(|_| Error::Unsupported("writing to that folder"))?;
    Ok(progress(1.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_a_picture_that_fits() {
        let mega = 1 << 20;
        assert_eq!(fitting(500 * mega, 30 * SECOND, 1080, 60).0, 1080);
        let (height, fps, rate) = fitting(10 * mega, 30 * SECOND, 1080, 60);
        assert!((480..=720).contains(&height) && fps >= 30, "{height}p{fps}");
        assert!(u64::from(rate) * 30 / 8 < 10 * mega);
        let long = fitting(10 * mega, 300 * SECOND, 1080, 60);
        assert_eq!((long.0, long.1), (360, 30));
        assert!(
            fitting(100 * mega, 20 * SECOND, 720, 60).0 <= 720,
            "never larger than the source"
        );
    }
}
