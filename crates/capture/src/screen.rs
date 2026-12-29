use crate::{Frame, Source};
use gpu::{Error, Gpu, Result};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{ClientToScreen, HMONITOR};
use windows::Win32::System::Performance::QueryPerformanceFrequency;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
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
    /// The game, and where its screen begins.
    window: HWND,
    corner: (i32, i32),
    /// A picture of only the game, if it does not fill the screen.
    part: Option<(ID3D11Texture2D, (u32, u32))>,
}

/// The part of a screen that a window covers, as left, top, width and height.
fn covered(window: RECT, screen: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
    let left = window.left.max(0) as u32;
    let top = window.top.max(0) as u32;
    let right = (window.right.max(0) as u32).min(screen.0);
    let bottom = (window.bottom.max(0) as u32).min(screen.1);
    if right <= left + 1 || bottom <= top + 1 {
        return None;
    }
    Some((left, top, (right - left) & !1, (bottom - top) & !1))
}

impl ScreenCapture {
    /// Captures the part of the screen that a window covers. Without a window, it is everything.
    pub fn new(gpu: &Gpu, monitor: HMONITOR, window: HWND) -> Result<Self> {
        let adapter = unsafe { gpu.device.cast::<IDXGIDevice>()?.GetAdapter()? };
        for index in 0.. {
            let Ok(output) = (unsafe { adapter.EnumOutputs(index) }) else {
                break;
            };
            let desc = unsafe { output.GetDesc()? };
            if desc.Monitor != monitor {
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
                window,
                corner: (desc.DesktopCoordinates.left, desc.DesktopCoordinates.top),
                part: None,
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
        let (width, height) = (desc.ModeDesc.Width, desc.ModeDesc.Height);
        let (texture, (width, height)) = if self.window.is_invalid() {
            (texture, (width, height))
        } else {
            let part = self.place().and_then(|p| covered(p, (width, height)));
            let Some(part) = part else {
                // The game is somewhere else, so nothing of this screen may be recorded.
                self.release();
                return Ok(None);
            };
            let whole = part == (0, 0, width & !1, height & !1);
            let texture = if whole {
                texture
            } else {
                self.cut(&texture, part)?
            };
            (texture, (part.2, part.3))
        };
        Ok(Some(Frame {
            texture,
            width,
            height,
            time: time as i64,
        }))
    }

    /// Where the inside of the window is on its screen.
    fn place(&self) -> Option<RECT> {
        let (mut area, mut corner) = (RECT::default(), POINT::default());
        unsafe {
            GetClientRect(self.window, &mut area).ok()?;
            ClientToScreen(self.window, &mut corner).ok().ok()?;
        }
        let (x, y) = (corner.x - self.corner.0, corner.y - self.corner.1);
        Some(RECT {
            left: x,
            top: y,
            right: x + area.right,
            bottom: y + area.bottom,
        })
    }

    /// Copies the game's part, so that nothing around it gets into the recording.
    fn cut(
        &mut self,
        screen: &ID3D11Texture2D,
        (left, top, width, height): (u32, u32, u32, u32),
    ) -> Result<ID3D11Texture2D> {
        let fits = |part: &&(ID3D11Texture2D, (u32, u32))| part.1 == (width, height);
        let part = match self.part.as_ref().filter(fits) {
            Some((part, _)) => part.clone(),
            None => {
                let (mut desc, mut part) = (D3D11_TEXTURE2D_DESC::default(), None);
                unsafe {
                    screen.GetDesc(&mut desc);
                    (desc.Width, desc.Height, desc.MipLevels) = (width, height, 1);
                    desc.Usage = D3D11_USAGE_DEFAULT;
                    desc.BindFlags = D3D11_BIND_SHADER_RESOURCE.0 as u32;
                    (desc.CPUAccessFlags, desc.MiscFlags) = (0, 0);
                    self.gpu
                        .device
                        .CreateTexture2D(&desc, None, Some(&mut part))?;
                }
                let part = part.ok_or(Error::Unsupported("picture memory"))?;
                self.part = Some((part.clone(), (width, height)));
                part
            }
        };
        let area = D3D11_BOX {
            left,
            top,
            front: 0,
            right: left + width,
            bottom: top + height,
            back: 1,
        };
        unsafe {
            self.gpu
                .context
                .CopySubresourceRegion(&part, 0, 0, 0, 0, screen, 0, Some(&area));
        }
        Ok(part)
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

    fn sees_everything(&self) -> bool {
        true
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::covered;
    use windows::Win32::Foundation::RECT;

    fn window(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn only_the_game_is_seen() {
        let screen = (1920, 1080);
        let all = covered(window(0, 0, 1920, 1080), screen);
        assert_eq!(all, Some((0, 0, 1920, 1080)));
        let part = covered(window(100, 50, 1380, 770), screen);
        assert_eq!(part, Some((100, 50, 1280, 720)));
        // Partly beyond the edge.
        let part = covered(window(-200, 500, 1081, 1220), screen);
        assert_eq!(part, Some((0, 500, 1080, 580)));
        // On another screen, or minimized.
        assert_eq!(covered(window(1920, 0, 3840, 1080), screen), None);
        assert_eq!(
            covered(window(-32000, -32000, -31840, -31972), screen),
            None
        );
    }
}
