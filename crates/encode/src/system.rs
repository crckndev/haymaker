//! Encoders that Windows knows: the video chips of AMD, Intel and NVIDIA, and its own one that
//! runs on the processor.

use crate::{Encoder, Packet, Settings, Sink};
use gpu::{Error, Gpu, Nv12Texture, Result};
use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, Interface};

const NONE: Error = Error::Unsupported("a video encoder in Windows");

pub struct System {
    transform: IMFTransform,
    /// Hardware tells when it wants something. The one on the processor is simply asked.
    events: Option<IMFMediaEventGenerator>,
    gpu: Gpu,
    pictures: Vec<Nv12Texture>,
    /// For the encoder on the processor, which cannot reach the graphics card's memory.
    staging: Option<ID3D11Texture2D>,
    /// Pictures that the encoder is still reading, oldest first.
    busy: VecDeque<usize>,
    /// Frames that were handed in and have not come out yet.
    frames: VecDeque<u64>,
    /// How many more pictures it has asked for.
    wanted: u32,
    latest: Option<usize>,
    /// Parameter sets, for encoders that do not repeat them with every picture that stands alone.
    headers: Vec<u8>,
    sink: Sink,
    size: (u32, u32),
    fps: u32,
    name: String,
    skipped: u64,
}

fn pair(a: u32, b: u32) -> u64 {
    u64::from(a) << 32 | u64::from(b)
}

fn describe(sub: &GUID, settings: &Settings) -> Result<IMFMediaType> {
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, sub)?;
        kind.SetUINT64(&MF_MT_FRAME_SIZE, pair(settings.width, settings.height))?;
        kind.SetUINT64(&MF_MT_FRAME_RATE, pair(settings.fps, 1))?;
        kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        kind.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        kind.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        kind.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        kind.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(kind)
    }
}

/// Encoders of one sort, best first, with their names.
fn find(chip: bool) -> Result<Vec<(IMFActivate, String)>> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let sort = if chip {
        MFT_ENUM_FLAG_HARDWARE
    } else {
        MFT_ENUM_FLAG_SYNCMFT
    };
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        let (mut list, mut count) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            sort | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            &mut list,
            &mut count,
        )?;
        let mut found = Vec::new();
        for index in 0..count as usize {
            if let Some(one) = (*list.add(index)).take() {
                let mut text = [0u16; 128];
                let mut length = 0;
                let _ = one.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut text, Some(&mut length));
                found.push((one, String::from_utf16_lossy(&text[..length as usize])));
            }
        }
        CoTaskMemFree(Some(list.cast()));
        Ok(found)
    }
}

impl System {
    /// `chip` picks a video chip, otherwise the processor does the work.
    pub fn new(
        gpu: &Gpu,
        settings: &Settings,
        pictures: Vec<Nv12Texture>,
        sink: Sink,
        chip: bool,
    ) -> Result<Self> {
        let mut problem = NONE;
        // With several graphics cards, only the encoder of the right one can read its pictures.
        for (activate, name) in find(chip)? {
            match Self::start(&activate, gpu, settings, chip) {
                Ok((transform, events, staging)) => {
                    return Ok(Self {
                        transform,
                        events,
                        gpu: gpu.clone(),
                        pictures,
                        staging,
                        busy: VecDeque::new(),
                        frames: VecDeque::new(),
                        wanted: 0,
                        latest: None,
                        headers: Vec::new(),
                        sink,
                        size: (settings.width, settings.height),
                        fps: settings.fps,
                        name: if name.is_empty() {
                            "Windows".into()
                        } else {
                            name
                        },
                        skipped: 0,
                    });
                }
                Err(error) => problem = error,
            }
        }
        Err(problem)
    }

