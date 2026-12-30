//! The window with the library and the player.
#![windows_subsystem = "windows"]

mod albums;
mod cards;
mod controls;
mod cost;
mod editor;
mod edits;
mod exports;
mod folder;
mod format;
mod games;
mod graphics;
mod grid;
mod home;
mod library_page;
mod motion;
mod news;
mod others;
mod overlay;
mod panel;
mod pictures;
mod place;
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
mod welcome;

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::prelude::*;
use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowHandle, WindowOptions, px, size};
use link::{Client, Server};
use panel::Panel;
use shell::{Open, Shell};
use std::path::PathBuf;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, SPI_GETCLIENTAREAANIMATION,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

#[derive(Default)]
struct Options {
    /// Where the clips and their list are, instead of the place from the settings.
    folder: Option<PathBuf>,
    settings: Option<PathBuf>,
    /// The name of the recorder to connect to. Tests have one of their own.
    pipe: Option<String>,
    /// What to show first.
    open: Open,
    /// Only the panel over the game.
    panel: bool,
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
            Some("--page") => options.open.page = args.next().and_then(|n| n.into_string().ok()),
            Some("--clip") => options.open.clip = number(args.next()),
            Some("--edit") => options.open.edit = number(args.next()),
            Some("--panel") => options.panel = true,
            _ => options.folder = Some(arg.into()),
        }
    }
    // Tests have a recorder of their own, or none.
    #[cfg(feature = "testing")]
    let real = !test.is_test();
    #[cfg(not(feature = "testing"))]
    let real = true;
    let pipe = options
        .pipe
        .clone()
        .unwrap_or_else(|| recorder::PIPE.into());
    let reachable = real || options.pipe.is_some();
    // One large window is enough. A second start only brings it to the front.
    let asked = if reachable && !options.panel {
        match first_window(&format!("{pipe}-window"), &options.open) {
            Some(asked) => Some(asked),
            None => return,
        }
    } else {
        None
    };
    let app = gpui_platform::application().with_assets(controls::Icons);
    app.run(move |cx: &mut App| {
        let path = options
            .settings
            .unwrap_or_else(settings::Settings::default_path);
        if reachable {
            cx.set_global(recorder::Reach {
                pipe,
                start: options.pipe.is_none(),
                settings: path.clone(),
            });
        }
        store::install(options.folder, path, cx);
        games::install(cx);
        cost::install(cx);
        let still = !animations_wanted() || !store::prefs(cx).window.animations;
        theme::set_still(still);
        cx.set_reduce_motion(still);
        shell::bind_keys(cx);
        library_page::bind_keys(cx);
        viewer::bind_keys(cx);
        editor::bind_keys(cx);
        text_field::bind_keys(cx);
        if options.panel {
            let (game, place) = panel::place(cx);
            #[cfg(feature = "testing")]
            let place = test.adjust(place, cx);
            let opened = cx.open_window(place, move |window, cx| {
                let root = cx.new(|cx| Panel::new(game, options.silent, window, cx));
                if real {
                    window.activate_window();
                }
                #[cfg(feature = "testing")]
                {
                    let own = root.clone();
                    test.begin(move |cx| own.read(cx).describe(cx), window, cx);
                }
                root
            });
            return quit_without(opened, cx);
        }
        let (screen, bounds) = match place::last(cx) {
            Some((screen, bounds)) => (Some(screen), bounds),
            None => (None, WindowBounds::Windowed(first_place(cx))),
        };
        let normal = WindowOptions {
            // Without the screen, a position alone would be moved to the main one.
            display_id: screen,
            window_bounds: Some(bounds),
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
        let first = options.open;
        let opened = cx.open_window(normal, move |window, cx| {
            let root = cx.new(|cx| Shell::new(options.silent, window, cx));
            shell::open(&first, window, cx);
            if let Some((server, mut asked)) = asked {
                window
                    .spawn(cx, async move |cx| {
                        // As long as this is there, a second start finds this window.
                        let _server = server;
                        while let Some(wanted) = asked.next().await {
                            let _ = cx.update(|window, cx| {
                                to_front(window);
                                shell::open(&wanted, window, cx);
                            });
                        }
                    })
                    .detach();
            }
            #[cfg(feature = "testing")]
            {
                let own = root.clone();
                test.begin(move |cx| own.read(cx).describe(cx), window, cx);
            }
            root
        });
        quit_without(opened, cx);
    });
}

type Asked = (Server, UnboundedReceiver<Open>);

/// Listens for other starts of the program. `None` if there is a window already, which then
/// shows what was asked for.
fn first_window(name: &str, wanted: &Open) -> Option<Asked> {
    for _ in 0..3 {
        if let Ok(other) = Client::connect(name, |_: Option<()>| {}) {
            // Whoever has the focus has to allow others to take it.
            let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
            other.send(wanted);
            other.finish();
            return None;
        }
        let (send, asked) = unbounded();
        let heard = move |wanted: Open| drop(send.unbounded_send(wanted));
        if let Ok(server) = Server::start(name, heard) {
            return Some((server, asked));
        }
        // Another one is just starting or ending.
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    None
}

fn number(argument: Option<std::ffi::OsString>) -> Option<i64> {
    argument?.to_str()?.parse().ok()
}

fn to_front(window: &gpui::Window) {
    // Tests never take the focus from what the user is doing.
    #[cfg(feature = "testing")]
    if testing::is_hidden() {
        return;
    }
    window.activate_window();
}

/// Without a window, there is nothing to do.
fn quit_without<T: 'static>(
    opened: impl Future<Output = anyhow::Result<WindowHandle<T>>> + 'static,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        if opened.await.is_err() {
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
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
