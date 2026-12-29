//! Only for tests. Puts the window where it disturbs nobody and steers it from standard input.
//!
//! `--beside-main` opens it on another monitor than the main one, without taking the focus.
//! `--unseen` leaves it where it would open, but never shows it. It reads the same commands.
//! `--out-of-sight` opens it outside of every monitor and reads commands:
//! `size W H`, `move X Y`, `click X Y [right|double]`, `drag X Y X Y`, `press X Y`, `release X Y`,
//! `pull X Y`, `wheel X Y LINES`, `key NAME`, `type TEXT`, `wait MS`, `shot FILE.png`,
//! `film FOLDER MS` (while the next commands run), `state`, `put X Y W H`,
//! `where`, `quit`

use capture::{Limit, Source, WindowCapture};
use futures::StreamExt;
use gpu::Gpu;
use gpui::*;
use gpui_renderer_d3d11::adapter_luid;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Default, PartialEq)]
enum Place {
    #[default]
    Normal,
    BesideMain,
    Unseen,
    OutOfSight,
}

#[derive(Clone, Copy, Default)]
pub struct Test {
    place: Place,
    /// Size of the window, if it is not the large one.
    size: Option<(i32, i32)>,
}

impl Test {
    pub fn takes(&mut self, arg: &OsStr) -> bool {
        self.place = match arg.to_str() {
            Some("--beside-main") => Place::BesideMain,
            Some("--unseen") => Place::Unseen,
            Some("--out-of-sight") => Place::OutOfSight,
            _ => return false,
        };
        true
    }

    pub fn adjust(&mut self, options: WindowOptions, cx: &App) -> WindowOptions {
        if self.place == Place::Normal {
            return options;
        }
        if self.place == Place::Unseen {
            return WindowOptions {
                focus: false,
                show: false,
                ..options
            };
        }
        if options.kind == WindowKind::PopUp {
            self.size = Some((424, 1080));
        }
        let main = cx.primary_display().map(|d| d.id());
        let other = cx.displays().into_iter().find(|d| Some(d.id()) != main);
        WindowOptions {
            // Naming the display matters: a position alone is moved to the main one.
            display_id: other.as_ref().map(|d| d.id()),
            window_bounds: other.map(|d| {
                let corner = d.bounds().origin + point(px(60.), px(60.));
                WindowBounds::Windowed(Bounds::new(corner, size(px(1360.), px(860.))))
            }),
            focus: false,
            show: false,
            ..options
        }
    }

    /// Whether this is a test at all.
    pub fn is_test(&self) -> bool {
        self.place != Place::Normal
    }

    pub fn begin(
        &self,
        describe: impl Fn(&App) -> String + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.place == Place::Normal {
            return;
        }
        let (handle, place) = (window_handle(window).0 as isize, self.place);
        if place == Place::Unseen {
            HIDDEN.store(true, std::sync::atomic::Ordering::Relaxed);
            return steer(describe, handle, window, cx);
        }
        let size = self.size.unwrap_or((1360, 860));
        // Once the window is complete, so it hears about its new size.
        cx.spawn(async move |_| {
            if !move_and_show(HWND(handle as *mut _), place, size) {
                eprintln!("error: no place for the window");
                std::process::exit(1);
            }
        })
        .detach();
        if place == Place::OutOfSight {
            HIDDEN.store(true, std::sync::atomic::Ordering::Relaxed);
            steer(describe, handle, window, cx);
        }
    }
}

static HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether this whole run happens where nobody sees it.
pub fn is_hidden() -> bool {
    HIDDEN.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn is_out_of_sight(window: &Window) -> bool {
    let nearest = unsafe { MonitorFromWindow(window_handle(window), MONITOR_DEFAULTTONULL) };
    nearest.is_invalid()
}

fn window_handle(window: &Window) -> HWND {
    let handle = HasWindowHandle::window_handle(window).map(|h| h.as_raw());
    let Ok(RawWindowHandle::Win32(handle)) = handle else {
        std::process::exit(1)
    };
    HWND(handle.hwnd.get() as *mut _)
}

/// Moves the still hidden window, checks where it is, and only then shows it without focus.
fn move_and_show(window: HWND, place: Place, (mut width, mut height): (i32, i32)) -> bool {
    let main = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
    let touched = |area: &RECT| {
        let touches = |&monitor: &HMONITOR| {
            let m = monitor_area(monitor, false);
            area.left < m.right && area.right > m.left && area.top < m.bottom && area.bottom > m.top
        };
        monitors().into_iter().filter(touches).collect::<Vec<_>>()
    };
    let mut area = RECT::default();
    unsafe {
        if IsWindowVisible(window).as_bool() {
            return false;
        }
        let (x, y) = match place {
            Place::BesideMain => {
                let Some(other) = monitors().into_iter().find(|&m| m != main) else {
                    return false;
                };
                let room = monitor_area(other, true);
                width = width.min(room.right - room.left - 120);
                height = height.min(room.bottom - room.top - 120);
                (room.left + 60, room.top + 60)
            }
            _ => {
                // Keeps it out of the taskbar and the task switcher.
                let style = GetWindowLongPtrW(window, GWL_EXSTYLE) & !(WS_EX_APPWINDOW.0 as isize);
                let style = style | WS_EX_TOOLWINDOW.0 as isize;
                SetWindowLongPtrW(window, GWL_EXSTYLE, style);
                (-20_000, -20_000)
            }
        };
        let flags = SWP_NOACTIVATE | SWP_NOZORDER;
        if SetWindowPos(window, None, x, y, width, height, flags).is_err()
            || GetWindowRect(window, &mut area).is_err()
        {
            return false;
        }
        let touched = touched(&area);
        let right = match place {
            Place::BesideMain => !touched.is_empty() && !touched.contains(&main),
            _ => touched.is_empty(),
        };
        if right {
            println!("window at {}, {}", area.left, area.top);
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        }
        right
    }
}

fn monitor_area(monitor: HMONITOR, work: bool) -> RECT {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = unsafe { GetMonitorInfoW(monitor, &mut info) };
    if work { info.rcWork } else { info.rcMonitor }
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

fn steer(
    describe: impl Fn(&App) -> String + 'static,
    handle: isize,
    window: &mut Window,
    cx: &mut App,
) {
    let (send, mut lines) = futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            let _ = send.unbounded_send(line);
        }
    });
    window
        .spawn(cx, async move |cx| {
            let mut steered = false;
            while let Some(line) = lines.next().await {
                steered = true;
                let words: Vec<&str> = line.split_whitespace().collect();
                let number = |n: usize| words.get(n).and_then(|w| w.parse::<f32>().ok());
                let place =
                    |n: usize| point(px(number(n).unwrap_or(0.)), px(number(n + 1).unwrap_or(0.)));
                let timer = |ms: f32| {
                    cx.background_executor()
                        .timer(Duration::from_secs_f32(ms / 1000.))
                };
                let mut inputs = Vec::new();
                match words[..] {
                    ["quit"] => break,
                    ["wait", _] => timer(number(1).unwrap_or(0.)).await,
                    ["size", ..] => {
                        let wanted = size(place(1).x, place(1).y);
                        let _ = cx.update(|window, _| window.resize(wanted));
                    }
                    ["put", ..] => unsafe {
                        let (at, size) = (place(1), place(3));
                        let whole = |n: Pixels| f32::from(n) as i32;
                        let (x, y) = (whole(at.x), whole(at.y));
                        let flags = SWP_NOACTIVATE | SWP_NOZORDER;
                        let window = HWND(handle as *mut _);
                        let _ =
                            SetWindowPos(window, None, x, y, whole(size.x), whole(size.y), flags);
                    },
                    ["where"] => {
                        let _ = cx.update(|window, cx| {
                            let screen = window.display(cx).map(|d| d.bounds());
                            println!("{:?} on {screen:?}", window.window_bounds());
                        });
                    }
                    ["move", ..] => inputs.push(moved(place(1), None)),
                    ["press", ..] => {
                        inputs.extend([moved(place(1), None), down(place(1), MouseButton::Left, 1)])
                    }
                    ["pull", ..] => inputs.push(moved(place(1), Some(MouseButton::Left))),
                    ["release", ..] => inputs.push(up(place(1), MouseButton::Left, 1)),
                    ["click", _, _, ref how @ ..] => {
                        let button = if how == ["right"] {
                            MouseButton::Right
                        } else {
                            MouseButton::Left
                        };
                        inputs.push(moved(place(1), None));
                        for count in 1..=if how == ["double"] { 2 } else { 1 } {
                            inputs.extend([
                                down(place(1), button, count),
                                up(place(1), button, count),
                            ]);
                        }
                    }
                    ["wheel", ..] => inputs.push(PlatformInput::Scroll(ScrollEvent {
                        position: place(1),
                        delta: ScrollDelta::Lines(point(0., number(3).unwrap_or(0.))),
                        ..Default::default()
                    })),
                    ["key", name] => {
                        let _ = cx.update(|window, cx| {
                            let key = Keystroke::parse(name.to_owned().leak()).unwrap();
                            window.dispatch_keystroke(key, cx)
                        });
                    }
                    ["type", ..] => {
                        for letter in line["type ".len()..].chars() {
                            let _ = cx.update(|window, cx| {
                                let key = Keystroke {
                                    key: letter.to_string(),
                                    key_char: Some(letter.to_string()),
                                    ..Default::default()
                                };
                                window.dispatch_keystroke(key, cx)
                            });
                        }
                    }
                    ["shot", file] => {
                        let file = file.to_owned();
                        let shot = cx
                            .background_executor()
                            .spawn(async move { shoot(handle, &file) });
                        match shot.await {
                            Ok(size) => println!("shot {size:?}"),
                            Err(error) => println!("shot failed: {error}"),
                        }
                    }
                    ["film", folder, _] => {
                        let folder = std::path::PathBuf::from(folder);
                        let length = Duration::from_secs_f32(number(2).unwrap_or(0.) / 1000.);
                        let ready = Arc::new(AtomicBool::new(false));
                        std::thread::spawn({
                            let ready = ready.clone();
                            move || match film(handle, &folder, length, &ready) {
                                Ok(frames) => println!("filmed {frames} frames"),
                                Err(error) => println!("film failed: {error}"),
                            }
                        });
                        while !ready.load(Ordering::Relaxed) {
                            timer(2.).await;
                        }
                    }
                    ["state"] => {
                        let _ = cx.update(|_, cx| println!("{}", describe(cx)));
                    }
                    _ => println!("what is {line:?}?"),
                }
                for input in inputs {
                    let _ = cx.update(|window, cx| window.dispatch_event(input, cx));
                }
            }
            // Without any command, the window was opened by another program that closes it.
            if steered {
                let _ = cx.update(|_, cx| cx.quit());
            }
        })
        .detach();
}

