//! Direct use of NVIDIA's encoder chip.
//!
//! Everything that would make the encoder borrow the GPU's compute cores is switched off:
//! look-ahead, adaptive quantization, multi-pass rate control, weighted prediction and RGB
//! input. Quality comes from bitrate instead, which costs disk space rather than frame rate.

mod sys;

use crate::{Encoder, Packet, Settings};
use gpu::{Error, Gpu, Nv12Texture, Result};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::zeroed;
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, s, w};

/// Pictures in flight. NVIDIA asks for at least four, and more only cost memory: also with a
/// busy GPU, none had to be left out. At higher rates, there is less time for each.
pub fn pictures(fps: u32) -> usize {
    if fps > 60 { 5 } else { 4 }
}

/// Finished pictures waiting to be read. The driver sets aside several megabytes for each.
fn outputs(fps: u32) -> usize {
    if fps > 60 { 4 } else { 3 }
}

/// An encoder that takes this long has failed.
const STUCK: Duration = Duration::from_secs(1);

macro_rules! call {
    ($session:expr, $name:ident ( $($arg:expr),* )) => {{
        let function = $session.api.$name.ok_or(Error::Unsupported(stringify!($name)))?;
        match unsafe { function($session.handle, $($arg),*) } {
            0 => Ok(()),
            status => Err(Error::Driver { call: stringify!($name), status }),
        }
    }};
}

struct Session {
    api: sys::FunctionList,
    handle: *mut c_void,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(destroy) = self.api.destroy_encoder {
            unsafe { destroy(self.handle) };
        }
    }
}

struct Input {
    picture: Nv12Texture,
    registered: *mut c_void,
    mapped: *mut c_void,
    /// Encodes that still read this picture.
    uses: u32,
}

struct Output {
    bitstream: *mut c_void,
    event: HANDLE,
    busy: bool,
}

/// A picture the encoder is working on.
struct Job {
    output: usize,
    input: usize,
    frame: u64,
    submitted: Instant,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub encoded: u64,
    pub repeated: u64,
    /// Ticks skipped because the encoder had no room.
    pub skipped: u64,
    pub slowest: Duration,
    total: Duration,
}

impl Stats {
    pub fn average(&self) -> Duration {
        self.total / (self.encoded + self.repeated).max(1) as u32
    }
}

/// Everything happens on the caller's thread. Finished pictures are picked up on the next
/// tick, which saves waking a second thread for every frame.
pub struct Nvenc<S: FnMut(Packet)> {
    session: Session,
    inputs: Vec<Input>,
    outputs: Vec<Output>,
    /// In the order they were submitted, which is also the order they finish.
    jobs: VecDeque<Job>,
    latest: Option<usize>,
    sink: S,
    pub stats: Stats,
}

impl<S: FnMut(Packet)> Nvenc<S> {
    /// Starts a session. `pictures` become the encoder's input pool, and `sink` receives
    /// every finished picture. The sink runs between frames, so it has to be quick.
    pub fn new(
        gpu: &Gpu,
        settings: &Settings,
        preset: u8,
        pictures: Vec<Nv12Texture>,
        sink: S,
    ) -> Result<Self> {
        let session = open(gpu)?;
        check_limits(&session, settings)?;
        initialize(&session, settings, preset)?;
        let mut encoder = Self {
            session,
            inputs: Vec::new(),
            outputs: Vec::new(),
            jobs: VecDeque::with_capacity(outputs(settings.fps)),
            latest: None,
            sink,
            stats: Stats::default(),
        };
        for picture in pictures {
            let mut params: sys::RegisterResource = unsafe { zeroed() };
            params.version = sys::REGISTER_RESOURCE_VER;
            params.resourceType = sys::RESOURCE_TYPE_DIRECTX;
            params.width = picture.width;
            params.height = picture.height;
            params.resourceToRegister = picture.texture.as_raw();
            params.bufferFormat = sys::FORMAT_NV12;
            params.bufferUsage = sys::BUFFER_USAGE_INPUT_IMAGE;
            call!(encoder.session, register_resource(&mut params))?;
            let registered = params.registeredResource;
            encoder.inputs.push(Input {
                picture,
                registered,
                mapped: null_mut(),
                uses: 0,
            });
        }
        for _ in 0..outputs(settings.fps) {
            let mut params: sys::CreateBitstreamBuffer = unsafe { zeroed() };
            params.version = sys::CREATE_BITSTREAM_BUFFER_VER;
            call!(encoder.session, create_bitstream_buffer(&mut params))?;
            let event = unsafe { CreateEventW(None, false, false, None)? };
            encoder.outputs.push(Output {
                bitstream: params.bitstreamBuffer,
                event,
                busy: false,
            });
            let mut params = event_params(event);
            call!(encoder.session, register_async_event(&mut params))?;
        }
        Ok(encoder)
    }

