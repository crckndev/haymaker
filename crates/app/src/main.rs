//! For now this only proves that recorded video can play inside the interface.

use gpui::{
    App, Bounds, Context, ImageSource, ObjectFit, RenderImage, Window, WindowBounds, WindowOptions,
    div, img, point, prelude::*, px, rgb, size,
};
use gpui_renderer_d3d11::{adapter_luid, set_external_image};
use media::{PictureChain, VideoReader};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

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
    let report_after = args
        .next()
        .and_then(|s| s.to_str()?.parse().ok())
        .map(Duration::from_secs_f64);
    gpui_platform::application().run(move |cx: &mut App| {
        // Tests stay out of the way: on the second monitor if there is one, without focus.
        let main = cx.primary_display().map(|d| d.id());
        let other = cx.displays().into_iter().find(|d| Some(d.id()) != main);
        let area = other
            .map(|d| d.bounds())
            .unwrap_or_else(|| Bounds::centered(None, size(px(900.), px(560.)), cx));
        let bounds = Bounds::new(
            area.origin + point(px(60.), px(60.)),
            size(px(900.), px(560.)),
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            focus: false,
            ..Default::default()
        };
        let opened = cx.open_window(options, move |_, cx| {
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
        if let Err(error) = opened {
            eprintln!("error: {error}");
            cx.quit();
        }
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
