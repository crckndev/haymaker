//! Tells when there is a new version, if the user wants that. It asks GitHub for the number of the
//! latest release, says nothing about this PC, and never does it while a game runs.

use crate::controls::{Button, row};
use crate::store::{prefs, set_prefs};
use crate::{overlay, recorder, theme};
use gpui::prelude::*;
use gpui::*;
use std::ffi::c_void;
use std::time::Duration;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{PCWSTR, w};

const PAGE: &str = "https://github.com/crckndev/haymaker/releases/latest";
/// The first look waits until the window is there, and the next ones are hours apart.
const FIRST: Duration = Duration::from_secs(5);
const AGAIN: Duration = Duration::from_secs(6 * 3600);
const LATER: Duration = Duration::from_secs(10 * 60);
/// The answer is about 10 KB. Whatever is much longer is not from GitHub.
const LONGEST: usize = 1 << 20;

#[derive(Clone, Default, PartialEq)]
enum Known {
    #[default]
    Nothing,
    Looking,
    Newest,
    Newer(String),
    Failed,
}

#[derive(Default)]
pub struct News {
    known: Known,
    /// The version that a note was shown about, so there is only one.
    told: Option<String>,
    _watch: Option<Task<()>>,
}

struct Handle(Entity<News>);

impl Global for Handle {}

fn news(cx: &App) -> Entity<News> {
    cx.global::<Handle>().0.clone()
}

fn own() -> String {
    #[cfg(feature = "testing")]
    if let Ok(version) = std::env::var("HAYMAKER_VERSION") {
        return version;
    }
    env!("CARGO_PKG_VERSION").into()
}

pub fn install(cx: &mut App) {
    let entity = cx.new(|cx: &mut Context<News>| News {
        _watch: Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(FIRST).await;
            cx.update(ask_once);
            loop {
                let next = cx.update(|cx| {
                    let wanted = prefs(cx).window.updates == Some(true);
                    if !wanted || recorder::status(cx).is_playing() {
                        return LATER;
                    }
                    look(cx);
                    AGAIN
                });
                cx.background_executor().timer(next).await;
            }
        })),
        ..Default::default()
    });
    cx.set_global(Handle(entity));
}

/// Has a page follow changes of this.
pub fn observe<T: 'static>(cx: &mut Context<T>) {
    cx.observe(&news(cx), |_, _, cx| cx.notify()).detach();
}

/// Without a yes, nothing is ever sent. The question comes once.
fn ask_once(cx: &mut App) {
    if prefs(cx).window.updates.is_some() {
        return;
    }
    set_prefs(cx, |s| s.window.updates = Some(false));
    overlay::note_with(
        "bell-fill",
        "Should Haymaker tell you when there is a new version?",
        "Yes",
        |_, cx| {
            set_prefs(cx, |s| s.window.updates = Some(true));
            look(cx);
        },
        cx,
    );
}

fn look(cx: &mut App) {
    let entity = news(cx);
    if entity.read(cx).known == Known::Looking {
        return;
    }
    entity.update(cx, |news, cx| {
        news.known = Known::Looking;
        cx.notify();
    });
    let answer = cx.background_executor().spawn(async { latest() });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| {
            let known = match answer {
                None => Known::Failed,
                Some(version) if is_newer(&version, &own()) => Known::Newer(version),
                Some(_) => Known::Newest,
            };
            let news = entity.update(cx, |news, cx| {
                news.known = known.clone();
                cx.notify();
                match known {
                    Known::Newer(version) if news.told.as_ref() != Some(&version) => {
                        news.told = Some(version.clone());
                        Some(version)
                    }
                    _ => None,
                }
            });
            if let Some(version) = news {
                overlay::note_with(
                    "download-simple-fill",
                    format!("Haymaker {version} is out"),
                    "See what is new",
                    |_, cx| cx.open_url(PAGE),
                    cx,
                );
            }
        });
    })
    .detach();
}

