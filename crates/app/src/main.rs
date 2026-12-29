//! The window with the library and the player.
#![windows_subsystem = "windows"]

mod format;
mod grid;
mod library_view;
mod open_clip;
mod overlay;
mod pictures;
mod player_view;
mod root;
#[cfg(feature = "testing")]
mod testing;
mod text_field;
mod theme;
mod timeline;

use gpui::prelude::*;
use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use root::{Options, Root};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

/// What Windows calls the program. The window itself shows no name.
const APP_NAME: &str = "Recorder";

fn main() {
    let mut options = Options::default();
    #[cfg(feature = "testing")]
    let mut test = testing::Test::default();
    for arg in std::env::args_os().skip(1) {
        #[cfg(feature = "testing")]
        if test.takes(&arg) {
            continue;
        }
        match arg.to_str() {
            Some("--silent") => options.silent = true,
            _ => options.folder = Some(arg.into()),
        }
    }
    gpui_platform::application().run(move |cx: &mut App| {
        cx.set_reduce_motion(!animations_wanted());
        root::bind_keys(cx);
        text_field::bind_keys(cx);
        let normal = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(first_place(cx))),
            window_min_size: Some(size(px(900.), px(600.))),
            titlebar: Some(TitlebarOptions {
                title: Some(APP_NAME.into()),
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
            let root = cx.new(|cx| Root::new(options, window, cx));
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
    let mut wanted = size(px(1280.), px(820.));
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