    #[allow(clippy::type_complexity)]
    fn start(
        activate: &IMFActivate,
        gpu: &Gpu,
        settings: &Settings,
        chip: bool,
    ) -> Result<(
        IMFTransform,
        Option<IMFMediaEventGenerator>,
        Option<ID3D11Texture2D>,
    )> {
        unsafe {
            let transform: IMFTransform = activate.ActivateObject()?;
            let mut events = None;
            if chip {
                let wishes = transform.GetAttributes()?;
                wishes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                let _ = wishes.SetUINT32(&MF_LOW_LATENCY, 1);
                let (mut token, mut manager) = (0, None);
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                let manager: IMFDXGIDeviceManager = manager.ok_or(NONE)?;
                manager.ResetDevice(&gpu.device, token)?;
                transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
                events = Some(transform.cast()?);
            }
            let codec: Option<ICodecAPI> = transform.cast().ok();
            let set = |key: &GUID, value: u32| {
                if let Some(codec) = &codec {
                    let _ = codec.SetValue(key, &VARIANT::from(value));
                }
            };
            set(
                &CODECAPI_AVEncCommonRateControlMode,
                eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32,
            );
            set(&CODECAPI_AVEncCommonMeanBitRate, settings.bitrate);
            set(&CODECAPI_AVEncCommonMaxBitRate, settings.max_bitrate);
            // A picture that stands alone every second, and none that need a later one.
            set(&CODECAPI_AVEncMPVGOPSize, settings.fps);
            set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0);
            set(
                &CODECAPI_AVEncCommonQualityVsSpeed,
                if chip { 33 } else { 0 },
            );
            if let Some(codec) = &codec {
                let _ = codec.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
            }
            let output = describe(&MFVideoFormat_H264, settings)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, settings.bitrate)?;
            output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            transform.SetOutputType(0, &output, 0)?;
            transform.SetInputType(0, &describe(&MFVideoFormat_NV12, settings)?, 0)?;
            let staging = if chip {
                None
            } else {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: settings.width,
                    Height: settings.height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12,
                    SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..Default::default()
                };
                let mut made = None;
                gpu.device.CreateTexture2D(&desc, None, Some(&mut made))?;
                made
            };
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok((transform, events, staging))
        }
    }

    /// Hears what the encoder has to say, and takes finished pictures.
    fn listen(&mut self, wait: bool) -> Result<()> {
        let Some(events) = self.events.clone() else {
            return Ok(());
        };
        let flags = if wait {
            MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0)
        } else {
            MF_EVENT_FLAG_NO_WAIT
        };
        loop {
            let event = match unsafe { events.GetEvent(flags) } {
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                other => other?,
            };
            let kind = MF_EVENT_TYPE(unsafe { event.GetType()? } as i32);
            unsafe { event.GetStatus()? }.ok()?;
            if kind == METransformNeedInput {
                self.wanted += 1;
            } else if kind == METransformHaveOutput {
                self.take()?;
            } else if kind == METransformDrainComplete {
                return Ok(());
            }
            if wait && kind == METransformNeedInput && self.frames.is_empty() {
                return Ok(());
            }
        }
    }

    /// Takes one finished picture. `false` when there is none.
    fn take(&mut self) -> Result<bool> {
        unsafe {
            let info = self.transform.GetOutputStreamInfo(0)?;
            let own = info.dwFlags
                & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0)
                    as u32
                != 0;
            let sample = if own {
                None
            } else {
                let sample = MFCreateSample()?;
                sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1 << 20))?)?;
                Some(sample)
            };
            let mut wanted = [MFT_OUTPUT_DATA_BUFFER {
                pSample: ManuallyDrop::new(sample),
                ..Default::default()
            }];
            let mut status = 0;
            let result = self.transform.ProcessOutput(0, &mut wanted, &mut status);
            let [mut wanted] = wanted;
            let sample = ManuallyDrop::take(&mut wanted.pSample);
            ManuallyDrop::drop(&mut wanted.pEvents);
            match result {
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(false),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let kind = self.transform.GetOutputAvailableType(0, 0)?;
                    self.transform.SetOutputType(0, &kind, 0)?;
                    return Ok(true);
                }
                other => other?,
            }
            let sample = sample.ok_or(NONE)?;
            let keyframe = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut data, mut length) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut data, None, Some(&mut length))?;
            let bytes = std::slice::from_raw_parts(data, length as usize);
            let frame = self.frames.pop_front().unwrap_or(0);
            // Whoever starts playing here needs the parameter sets first.
            if keyframe && !has_settings(bytes) {
                if self.headers.is_empty() {
                    self.headers = self.settings_blob();
                }
                let mut whole = self.headers.clone();
                whole.extend_from_slice(bytes);
                (self.sink)(Packet {
                    data: &whole,
                    frame,
                    keyframe,
                });
            } else {
                (self.sink)(Packet {
                    data: bytes,
                    frame,
                    keyframe,
                });
            }
            buffer.Unlock()?;
            self.busy.pop_front();
            Ok(true)
        }
    }

    fn settings_blob(&self) -> Vec<u8> {
        unsafe {
            let Ok(kind) = self.transform.GetOutputCurrentType(0) else {
                return Vec::new();
            };
            let size = kind.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).unwrap_or(0);
            let mut blob = vec![0; size as usize];
            let _ = kind.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut blob, None);
            blob
        }
    }

    /// Copies a picture out of the graphics card's memory.
    fn bring_back(
        &self,
        picture: &Nv12Texture,
        staging: &ID3D11Texture2D,
    ) -> Result<IMFMediaBuffer> {
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        unsafe {
            let context = &self.gpu.context;
            context.CopyResource(staging, &picture.texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let bytes = width * height * 3 / 2;
            let buffer = MFCreateMemoryBuffer(bytes as u32)?;
            let mut out = std::ptr::null_mut();
            buffer.Lock(&mut out, None, None)?;
            let from = map.pData.cast::<u8>();
            // Brightness first, then the colors at half the height, in lines of equal length.
            for line in 0..height * 3 / 2 {
                std::ptr::copy_nonoverlapping(
                    from.add(line * map.RowPitch as usize),
                    out.add(line * width),
                    width,
                );
            }
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes as u32)?;
            context.Unmap(staging, 0);
            Ok(buffer)
        }
    }

    fn encode(&mut self, index: usize, frame: u64) -> Result<bool> {
        self.listen(false)?;
        if self.events.is_some() {
            // It asks for the next picture on a thread of its own, sometimes a moment late. Of two
            // pictures in a row, the second may have to wait until the first is finished.
            for _ in 0..(600 / self.fps).clamp(4, 10) {
                if self.wanted > 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
                self.listen(false)?;
            }
            if self.wanted == 0 {
                self.skipped += 1;
                return Ok(false);
            }
            self.wanted -= 1;
        }
        unsafe {
            let picture = &self.pictures[index];
            let buffer = match &self.staging {
                Some(staging) => self.bring_back(picture, staging)?,
                None => {
                    let buffer = MFCreateDXGISurfaceBuffer(
                        &ID3D11Texture2D::IID,
                        &picture.texture,
                        0,
                        false,
                    )?;
                    buffer.SetCurrentLength(self.size.0 * self.size.1 * 3 / 2)?;
                    buffer
                }
            };
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            let time = |frame: u64| (frame as i128 * 10_000_000 / i128::from(self.fps)) as i64;
            sample.SetSampleTime(time(frame))?;
            sample.SetSampleDuration(time(frame + 1) - time(frame))?;
            self.frames.push_back(frame);
            self.busy.push_back(index);
            self.transform.ProcessInput(0, &sample, 0)?;
        }
        if self.events.is_none() {
            while self.take()? {}
        }
        Ok(true)
    }
}