/// The line about versions in the settings.
pub fn line(cx: &App) -> Div {
    let known = news(cx).read(cx).known.clone();
    let about = match &known {
        Known::Nothing => own(),
        Known::Looking => format!("{}. Looking for a newer one…", own()),
        Known::Newest => format!("{}, the newest one", own()),
        Known::Newer(version) => format!("You have {}, and {version} is out", own()),
        Known::Failed => format!("{}. GitHub could not be reached", own()),
    };
    let button = match known {
        Known::Newer(_) => Button::new("get-version", "Get it")
            .main()
            .after("arrow-square-out-bold")
            .on_click(|_, _, cx| cx.open_url(PAGE)),
        known => Button::new("look-version", "Check now")
            .icon("arrows-clockwise-bold")
            .off(known == Known::Looking)
            .on_click(|_, _, cx| look(cx)),
    };
    row(
        "Version",
        about,
        div().text_color(theme::text()).child(button),
    )
}

/// "0.10.1" is newer than "0.9". Anything that is not a plain version is not newer.
fn is_newer(version: &str, own: &str) -> bool {
    let numbers = |text: &str| -> Option<[u32; 3]> {
        let mut out = [0; 3];
        let mut parts = text.split('.');
        for place in &mut out {
            match parts.next() {
                Some(part) => *place = part.parse().ok()?,
                None => break,
            }
        }
        parts.next().is_none().then_some(out)
    };
    match (numbers(version), numbers(own)) {
        (Some(version), Some(own)) => version > own,
        _ => false,
    }
}

/// The number of the latest release.
fn latest() -> Option<String> {
    let answer = get(
        w!("api.github.com"),
        w!("/repos/crckndev/haymaker/releases/latest"),
    )?;
    version_in(&answer)
}

fn version_in(answer: &[u8]) -> Option<String> {
    let all: serde_json::Value = serde_json::from_slice(answer).ok()?;
    let version = all.get("tag_name")?.as_str()?.strip_prefix('v')?;
    // It is shown, so it has to look like a version.
    let plain = version.len() <= 20 && version.chars().all(|c| c.is_ascii_digit() || c == '.');
    (plain && !version.is_empty()).then(|| version.to_owned())
}

/// Closes what WinHTTP has opened.
struct Open(*mut c_void);

impl Open {
    fn new(handle: *mut c_void) -> Option<Self> {
        (!handle.is_null()).then_some(Self(handle))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// A page over HTTPS, with the proxy that Windows is set to.
fn get(host: PCWSTR, path: PCWSTR) -> Option<Vec<u8>> {
    unsafe {
        let session = Open::new(WinHttpOpen(
            w!("Haymaker"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            None,
            None,
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000).ok()?;
        let connection = Open::new(WinHttpConnect(session.0, host, 443, 0))?;
        let request = Open::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            path,
            None,
            None,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let (mut code, mut size) = (0u32, size_of::<u32>() as u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some((&raw mut code).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .ok()?;
        if code != 200 {
            return None;
        }
        let mut answer = Vec::new();
        let mut part = [0u8; 8192];
        loop {
            let mut count = 0;
            WinHttpReadData(
                request.0,
                part.as_mut_ptr().cast(),
                part.len() as u32,
                &mut count,
            )
            .ok()?;
            if count == 0 {
                return Some(answer);
            }
            answer.extend_from_slice(&part[..count as usize]);
            if answer.len() > LONGEST {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_newer, latest, version_in};

    #[test]
    fn newer_versions() {
        assert!(is_newer("0.10.0", "0.9.3"));
        assert!(is_newer("1.0", "0.9.3"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(!is_newer("1.0.0-beta", "0.2.0"));
        assert!(!is_newer("1.2.3.4", "0.2.0"));
        assert!(!is_newer("", "0.2.0"));
    }

    #[test]
    fn versions_in_answers() {
        let version = |text: &str| version_in(text.as_bytes());
        assert_eq!(version(r#"{"tag_name": "v0.3.0"}"#).unwrap(), "0.3.0");
        assert_eq!(version(r#"{"tag_name": "v1<b>"}"#), None);
        assert_eq!(version(r#"{"message": "limit reached"}"#), None);
        assert_eq!(version("<html>"), None);
    }

    #[test]
    #[ignore = "asks GitHub"]
    fn github_answers() {
        assert!(latest().is_some());
    }
}
