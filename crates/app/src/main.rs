//! For now this only proves that recorded video can play inside the interface.

use gpui::{
    App, Bounds, Context, ImageSource, ObjectFit, RenderImage, Window, WindowBounds, WindowOptions,
    div, img, point, prelude::*, px, rgb, size,
};
use gpui_renderer_d3d11::{adapter_luid, set_external_image};
use media::{PictureChain, VideoReader};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

struct Player {
    picture: Arc<RenderImage>,
    shown: Arc<AtomicU64>,
    drawn: u64,
    started: Instant,
    report_after: Option<Duration>,
}

impl Render for Player {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        self.drawn += 1;
        if self
            .report_after
            .is_some_and(|limit| self.started.elapsed() > limit)
        {
            let seconds = self.started.elapsed().as_secs_f64();
            let shown = self.shown.load(Ordering::Relaxed) as f64;
            println!(
                "video {:.1} fps, window {:.1} fps",
                shown / seconds,
                self.drawn as f64 / seconds
            );
            self.report_after = None;
            cx.quit();
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .gap_3()
            .bg(rgb(0x161616))
            .text_color(rgb(0xededed))
            .font_family("Segoe UI Variable Text")
            .child(
                img(ImageSource::Render(self.picture.clone()))
                    .w(px(768.))
                    .h(px(432.))
                    .object_fit(ObjectFit::Fill)
                    .rounded(px(10.)),
            )
            .child(div().text_size(px(17.)).child("Ace"))
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let Some(file) = args.next().map(PathBuf::from) else {
        println!("app VIDEO [SECONDS]");
        return;
    };
    let dry_run = std::env::var_os("DRY_RUN").is_some();
    let report_after = args
        .next()
        .and_then(|s| s.to_str()?.parse().ok())
        .map(Duration::from_secs_f64);
    gpui_platform::application().run(move |cx: &mut App| {
        // Test windows never appear on the main monitor. Without a second one there is no test.
        let main = cx.primary_display().map(|d| d.id());
        let Some(other) = cx.displays().into_iter().find(|d| Some(d.id()) != main) else {
            eprintln!("error: no second monitor");
            return cx.quit();
        };
        let bounds = Bounds::new(
            other.bounds().origin + point(px(60.), px(60.)),
            size(px(900.), px(560.)),
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // Naming the display matters: a position alone is moved to the main one.
            display_id: Some(other.id()),
            focus: false,
            show: false,
            inactive_frame_interval: None,
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            show_beside_main(window, dry_run);
            // One dark pixel stands in until the first video picture arrives.
            let dark = image::RgbaImage::from_pixel(1, 1, image::Rgba([0x2a, 0x2a, 0x2a, 0xff]));
            let picture = Arc::new(RenderImage::new(vec![image::Frame::new(dark)]));
            let shown = Arc::new(AtomicU64::new(0));
            std::thread::spawn({
                let (id, shown) = (picture.id, shown.clone());
                move || {
                    if let Err(error) = play(&file, id, &shown) {
                        eprintln!("error: {error}");
                    }
                }
            });
            cx.new(|_| Player {
                picture,
                shown,
                drawn: 0,
                started: Instant::now(),
                report_after,
            })
        });
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("error: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

/// Decodes the file over and over, and hands each picture to the window when it is due.
fn play(
    file: &std::path::Path,
    image: gpui::ImageId,
    shown: &AtomicU64,
) -> Result<(), Box<dyn std::error::Error>> {
    let gpu = gpu::Gpu::for_luid(adapter_luid().ok_or("no graphics device")?)?;
    loop {
        let mut reader = VideoReader::open(&gpu, file)?;
        let mut chain = PictureChain::new(&gpu, (reader.width, reader.height), (1152, 648))?;
        let start = Instant::now();
        while let Some(decoded) = reader.read()? {
            let picture = chain.show(&decoded)?;
            let due = start + Duration::from_nanos(decoded.time.max(0) as u64 * 100);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            set_external_image(image, picture)?;
            shown.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Moves the still hidden window to the second monitor, checks that it arrived, and only then
/// shows it, without focus. Ends the test when any step fails.
fn show_beside_main(window: &Window, dry_run: bool) {
    let handle = HasWindowHandle::window_handle(window).map(|h| h.as_raw());
    let Ok(RawWindowHandle::Win32(handle)) = handle else {
        std::process::exit(1)
    };
    let window = HWND(handle.hwnd.get() as *mut _);
    let beside = || -> Option<RECT> {
        let main = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
        let other = monitors().into_iter().find(|&m| m != main)?;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut area = RECT::default();
        unsafe {
            GetMonitorInfoW(other, &mut info).ok().ok()?;
            let (x, y) = (info.rcWork.left + 60, info.rcWork.top + 60);
            SetWindowPos(window, None, x, y, 900, 560, SWP_NOACTIVATE | SWP_NOZORDER).ok()?;
            GetWindowRect(window, &mut area).ok()?;
        }
        let touches = |m| unsafe { MonitorFromRect(&area, MONITOR_DEFAULTTONULL) } == m;
        (touches(other) && !touches(main) && !overlaps_main(&area)).then_some(area)
    };
    let hidden = !unsafe { IsWindowVisible(window) }.as_bool();
    let place = beside();
    println!("hidden until now: {hidden}, place beside the main monitor: {place:?}");
    if place.is_none() || dry_run {
        std::process::exit(i32::from(place.is_none()));
    }
    let _ = unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
}

/// The main monitor always starts at zero.
fn overlaps_main(area: &RECT) -> bool {
    let main = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(main, &mut info) }.as_bool() {
        return true;
    }
    let m = info.rcMonitor;
    area.left < m.right && area.right > m.left && area.top < m.bottom && area.bottom > m.top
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