/// Whether a picture brings its parameter sets along.
fn has_settings(data: &[u8]) -> bool {
    data.windows(4)
        .take(64)
        .any(|w| w[..3] == [0, 0, 1] && w[3] & 31 == 7)
}

impl Encoder for System {
    fn acquire(&mut self, beside: Option<usize>) -> Result<Option<usize>> {
        self.listen(false)?;
        let taken = [self.latest, beside];
        let free = |n: &usize| !self.busy.contains(n) && !taken.contains(&Some(*n));
        Ok((0..self.pictures.len()).find(free))
    }

    fn picture(&self, index: usize) -> &Nv12Texture {
        &self.pictures[index]
    }

    fn submit(&mut self, index: usize, frame: u64) -> Result<()> {
        if self.encode(index, frame)? {
            self.latest = Some(index);
        }
        Ok(())
    }

    fn repeat(&mut self, frame: u64) -> Result<()> {
        if let Some(index) = self.latest {
            self.encode(index, frame)?;
        }
        Ok(())
    }

    fn skip(&mut self) {
        self.skipped += 1;
    }

    fn skipped(&self) -> u64 {
        self.skipped
    }

    fn finish(&mut self) -> Result<()> {
        unsafe {
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
            self.transform
                .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
        }
        if self.events.is_some() {
            self.listen(true)
        } else {
            while self.take()? {}
            Ok(())
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

impl Drop for System {
    fn drop(&mut self) {
        let _ = unsafe {
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0)
        };
        if let Ok(ending) = self.transform.cast::<IMFShutdown>() {
            let _ = unsafe { ending.Shutdown() };
        }
    }
}
