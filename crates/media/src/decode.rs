use gpu::{Error, Gpu, Result};
use std::path::Path;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{HSTRING, Interface};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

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
    /// When to show it, in 100 ns units from the start of the file.
    pub time: i64,
    _sample: IMFSample,
}

impl VideoReader {
    pub fn open(gpu: &Gpu, path: &Path) -> Result<Self> {
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager: IMFDXGIDeviceManager =
                manager.ok_or(Error::Unsupported("video decoding"))?;
            manager.ResetDevice(&gpu.device, token)?;

            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 2)?;
            let attributes: IMFAttributes =
                attributes.ok_or(Error::Unsupported("video decoding"))?;
            attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
            attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), &attributes)?;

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
        loop {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            unsafe {
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
            let Some(sample) = sample else { continue };
            let sample: IMFSample = sample;
            unsafe {
                let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
                let mut texture = std::ptr::null_mut();
                buffer.GetResource(&ID3D11Texture2D::IID, &mut texture)?;
                let texture = ID3D11Texture2D::from_raw(texture);
                let slice = buffer.GetSubresourceIndex()?;
                return Ok(Some(Decoded {
                    texture,
                    slice,
                    time,
                    _sample: sample,
                }));
            }
        }
    }
}
