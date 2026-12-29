use crate::{Frame, Source};
use gpu::{Error, Gpu, Result};
use std::time::Duration;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::Performance::QueryPerformanceFrequency;
use windows::core::Interface;

/// Captures a whole screen, for Windows 10 and true exclusive fullscreen.
///
/// Unlike window capture this also sees anything drawn over the game, so the caller has to
/// pause it whenever the game is not in front.
pub struct ScreenCapture {
    gpu: Gpu,
    output: IDXGIOutput1,
    duplication: Option<IDXGIOutputDuplication>,
    held: bool,
    frequency: i64,
}

impl ScreenCapture {
    pub fn new(gpu: &Gpu, monitor: HMONITOR) -> Result<Self> {
        let adapter = unsafe { gpu.device.cast::<IDXGIDevice>()?.GetAdapter()? };
        for index in 0.. {
            let Ok(output) = (unsafe { adapter.EnumOutputs(index) }) else {
                break;
            };
            if unsafe { output.GetDesc()? }.Monitor != monitor {
                continue;
            }
            let mut frequency = 0;
            unsafe { QueryPerformanceFrequency(&mut frequency)? };
            let mut capture = Self {
                gpu: gpu.clone(),
                output: output.cast()?,
                duplication: None,
                held: false,
                frequency,
            };
            capture.start()?;
            return Ok(capture);
        }
        Err(Error::Unsupported(
            "this GPU does not drive the game's monitor",
        ))
    }

    fn start(&mut self) -> Result<()> {
        let device = &self.gpu.device;
        let newer = self
            .output
            .cast::<IDXGIOutput5>()
            .ok()
            .and_then(|output| unsafe {
                output
                    .DuplicateOutput1(device, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM])
                    .ok()
            });
        self.duplication = Some(match newer {
            Some(duplication) => duplication,
            None => unsafe { self.output.DuplicateOutput(device)? },
        });
        Ok(())
    }

    fn acquire(&mut self) -> Result<Option<Frame>> {
        let Some(duplication) = &self.duplication else {
            // Lost to a mode change or the lock screen. Try again on the next tick.
            let _ = self.start();
            return Ok(None);
        };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        match unsafe { duplication.AcquireNextFrame(0, &mut info, &mut resource) } {
            Ok(()) => self.held = true,
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                self.duplication = None;
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        }
        // Zero means only the mouse pointer moved.
        let Some(resource) = resource.filter(|_| info.LastPresentTime != 0) else {
            self.release();
            return Ok(None);
        };
        let texture: ID3D11Texture2D = resource.cast()?;
        let desc = unsafe { duplication.GetDesc() };
        let time = i128::from(info.LastPresentTime) * 10_000_000 / i128::from(self.frequency);
        Ok(Some(Frame {
            texture,
            width: desc.ModeDesc.Width,
            height: desc.ModeDesc.Height,
            time: time as i64,
        }))
    }
}

impl Source for ScreenCapture {
    /// Holding a frame stops Windows from copying newer ones, so it is only given back here,
    /// right before asking for the next.
    fn next(&mut self) -> Result<Option<Frame>> {
        self.release();
        // Never block inside the call: it holds the device lock the encoder thread needs.
        for _ in 0..5 {
            if let Some(frame) = self.acquire()? {
                return Ok(Some(frame));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(None)
    }

    fn release(&mut self) {
        if self.held
            && let Some(duplication) = &self.duplication
        {
            let _ = unsafe { duplication.ReleaseFrame() };
        }
        self.held = false;
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        self.release();
    }
}
