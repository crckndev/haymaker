//! A stand-in for a demanding game: borderless, unlimited frame rate, GPU always full.
//!
//! It opens on the second monitor and never takes focus, so the PC stays usable while it
//! runs. The main monitor needs `--main-screen`.
//!
//! Every frame carries its own number as 32 black and white cells along the top edge, so a
//! recording can be checked for missing and repeated frames.

use crate::Result;
use crate::args::Args;
use capture::clock_now;
use gpu::{Gpu, GpuTimer};
use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob, ID3DInclude,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCSTR, s, w};

const SHADER: &str = r"
cbuffer Scene : register(b0) { uint frame; uint loops; float2 size; };

float4 vs(uint id : SV_VertexID) : SV_Position
{
    float2 t = float2((id << 1) & 2, id & 2);
    return float4(t * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 ps(float4 pos : SV_Position) : SV_Target
{
    if (pos.y < 64)
        return (frame >> uint(pos.x * 32 / size.x)) & 1 ? 1 : 0;
    float2 p = pos.xy / size.y;
    float t = frame * 0.004;
    float2 q = p * 4 + float2(t, t * 0.3);
    float3 light = 0;
    [loop] for (uint i = 0; i < loops; i++)
    {
        q = float2(q.x + 0.05 * sin(q.y * 3 + t), q.y + 0.05 * cos(q.x * 3 - t));
        light += 0.5 + 0.5 * sin(q.xyx * 2 + float3(0, 2, 4));
    }
    light /= max(loops, 1);
    float2 tile = frac(q * 2) - 0.5;
    float edge = smoothstep(0.02, 0.0, abs(length(tile) - 0.3));
    return float4(light * 0.8 + edge * 0.4, 1);
}
";

#[repr(C)]
struct Scene {
    frame: u32,
    loops: u32,
    size: [f32; 2],
}

pub fn run(args: &mut Args) -> Result<()> {
    let target_ms: f64 = args.value("--ms", 4.0)?;
    let cap: f64 = args.value("--cap", 0.0)?;
    let log = args.text("--log");
    let main_screen = args.flag("--main-screen");
    let out_of_sight = args.flag("--out-of-sight");
    let clicks = args.flag("--clicks").then(crate::clicks::start);
    let quit = Arc::new(AtomicBool::new(false));
    std::thread::spawn({
        let quit = quit.clone();
        move || {
            for line in std::io::stdin().lock().lines() {
                if !matches!(line.as_deref(), Ok(text) if text != "quit") {
                    break;
                }
            }
            quit.store(true, Ordering::Relaxed);
        }
    });
    // Counts down from so many seconds at the top, like the timer of a round.
    let countdown: u32 = args.value("--timer", 0)?;
    let mut game = Game::new(main_screen || out_of_sight, out_of_sight)?;
    let loops = game.calibrate(target_ms)?;
    let begun = Instant::now();
    if countdown > 0 {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
        println!("timer {:.3}", now.as_secs_f64());
    }
    println!(
        "ready {} {} {loops}",
        game.window.0 as usize,
        std::process::id()
    );
    std::io::stdout().flush()?;

    let mut presents: Vec<i64> = Vec::with_capacity(1 << 17);
    let mut modes: Vec<(i64, i32)> = Vec::new();
    let mut next = Instant::now();
    while !quit.load(Ordering::Relaxed) && game.pump() {
        if countdown > 0 {
            let left = countdown.saturating_sub(begun.elapsed().as_secs() as u32);
            game.show_timer(left)?;
        }
        // The highest bit of the number is set while a click is playing.
        let click = clicks.as_ref().is_some_and(|at| {
            let since = clock_now() - at.load(std::sync::atomic::Ordering::Relaxed);
            (0..500_000).contains(&since)
        });
        game.draw(presents.len() as u32 | u32::from(click) << 31, loops)?;
        presents.push(clock_now());
        if presents.len().is_multiple_of(32) {
            modes.extend(game.presentation_mode().map(|mode| (clock_now(), mode)));
        }
        if cap > 0.0 {
            next += Duration::from_secs_f64(1.0 / cap);
            let left = next.saturating_duration_since(Instant::now());
            // Sleeping is not exact, but for this it does not have to be.
            std::thread::sleep(left);
        }
    }
    if let Some(path) = log {
        let mut text = String::with_capacity(presents.len() * 16);
        for time in &presents {
            writeln!(text, "p {time}")?;
        }
        for (time, mode) in &modes {
            writeln!(text, "m {time} {mode}")?;
        }
        std::fs::write(path, text)?;
    }
    Ok(())
}

struct Game {
    window: HWND,
    gpu: Gpu,
    swapchain: IDXGISwapChain1,
    media: Option<IDXGISwapChainMedia>,
    target: ID3D11RenderTargetView,
    constants: ID3D11Buffer,
    size: (u32, u32),
    /// What the timer shows, and a picture of it.
    timer: Option<(u32, ID3D11Texture2D)>,
}

const TIMER: (i32, i32) = (160, 48);

/// Draws a text in white on something dark.
fn picture_of(text: &str) -> Result<Vec<u8>> {
    let (width, height) = TIMER;
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut pixels, None, 0)?;
        let font = CreateFontIndirectW(&LOGFONTW {
            lfHeight: -40,
            lfWeight: 600,
            lfQuality: ANTIALIASED_QUALITY,
            lfFaceName: {
                let mut name = [0; 32];
                for (to, from) in name.iter_mut().zip("Bahnschrift".encode_utf16()) {
                    *to = from;
                }
                name
            },
            ..Default::default()
        });
        SelectObject(dc, bitmap.into());
        SelectObject(dc, font.into());
        SetTextColor(dc, COLORREF(0xff_ffff));
        SetBkColor(dc, COLORREF(0x30_3030));
        let mut area = RECT {
            right: width,
            bottom: height,
            ..Default::default()
        };
        FillRect(dc, &area, CreateSolidBrush(COLORREF(0x30_3030)));
        DrawTextW(
            dc,
            &mut wide,
            &mut area,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        let _ = GdiFlush();
        let count = (width * height * 4) as usize;
        let copy = std::slice::from_raw_parts(pixels.cast::<u8>(), count).to_vec();
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteObject(font.into());
        Ok(copy)
    }
}

impl Game {
    fn show_timer(&mut self, left: u32) -> Result<()> {
        if self.timer.as_ref().is_some_and(|t| t.0 == left) {
            return Ok(());
        }
        let pixels = picture_of(&format!("{}:{:02}", left / 60, left % 60))?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: TIMER.0 as u32,
            Height: TIMER.1 as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: TIMER.0 as u32 * 4,
            ..Default::default()
        };
        let mut texture = None;
        unsafe {
            self.gpu
                .device
                .CreateTexture2D(&desc, Some(&data), Some(&mut texture))?
        };
        self.timer = texture.map(|t| (left, t));
        Ok(())
    }

    fn new(main_screen: bool, out_of_sight: bool) -> Result<Self> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let main = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            let other = monitors().into_iter().find(|&m| m != main);
            // The main monitor is only ever used when asked for by name.
            let monitor = if main_screen {
                main
            } else {
                other.ok_or("no second monitor")?
            };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info).ok()?;
            let area = info.rcMonitor;
            let (width, height) = (area.right - area.left, area.bottom - area.top);
            let instance = GetModuleHandleW(None)?.into();
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: w!("BenchGame"),
                ..Default::default()
            };
            RegisterClassExW(&class);
            let window = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("BenchGame"),
                w!("Bench game"),
                WS_POPUP,
                if out_of_sight { -20_000 } else { area.left },
                if out_of_sight { -20_000 } else { area.top },
                width,
                height,
                None,
                None,
                Some(instance),
                None,
            )?;
            if !main_screen && MonitorFromWindow(window, MONITOR_DEFAULTTOPRIMARY) == main {
                return Err("the window ended up on the main monitor, so it stays hidden".into());
            }
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);

            let gpu = Gpu::for_monitor(monitor)?;
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width as u32,
                Height: height as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 3,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                Flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32,
                ..Default::default()
            };
            let swapchain =
                factory.CreateSwapChainForHwnd(&gpu.device, window, &desc, None, None)?;
            factory.MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER)?;
            gpu.device
                .cast::<IDXGIDevice1>()?
                .SetMaximumFrameLatency(2)?;
            let buffer: ID3D11Texture2D = swapchain.GetBuffer(0)?;
            let mut target = None;
            gpu.device
                .CreateRenderTargetView(&buffer, None, Some(&mut target))?;

            let (vs, ps) = (compile("vs", "vs_5_0")?, compile("ps", "ps_5_0")?);
            let (mut vertex, mut pixel, mut constants) = (None, None, None);
            gpu.device
                .CreateVertexShader(blob(&vs), None, Some(&mut vertex))?;
            gpu.device
                .CreatePixelShader(blob(&ps), None, Some(&mut pixel))?;
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<Scene>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            gpu.device.CreateBuffer(&desc, None, Some(&mut constants))?;
            let context = &gpu.context;
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(vertex.as_ref(), None);
            context.PSSetShader(pixel.as_ref(), None);
            context.PSSetConstantBuffers(0, Some(std::slice::from_ref(&constants)));
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: width as f32,
                Height: height as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            Ok(Self {
                window,
                media: swapchain.cast().ok(),
                swapchain,
                target: target.expect("target"),
                constants: constants.expect("constants"),
                size: (width as u32, height as u32),
                timer: None,
                gpu,
            })
        }
    }

    /// Finds the shader workload that makes one frame take `target_ms` on this GPU.
    fn calibrate(&mut self, target_ms: f64) -> Result<u32> {
        let mut loops = 20;
        for _ in 0..4 {
            let mut timer = GpuTimer::new(&self.gpu.device, &self.gpu.context);
            for frame in 0..90 {
                timer.begin()?;
                self.render(frame, loops);
                timer.end();
                self.present()?;
                timer.collect();
                self.pump();
            }
            let mut times = timer.results;
            times.sort_by(f64::total_cmp);
            let typical = times.get(times.len() / 2).copied().unwrap_or(target_ms);
            loops = ((f64::from(loops) * target_ms / typical.max(0.01)).round() as u32)
                .clamp(1, 20_000);
        }
        Ok(loops)
    }

    fn render(&self, frame: u32, loops: u32) {
        let scene = Scene {
            frame,
            loops,
            size: [self.size.0 as f32, self.size.1 as f32],
        };
        let context = &self.gpu.context;
        unsafe {
            context.UpdateSubresource(
                &self.constants,
                0,
                None,
                std::ptr::from_ref(&scene).cast(),
                0,
                0,
            );
            context.OMSetRenderTargets(Some(&[Some(self.target.clone())]), None);
            context.Draw(3, 0);
            if let Some((_, picture)) = &self.timer
                && let Ok(screen) = self.swapchain.GetBuffer::<ID3D11Texture2D>(0)
            {
                let left = (self.size.0 - TIMER.0 as u32) / 2;
                context.CopySubresourceRegion(&screen, 0, left, 66, 0, picture, 0, None);
            }
        }
    }

    fn present(&self) -> Result<()> {
        unsafe { self.swapchain.Present(0, DXGI_PRESENT_ALLOW_TEARING).ok()? };
        Ok(())
    }

    fn draw(&self, frame: u32, loops: u32) -> Result<()> {
        self.render(frame, loops);
        self.present()
    }

    /// How the image reaches the screen: 0 composed by the desktop, 1 overlay, 2 direct.
    fn presentation_mode(&self) -> Option<i32> {
        let mut stats = DXGI_FRAME_STATISTICS_MEDIA::default();
        unsafe {
            self.media
                .as_ref()?
                .GetFrameStatisticsMedia(&mut stats)
                .ok()?
        };
        Some(stats.CompositionMode.0)
    }

    fn pump(&self) -> bool {
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                if message.message == WM_QUIT {
                    return false;
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        true
    }
}

fn monitors() -> Vec<HMONITOR> {
    unsafe extern "system" fn add(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        list: LPARAM,
    ) -> windows::core::BOOL {
        unsafe { (*(list.0 as *mut Vec<HMONITOR>)).push(monitor) };
        true.into()
    }
    let mut list = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut list as isize)) };
    list
}

extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if message == WM_DESTROY || (message == WM_KEYDOWN && wparam.0 == 0x1b) {
            PostQuitMessage(0);
        }
        DefWindowProcW(window, message, wparam, lparam)
    }
}

fn compile(entry: &str, target: &str) -> Result<ID3DBlob> {
    let (entry, target) = (format!("{entry}\0"), format!("{target}\0"));
    let mut code = None;
    unsafe {
        D3DCompile(
            SHADER.as_ptr().cast(),
            SHADER.len(),
            s!("game"),
            None,
            None::<&ID3DInclude>,
            PCSTR(entry.as_ptr()),
            PCSTR(target.as_ptr()),
            0,
            0,
            &mut code,
            None,
        )?;
    }
    Ok(code.ok_or("shader did not compile")?)
}

fn blob(b: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer().cast(), b.GetBufferSize()) }
}
