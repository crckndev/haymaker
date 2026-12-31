//! Times the way people write them.

use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Globalization::*;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::core::PCWSTR;

/// For example "0:42" or "1:05:30".
pub fn length(ms: u32) -> String {
    let seconds = (ms + 500) / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// With tenths, for places in a video: "0:07.4"
pub fn precise(ms: u32) -> String {
    format!("{}.{}", length(ms / 1000 * 1000), ms / 100 % 10)
}

/// "1 clip", "7 clips"
pub fn count(number: usize, name: &str) -> String {
    let ending = if number == 1 { "" } else { "s" };
    format!("{} {name}{ending}", grouped(number))
}

/// "7", "1,204"
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// "30 s", "2 min", "1 min 30 s"
pub fn seconds(seconds: u32) -> String {
    match (seconds / 60, seconds % 60) {
        (0, seconds) => format!("{seconds} s"),
        (minutes, 0) => format!("{minutes} min"),
        (minutes, seconds) => format!("{minutes} min {seconds} s"),
    }
}

/// "38 MB", "1.4 GB", "2.1 TB"
pub fn bytes(bytes: u64) -> String {
    let mega = bytes as f64 / f64::from(1 << 20);
    if mega >= 1_048_576. {
        format!("{:.1} TB", mega / 1_048_576.)
    } else if mega >= 1024. {
        format!("{:.1} GB", mega / 1024.)
    } else if mega >= 10. || bytes == 0 {
        format!("{mega:.0} MB")
    } else {
        format!("{mega:.1} MB")
    }
}

/// A folder without the name of the user, and not too long.
pub fn short_path(path: &Path) -> String {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let inside = home.and_then(|home| path.strip_prefix(home).ok().map(Path::to_owned));
    inside.as_deref().unwrap_or(path).display().to_string()
}

/// The time of day today, otherwise the day as well. Follows the user's Windows settings.
pub fn when(unix: i64, now: i64) -> String {
    let (Some(then), Some(today)) = (local(unix), local(now)) else {
        return String::new();
    };
    let time = time_text(&then);
    match day_number(&today) - day_number(&then) {
        0 => time,
        1 => format!("yesterday {time}"),
        2..200 => format!("{} {time}", day_text(&then)),
        _ => format!(
            "{} {time}",
            date_text(&then, DATE_SHORTDATE, PCWSTR::null())
        ),
    }
}

fn local(unix: i64) -> Option<SYSTEMTIME> {
    let ticks = (unix + 11_644_473_600) as u64 * 10_000_000;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        FileTimeToSystemTime(&file, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(local)
}

/// Days since a fixed point, to count midnights between two dates.
fn day_number(t: &SYSTEMTIME) -> i64 {
    let (y, m) = if t.wMonth < 3 {
        (t.wYear - 1, t.wMonth + 12)
    } else {
        (t.wYear, t.wMonth)
    };
    let (y, m) = (i64::from(y), i64::from(m));
    365 * y + y / 4 - y / 100 + y / 400 + (153 * (m - 3) + 2) / 5 + i64::from(t.wDay)
}

fn time_text(t: &SYSTEMTIME) -> String {
    let mut text = [0u16; 40];
    let length = unsafe {
        GetTimeFormatEx(
            PCWSTR::null(),
            TIME_NOSECONDS,
            Some(t),
            PCWSTR::null(),
            Some(&mut text),
        )
    };
    String::from_utf16_lossy(&text[..(length.max(1) - 1) as usize])
}

/// For example "December 25", in the user's language and order.
fn day_text(t: &SYSTEMTIME) -> String {
    let mut format = [0u16; 80];
    unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SMONTHDAY, Some(&mut format)) };
    date_text(t, ENUM_DATE_FORMATS_FLAGS(0), PCWSTR(format.as_ptr()))
}

fn date_text(t: &SYSTEMTIME, flags: ENUM_DATE_FORMATS_FLAGS, format: PCWSTR) -> String {
    let mut text = [0u16; 80];
    let user = PCWSTR::null();
    let length = unsafe { GetDateFormatEx(user, flags, Some(t), format, Some(&mut text), None) };
    String::from_utf16_lossy(&text[..(length.max(1) - 1) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_lengths() {
        assert_eq!(length(42_000), "0:42");
        assert_eq!(length(9_600), "0:10");
        assert_eq!(length(3_930_000), "1:05:30");
    }

    #[test]
    fn writes_sizes_and_counts() {
        assert_eq!(
            [bytes(0), bytes(5 << 20), bytes(3 << 29), bytes(5 << 39)],
            ["0 MB", "5.0 MB", "1.5 GB", "2.5 TB"]
        );
        assert_eq!([count(1, "clip"), count(0, "clip")], ["1 clip", "0 clips"]);
        assert_eq!(seconds(90), "1 min 30 s");
        assert_eq!(count(1204, "clip"), "1,204 clips");
        assert_eq!(count(1_000_000, "clip"), "1,000,000 clips");
        assert_eq!([seconds(45), seconds(120)], ["45 s", "2 min"]);
    }

    #[test]
    fn counts_days_across_months_and_years() {
        let day = |year, month, day| {
            day_number(&SYSTEMTIME {
                wYear: year,
                wMonth: month,
                wDay: day,
                ..Default::default()
            })
        };
        assert_eq!(day(2027, 1, 1) - day(2026, 12, 31), 1);
        assert_eq!(day(2028, 3, 1) - day(2028, 2, 28), 2);
        assert_eq!(day(2026, 3, 1) - day(2026, 2, 28), 1);
    }

    #[test]
    fn names_the_day_only_when_needed() {
        let now = 1_800_000_000;
        assert!(when(now - 86_400, now).starts_with("yesterday "));
        // 1.8 billion seconds after 1970 is in January 2027.
        let older = when(now - 5 * 86_400, now);
        assert!(older.contains("10") && !older.contains("27"), "{older}");
        assert!(
            when(now - 400 * 86_400, now).contains("25"),
            "names the year"
        );
    }

    #[test]
    fn writes_tenths() {
        assert_eq!(precise(7_430), "0:07.4");
        assert_eq!(precise(59_960), "0:59.9");
        assert_eq!(precise(0), "0:00.0");
    }
}