    /// Passes on finished pictures. Waits up to `patience` for each unfinished one.
    fn collect(&mut self, patience: u32) -> Result<()> {
        while let Some(job) = self.jobs.front() {
            let output = &mut self.outputs[job.output];
            if unsafe { WaitForSingleObject(output.event, patience) } != WAIT_OBJECT_0 {
                if job.submitted.elapsed() > STUCK {
                    return Err(Error::Unsupported("the encoder stopped answering"));
                }
                break;
            }
            let mut lock: sys::LockBitstream = unsafe { zeroed() };
            lock.version = sys::LOCK_BITSTREAM_VER;
            lock.outputBitstream = output.bitstream;
            call!(self.session, lock_bitstream(&mut lock))?;
            let size = lock.bitstreamSizeInBytes as usize;
            let data =
                unsafe { std::slice::from_raw_parts(lock.bitstreamBufferPtr.cast::<u8>(), size) };
            let keyframe = lock.pictureType == sys::PIC_TYPE_IDR;
            (self.sink)(Packet {
                data,
                frame: job.frame,
                keyframe,
            });
            call!(self.session, unlock_bitstream(output.bitstream))?;
            output.busy = false;
            self.inputs[job.input].uses -= 1;
            let took = job.submitted.elapsed();
            self.stats.total += took;
            self.stats.slowest = self.stats.slowest.max(took);
            self.jobs.pop_front();
        }
        Ok(())
    }

    /// Finds a picture that is free to draw into, or `None` when the encoder is behind.
    pub fn acquire(&mut self, beside: Option<usize>) -> Result<Option<usize>> {
        self.collect(0)?;
        if self.outputs.iter().all(|output| output.busy) {
            return Ok(None);
        }
        let taken = [self.latest, beside];
        let free = |i: &usize| self.inputs[*i].uses == 0 && !taken.contains(&Some(*i));
        let Some(index) = (0..self.inputs.len()).find(free) else {
            return Ok(None);
        };
        self.unmap(index)?;
        Ok(Some(index))
    }

    pub fn picture(&self, index: usize) -> &Nv12Texture {
        &self.inputs[index].picture
    }

    /// Encodes a freshly drawn picture.
    pub fn submit(&mut self, index: usize, frame: u64) -> Result<()> {
        let mut params: sys::MapInputResource = unsafe { zeroed() };
        params.version = sys::MAP_INPUT_RESOURCE_VER;
        params.registeredResource = self.inputs[index].registered;
        call!(self.session, map_input_resource(&mut params))?;
        self.inputs[index].mapped = params.mappedResource;
        self.latest = Some(index);
        if self.encode(index, frame)? {
            self.stats.encoded += 1;
        }
        Ok(())
    }

    /// Encodes the previous picture again. Only the encoder chip does any work.
    pub fn repeat(&mut self, frame: u64) -> Result<()> {
        self.collect(0)?;
        if let Some(index) = self.latest
            && self.encode(index, frame)?
        {
            self.stats.repeated += 1;
        }
        Ok(())
    }

    /// Records that a tick produced nothing because the encoder was full.
    pub fn skip(&mut self) {
        self.stats.skipped += 1;
    }

    fn encode(&mut self, input: usize, frame: u64) -> Result<bool> {
        let Some(index) = self.outputs.iter().position(|o| !o.busy) else {
            self.stats.skipped += 1;
            return Ok(false);
        };
        let output = &self.outputs[index];
        let picture = &self.inputs[input].picture;
        let mut params: sys::PicParams = unsafe { zeroed() };
        params.version = sys::PIC_PARAMS_VER;
        params.inputWidth = picture.width;
        params.inputHeight = picture.height;
        params.inputPitch = picture.width;
        params.frameIdx = frame as u32;
        params.inputTimeStamp = frame;
        params.inputBuffer = self.inputs[input].mapped;
        params.outputBitstream = output.bitstream;
        params.completionEvent = output.event.0;
        params.bufferFmt = sys::FORMAT_NV12;
        params.pictureStruct = sys::PIC_STRUCT_FRAME;
        call!(self.session, encode_picture(&mut params))?;

        self.jobs.push_back(Job {
            output: index,
            input,
            frame,
            submitted: Instant::now(),
        });
        self.outputs[index].busy = true;
        self.inputs[input].uses += 1;
        Ok(true)
    }

