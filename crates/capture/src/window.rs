use crate::{Frame, Source};
use gpu::{Error, Gpu, Result};
use std::collections::VecDeque;
use std::time::Duration;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{Interface, factory};

/// Eight bits per color, or on HDR screens linear light with everything beyond normal white.
fn format(light: bool) -> DirectXPixelFormat {
    if light {
        DirectXPixelFormat::R16G16B16A16Float
    } else {
        DirectXPixelFormat::B8G8R8A8UIntNormalized
    }
}

/// How to stop Windows from copying frames nobody will use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    /// Take exactly one frame per tick from this many buffers. Windows can only copy a new
    /// frame when one is given back, so it copies as many as are used. Works everywhere.
    Queue(i32),
    /// The same with one more buffer, so that two frames can be used at once.
    Pairs,
    /// Ask for a minimum gap between frames and keep the newest. Needs Windows 11 24H2.
    MinInterval(Duration),
}

/// Captures one window, and nothing in front of or behind it.
pub struct WindowCapture {
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    buffers: i32,
    limit: Limit,
    format: DirectXPixelFormat,
    /// Frames that were handed out, and whether they are not needed any more.
    held: VecDeque<(Direct3D11CaptureFrame, bool)>,
    /// Whether this Windows version honours a minimum gap.
    pub has_min_interval: bool,
    /// Whether Windows leaves out the frame that it draws around captured windows.
    pub is_borderless: bool,
}

impl WindowCapture {
    pub fn new(gpu: &Gpu, window: HWND, limit: Limit) -> Result<Self> {
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        Self::start(
            gpu,
            unsafe { interop.CreateForWindow(window)? },
            limit,
            false,
        )
    }

    /// The same for a window on an HDR screen. Pictures hold linear light.
    pub fn with_light(gpu: &Gpu, window: HWND, limit: Limit) -> Result<Self> {
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        Self::start(
            gpu,
            unsafe { interop.CreateForWindow(window)? },
            limit,
            true,
        )
    }

    /// Captures everything on one monitor, with linear light if it is an HDR screen.
    pub fn for_monitor(gpu: &Gpu, monitor: HMONITOR, limit: Limit, light: bool) -> Result<Self> {
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        Self::start(
            gpu,
            unsafe { interop.CreateForMonitor(monitor)? },
            limit,
            light,
        )
    }

    fn start(gpu: &Gpu, item: GraphicsCaptureItem, limit: Limit, light: bool) -> Result<Self> {
        let format = format(light);
        let dxgi: IDXGIDevice = gpu.device.cast()?;
        let device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        let size = item.Size()?;
        let buffers = match limit {
            Limit::Queue(buffers) => buffers,
            Limit::Pairs | Limit::MinInterval(_) => 3,
        };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, format, buffers, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        let gap = match limit {
            // Left at its default, some Windows versions cap capture near 50 frames a second.
            Limit::Queue(_) | Limit::Pairs => Duration::from_millis(1),
            Limit::MinInterval(gap) => gap,
        };
        let ticks = windows::Foundation::TimeSpan::from_micros(gap.as_micros() as i64);
        let has_min_interval = session.SetMinUpdateInterval(ticks).is_ok();
        // Both are missing on older versions, where the defaults have to do.
        let is_borderless = session.SetIsBorderRequired(false).is_ok();
        let _ = session.SetIsCursorCaptureEnabled(false);
        session.StartCapture()?;
        Ok(Self {
            device,
            pool,
            session,
            size,
            buffers,
            limit,
            format,
            held: VecDeque::new(),
            has_min_interval,
            is_borderless,
        })
    }

    fn give_back(&mut self, only_used: bool) {
        self.held.retain(|(frame, used)| {
            let keep = only_used && !used;
            if !keep {
                let _ = frame.Close();
            }
            keep
        });
    }

    pub fn show_cursor(&self, shown: bool) {
        let _ = self.session.SetIsCursorCaptureEnabled(shown);
    }

    pub fn size(&self) -> (u32, u32) {
        (self.size.Width as u32, self.size.Height as u32)
    }
}

impl Source for WindowCapture {
    fn next(&mut self) -> Result<Option<Frame>> {
        self.give_back(self.limit == Limit::Pairs);
        let mut newest: Option<Direct3D11CaptureFrame> = None;
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            if let Some(older) = newest.replace(frame) {
                older.Close()?;
            }
            if matches!(self.limit, Limit::Queue(_) | Limit::Pairs) {
                break;
            }
        }
        let Some(frame) = newest else { return Ok(None) };
        let size = frame.ContentSize()?;
        if size != self.size && size.Width > 0 && size.Height > 0 {
            // The window changed size. The next frame arrives in matching buffers.
            frame.Close()?;
            self.give_back(false);
            self.size = size;
            self.pool
                .Recreate(&self.device, self.format, self.buffers, size)?;
            return Ok(None);
        }
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
        let time = frame.SystemRelativeTime()?.ticks();
        self.held.push_back((frame, false));
        Ok(Some(Frame {
            texture,
            width: size.Width as u32,
            height: size.Height as u32,
            time,
        }))
    }

    fn release(&mut self) {
        // Windows fills a buffer as soon as it is given back. If both came back at once, the next
        // two frames would be close together instead of evenly apart. So the second one waits
        // until the next step.
        if self.limit == Limit::Pairs && self.held.len() == 2 {
            if let Some((first, _)) = self.held.pop_front() {
                let _ = first.Close();
            }
            self.held[0].1 = true;
        } else {
            self.give_back(false);
        }
    }

    fn holds_two(&self) -> bool {
        self.limit == Limit::Pairs
    }
}

impl Drop for WindowCapture {
    fn drop(&mut self) {
        self.give_back(false);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

impl WindowCapture {
    pub fn supported() -> Result<()> {
        match GraphicsCaptureSession::IsSupported() {
            Ok(true) => Ok(()),
            _ => Err(Error::Unsupported("window capture")),
        }
    }
}
