use gpu::{Error, Gpu, Result};
use std::path::Path;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Interface};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

/// Opens a file for reading. With a GPU, video is decoded into its memory.
pub(crate) fn open_reader(path: &Path, gpu: Option<&Gpu>) -> Result<IMFSourceReader> {
    const MISSING: Error = Error::Unsupported("Windows media features");
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 2)?;
        let attributes: IMFAttributes = attributes.ok_or(MISSING)?;
        if let Some(gpu) = gpu {
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager: IMFDXGIDeviceManager = manager.ok_or(MISSING)?;
            manager.ResetDevice(&gpu.device, token)?;
            attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
            attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        }
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), &attributes)?;
        reader.SetStreamSelection(ALL, false)?;
        Ok(reader)
    }
}

/// Continues reading at `time`, or at the last keyframe before it for video.
pub(crate) fn seek_reader(reader: &IMFSourceReader, time: i64) -> Result<()> {
    let position = PROPVARIANT::from(time.max(0));
    unsafe { reader.SetCurrentPosition(&GUID::zeroed(), &position)? };
    Ok(())
}

/// Reads one sample, or `None` at the end.
pub(crate) fn read_sample(
    reader: &IMFSourceReader,
    stream: u32,
) -> Result<Option<(i64, IMFSample)>> {
    loop {
        let (mut flags, mut time, mut sample) = (0, 0, None);
        let (flags_out, time_out, sample_out) = (
            Some(&raw mut flags),
            Some(&raw mut time),
            Some(&raw mut sample),
        );
        unsafe { reader.ReadSample(stream, 0, None, flags_out, time_out, sample_out)? };
        if let Some(sample) = sample {
            return Ok(Some((time, sample)));
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(None);
        }
    }
}

/// Decodes a file's video on the GPU, one picture at a time.
pub struct VideoReader {
    reader: IMFSourceReader,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
}

/// A decoded picture. The decoder reuses the texture as soon as this is dropped.
pub struct Decoded {
    pub texture: ID3D11Texture2D,
    pub slice: u32,
    /// When to show it, from the start of the file.
    pub time: i64,
    _sample: IMFSample,
}

impl VideoReader {
    pub fn open(gpu: &Gpu, path: &Path) -> Result<Self> {
        let reader = open_reader(path, Some(gpu))?;
        unsafe {
            reader.SetStreamSelection(VIDEO, true)?;
            let wanted = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            reader.SetCurrentMediaType(VIDEO, None, &wanted)?;
            let actual = reader.GetCurrentMediaType(VIDEO)?;
            let size = actual.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let rate = actual
                .GetUINT64(&MF_MT_FRAME_RATE)
                .unwrap_or((60 << 32) | 1);
            Ok(Self {
                reader,
                width: (size >> 32) as u32,
                height: size as u32,
                fps: (rate >> 32) as f64 / f64::from((rate as u32).max(1)),
            })
        }
    }

    /// The next picture, or `None` at the end of the file.
    pub fn read(&mut self) -> Result<Option<Decoded>> {
        let Some((time, sample)) = read_sample(&self.reader, VIDEO)? else {
            return Ok(None);
        };
        unsafe {
            let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
            let mut texture = std::ptr::null_mut();
            buffer.GetResource(&ID3D11Texture2D::IID, &mut texture)?;
            let texture = ID3D11Texture2D::from_raw(texture);
            let slice = buffer.GetSubresourceIndex()?;
            Ok(Some(Decoded {
                texture,
                slice,
                time,
                _sample: sample,
            }))
        }
    }

    /// Continues at the last keyframe before `time`.
    pub fn seek(&mut self, time: i64) -> Result<()> {
        seek_reader(&self.reader, time)
    }
}