    fn unmap(&mut self, index: usize) -> Result<()> {
        let mapped = std::mem::replace(&mut self.inputs[index].mapped, null_mut());
        if !mapped.is_null() {
            call!(self.session, unmap_input_resource(mapped))?;
        }
        Ok(())
    }

    /// Waits for everything in flight and returns the totals.
    pub fn finish(mut self) -> Result<Stats> {
        while !self.jobs.is_empty() {
            self.collect(100)?;
        }
        Ok(self.stats.clone())
    }
}

impl<S: FnMut(Packet)> Encoder for Nvenc<S> {
    fn acquire(&mut self, beside: Option<usize>) -> Result<Option<usize>> {
        self.acquire(beside)
    }

    fn picture(&self, index: usize) -> &Nv12Texture {
        self.picture(index)
    }

    fn submit(&mut self, index: usize, frame: u64) -> Result<()> {
        self.submit(index, frame)
    }

    fn repeat(&mut self, frame: u64) -> Result<()> {
        self.repeat(frame)
    }

    fn skip(&mut self) {
        self.skip();
    }

    fn skipped(&self) -> u64 {
        self.stats.skipped
    }

    fn finish(&mut self) -> Result<()> {
        while !self.jobs.is_empty() {
            self.collect(100)?;
        }
        Ok(())
    }

    fn name(&self) -> String {
        "NVIDIA NVENC".into()
    }
}

impl<S: FnMut(Packet)> Drop for Nvenc<S> {
    fn drop(&mut self) {
        // The driver must be done with every buffer before it is taken away.
        for job in &self.jobs {
            unsafe { WaitForSingleObject(self.outputs[job.output].event, 500) };
        }
        for index in 0..self.inputs.len() {
            let _ = self.unmap(index);
            if let Some(unregister) = self.session.api.unregister_resource {
                unsafe { unregister(self.session.handle, self.inputs[index].registered) };
            }
        }
        for output in &self.outputs {
            unsafe {
                if let Some(unregister) = self.session.api.unregister_async_event {
                    unregister(self.session.handle, &mut event_params(output.event));
                }
                if let Some(destroy) = self.session.api.destroy_bitstream_buffer {
                    destroy(self.session.handle, output.bitstream);
                }
                let _ = CloseHandle(output.event);
            }
        }
    }
}

fn event_params(event: HANDLE) -> sys::EventParams {
    let mut params: sys::EventParams = unsafe { zeroed() };
    params.version = sys::EVENT_PARAMS_VER;
    params.completionEvent = event.0;
    params
}