fn moved(position: Point<Pixels>, pressed_button: Option<MouseButton>) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position,
        pressed_button,
        ..Default::default()
    })
}

fn down(position: Point<Pixels>, button: MouseButton, click_count: usize) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        button,
        position,
        click_count,
        ..Default::default()
    })
}

fn up(position: Point<Pixels>, button: MouseButton, click_count: usize) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent {
        button,
        position,
        click_count,
        ..Default::default()
    })
}

type Outcome<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Takes pictures of the window. Nothing in front of or behind it gets in.
struct Camera {
    gpu: Gpu,
    capture: WindowCapture,
}

impl Camera {
    fn new(window: isize) -> Outcome<Self> {
        let gpu = Gpu::for_luid(adapter_luid().ok_or("no graphics device")?)?;
        let capture = WindowCapture::new(&gpu, HWND(window as *mut _), Limit::Queue(2))?;
        Ok(Self { gpu, capture })
    }

    /// The next picture, if the window is drawn within `patience`.
    fn next(&mut self, patience: Duration) -> Outcome<Option<image::RgbImage>> {
        let start = Instant::now();
        let frame = loop {
            if let Some(frame) = self.capture.next()? {
                break frame;
            }
            if start.elapsed() > patience {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let mut pixels = Vec::with_capacity((frame.width * frame.height * 3) as usize);
        let (device, context) = (&self.gpu.device, &self.gpu.context);
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            frame.texture.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut copy = None;
            device.CreateTexture2D(&desc, None, Some(&mut copy))?;
            let copy = copy.ok_or("no texture")?;
            context.CopyResource(&copy, &frame.texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            for y in 0..frame.height {
                let line = map.pData.cast::<u8>().add((y * map.RowPitch) as usize);
                let line = std::slice::from_raw_parts(line, frame.width as usize * 4);
                pixels.extend(
                    line.as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|&[b, g, r, _]| [r, g, b]),
                );
            }
            context.Unmap(&copy, 0);
        }
        let (width, height) = (frame.width, frame.height);
        self.capture.release();
        Ok(image::RgbImage::from_raw(width, height, pixels))
    }
}

fn shoot(window: isize, file: &str) -> Outcome<(u32, u32)> {
    let mut camera = Camera::new(window)?;
    let picture = camera
        .next(Duration::from_secs(3))?
        .ok_or("the window was not drawn")?;
    picture.save(file)?;
    Ok(picture.dimensions())
}

/// Saves every frame for a while. File names tell the time in milliseconds.
fn film(window: isize, folder: &Path, length: Duration, ready: &AtomicBool) -> Outcome<usize> {
    let camera = Camera::new(window);
    let mut camera = match camera {
        Ok(camera) => camera,
        Err(error) => {
            ready.store(true, Ordering::Relaxed);
            return Err(error);
        }
    };
    camera.next(Duration::from_secs(1))?;
    ready.store(true, Ordering::Relaxed);
    let start = Instant::now();
    let mut frames = Vec::new();
    while start.elapsed() < length {
        if let Some(picture) = camera.next(Duration::from_millis(20))? {
            frames.push((start.elapsed().as_millis(), picture));
        }
    }
    std::fs::create_dir_all(folder)?;
    for (time, picture) in &frames {
        picture.save(folder.join(format!("{time:04}.png")))?;
    }
    Ok(frames.len())
}
