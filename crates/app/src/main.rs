//! The window with the library and the player.
#![windows_subsystem = "windows"]

mod albums;
mod cards;
mod controls;
mod editor;
mod edits;
mod exports;
mod format;
mod games;
mod graphics;
mod grid;
mod home;
mod library_page;
mod overlay;
mod pictures;
mod recorder;
mod scroller;
mod settings_page;
mod shell;
mod stats;
mod store;
#[cfg(feature = "testing")]
mod testing;
mod text_field;
mod theme;
mod timeline;
mod viewer;

use gpui::prelude::*;
use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use shell::Shell;
use std::path::PathBuf;
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

#[derive(Default)]
struct Options {
    /// Where the clips and their list are, instead of the place from the settings.
    folder: Option<PathBuf>,
    settings: Option<PathBuf>,
    /// The name of the recorder to connect to. Tests have one of their own.
    pipe: Option<String>,
    /// The page to open first.
    page: Option<String>,
    /// Never open a sound device.
    silent: bool,
}

fn main() {
    let mut options = Options::default();
    #[cfg(feature = "testing")]
    let mut test = testing::Test::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        #[cfg(feature = "testing")]
        if test.takes(&arg) {
            continue;
        }
        match arg.to_str() {
            Some("--silent") => options.silent = true,
            Some("--settings") => options.settings = args.next().map(Into::into),
            Some("--pipe") => options.pipe = args.next().and_then(|name| name.into_string().ok()),
            Some("--page") => options.page = args.next().and_then(|name| name.into_string().ok()),
            _ => options.folder = Some(arg.into()),
        }
    }
    let app = gpui_platform::application().with_assets(controls::Icons);
    app.run(move |cx: &mut App| {
        let path = options
            .settings
            .unwrap_or_else(settings::Settings::default_path);
        #[cfg(feature = "testing")]
        let start = options.pipe.is_none() && !test.is_test();
        #[cfg(not(feature = "testing"))]
        let start = options.pipe.is_none();
        if start || options.pipe.is_some() {
            let pipe = options
                .pipe
                .clone()
                .unwrap_or_else(|| recorder::PIPE.into());
            cx.set_global(recorder::Reach {
                pipe,
                start,
                settings: path.clone(),
            });
        }
        store::install(options.folder, path, cx);
        games::install(cx);
        let still = !animations_wanted() || !store::prefs(cx).window.animations;
        theme::set_still(still);
        cx.set_reduce_motion(still);
        shell::bind_keys(cx);
        library_page::bind_keys(cx);
        viewer::bind_keys(cx);
        editor::bind_keys(cx);
        text_field::bind_keys(cx);
        let normal = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(first_place(cx))),
            window_min_size: Some(size(px(980.), px(640.))),
            titlebar: Some(TitlebarOptions {
                title: Some(settings::APP_NAME.into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            // Video keeps its full rate while another window has the focus.
            inactive_frame_interval: None,
            ..Default::default()
        };
        #[cfg(feature = "testing")]
        let normal = test.adjust(normal, cx);
        let opened = cx.open_window(normal, move |window, cx| {
            let root = cx.new(|cx| Shell::new(options.silent, window, cx));
            if options.page.as_deref() == Some("settings") {
                shell::go(shell::Place::Settings, window, cx);
            }
            #[cfg(feature = "testing")]
            test.begin(&root, window, cx);
            root
        });
        cx.spawn(async move |cx| {
            if opened.await.is_err() {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

/// The middle of the main screen, a little smaller than small screens.
fn first_place(cx: &App) -> Bounds<gpui::Pixels> {
    let mut wanted = size(px(1360.), px(860.));
    if let Some(screen) = cx.primary_display() {
        let room = screen.visible_bounds().size;
        wanted.width = wanted.width.min(room.width - px(40.));
        wanted.height = wanted.height.min(room.height - px(40.));
    }
    Bounds::centered(None, wanted, cx)
}

/// Windows' "Animation effects" setting.
fn animations_wanted() -> bool {
    let mut wanted = windows::core::BOOL(1);
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut wanted).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    wanted.as_bool()
}