fn open(gpu: &Gpu) -> Result<Session> {
    const MISSING: Error = Error::Unsupported("NVIDIA encoder driver");
    let api = unsafe {
        let library = LoadLibraryExW(w!("nvEncodeAPI64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            .map_err(|_| MISSING)?;
        let max =
            GetProcAddress(library, s!("NvEncodeAPIGetMaxSupportedVersion")).ok_or(MISSING)?;
        let create = GetProcAddress(library, s!("NvEncodeAPICreateInstance")).ok_or(MISSING)?;
        let max: sys::GetMaxVersion = std::mem::transmute(max);
        let create: sys::CreateInstance = std::mem::transmute(create);
        let mut newest = 0;
        if max(&mut newest) != 0 || newest < sys::API_VERSION << 4 {
            return Err(Error::Unsupported(
                "NVIDIA driver is too old for this encoder",
            ));
        }
        let mut api: sys::FunctionList = zeroed();
        api.version = sys::FUNCTION_LIST_VER;
        match create(&mut api) {
            0 => api,
            status => {
                return Err(Error::Driver {
                    call: "NvEncodeAPICreateInstance",
                    status,
                });
            }
        }
    };
    let mut params: sys::OpenSessionParams = unsafe { zeroed() };
    params.version = sys::OPEN_SESSION_VER;
    params.deviceType = sys::DEVICE_TYPE_DIRECTX;
    params.device = gpu.device.as_raw();
    params.apiVersion = sys::API_VERSION;
    let mut handle = null_mut();
    let open = api.open_encode_session_ex.ok_or(MISSING)?;
    match unsafe { open(&mut params, &mut handle) } {
        0 => Ok(Session { api, handle }),
        status => Err(Error::Driver {
            call: "open_encode_session",
            status,
        }),
    }
}

fn check_limits(session: &Session, settings: &Settings) -> Result<()> {
    let cap = |which| -> Result<u32> {
        let mut params: sys::CapsParam = unsafe { zeroed() };
        params.version = sys::CAPS_PARAM_VER;
        params.capsToQuery = which;
        let mut value = 0;
        call!(
            session,
            get_encode_caps(sys::CODEC_H264, &mut params, &mut value)
        )?;
        Ok(value as u32)
    };
    if settings.width > cap(sys::CAPS_WIDTH_MAX)? || settings.height > cap(sys::CAPS_HEIGHT_MAX)? {
        return Err(Error::Unsupported(
            "video size too large for H.264 on this GPU",
        ));
    }
    if cap(sys::CAPS_ASYNC_ENCODE)? == 0 {
        return Err(Error::Unsupported("asynchronous encoding"));
    }
    Ok(())
}

fn initialize(session: &Session, settings: &Settings, preset: u8) -> Result<()> {
    let preset = sys::PRESETS[usize::from(preset.clamp(1, 7)) - 1];
    let mut chosen: Box<sys::PresetConfig> = unsafe { Box::new(zeroed()) };
    chosen.version = sys::PRESET_CONFIG_VER;
    chosen.presetCfg.version = sys::CONFIG_VER;
    call!(
        session,
        get_encode_preset_config_ex(
            sys::CODEC_H264,
            preset,
            sys::TUNING_HIGH_QUALITY,
            &mut *chosen
        )
    )?;

    let config = &mut chosen.presetCfg;
    config.version = sys::CONFIG_VER;
    config.profileGUID = sys::PROFILE_H264_HIGH;
    config.gopLength = settings.fps;
    config.frameIntervalP = 1;

    let rate = &mut config.rcParams;
    rate.rateControlMode = sys::RC_VBR;
    rate.averageBitRate = settings.bitrate;
    rate.maxBitRate = settings.max_bitrate;
    rate.vbvBufferSize = settings.max_bitrate;
    rate.vbvInitialDelay = settings.max_bitrate / 2;
    rate.flags &= !(sys::RC_ENABLE_AQ | sys::RC_ENABLE_LOOKAHEAD | sys::RC_ENABLE_TEMPORAL_AQ);
    rate.lookaheadDepth = 0;
    rate.multiPass = 0;

    let h264 = unsafe { &mut config.codec.h264 };
    h264.idrPeriod = settings.fps;
    // The preset keeps more, which costs 10 MB for a gain that is lost at this bitrate.
    h264.maxNumRefFrames = 2;
    h264.flags |= sys::H264_REPEAT_SPS_PPS;
    let color = &mut h264.h264VUIParameters;
    color.videoSignalTypePresentFlag = 1;
    color.videoFormat = 5;
    color.videoFullRangeFlag = 0;
    color.colourDescriptionPresentFlag = 1;
    color.colourPrimaries = 1;
    color.transferCharacteristics = 1;
    color.colourMatrix = 1;

    let mut params: Box<sys::InitializeParams> = unsafe { Box::new(zeroed()) };
    params.version = sys::INITIALIZE_PARAMS_VER;
    params.encodeGUID = sys::CODEC_H264;
    params.presetGUID = preset;
    params.encodeWidth = settings.width;
    params.encodeHeight = settings.height;
    params.darWidth = settings.width;
    params.darHeight = settings.height;
    params.frameRateNum = settings.fps;
    params.frameRateDen = 1;
    params.enableEncodeAsync = 1;
    params.enablePTD = 1;
    params.flags &= !sys::INIT_ENABLE_WEIGHTED_PREDICTION;
    params.encodeConfig = config;
    params.maxEncodeWidth = settings.width;
    params.maxEncodeHeight = settings.height;
    params.tuningInfo = sys::TUNING_HIGH_QUALITY;
    call!(session, initialize_encoder(&mut *params))
}
