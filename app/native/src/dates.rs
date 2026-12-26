//! When something was, in the words of the interface and the way Windows
//! writes dates for this user.

use std::ptr::null;

use gpui::{App, SharedString};
use gud_ui_core::Millis;
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::Globalization::{GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

use crate::app::{now, settings};
use crate::texts::texts;

/// `2h ago`, and from a month on the date. With the setting for it always the
/// date and the time. `seconds` since 1970.
pub fn when(seconds: i64, cx: &App) -> SharedString {
    if settings(cx).display.author_date == "absolute" {
        return date_and_time(seconds).into();
    }
    let ago = texts(cx).ago(now() / 1000 - seconds);
    ago.unwrap_or_else(|| date(seconds)).into()
}

/// The same for times of the program itself.
pub fn when_millis(at: Millis, cx: &App) -> SharedString {
    when(at.div_euclid(1000), cx)
}

/// For a tooltip.
pub fn date_and_time(seconds: i64) -> String {
    let time = local(seconds).map(|time| {
        written(|buffer, length| {
            // SAFETY: the length is that of the buffer. No locale and no
            // format mean those of the user.
            unsafe { GetTimeFormatEx(null(), 0, &time, null(), buffer, length) }
        })
    });
    let parts = [date(seconds), time.unwrap_or_default()];
    parts.join(" ").trim().to_owned()
}

/// The day alone.
pub fn date(seconds: i64) -> String {
    let Some(date) = local(seconds) else { return String::new() };
    written(|buffer, length| {
        // SAFETY: as above.
        unsafe { GetDateFormatEx(null(), DATE_SHORTDATE, &date, null(), buffer, length, null()) }
    })
}

fn written(write: impl FnOnce(*mut u16, i32) -> i32) -> String {
    let mut buffer = [0u16; 128];
    let length = write(buffer.as_mut_ptr(), buffer.len() as i32);
    // With the zero at the end.
    let length = usize::try_from(length).unwrap_or(0).saturating_sub(1);
    String::from_utf16_lossy(buffer.get(..length).unwrap_or_default())
}

/// In the time zone of the user, with the summer time of that day.
fn local(seconds: i64) -> Option<SYSTEMTIME> {
    /// From 1601, where Windows begins, to 1970.
    const BEFORE: i64 = 11_644_473_600;
    let ticks = u64::try_from(seconds.checked_add(BEFORE)?.checked_mul(10_000_000)?).ok()?;
    let ticks = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: all of them are ours; no time zone means that of the user.
    let worked = unsafe {
        FileTimeToSystemTime(&ticks, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) != 0
    };
    worked.then_some(local)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_those_of_the_calendar() {
        // Noon in 2001 is the same day nearly everywhere.
        let day = local(1_000_036_800).unwrap();
        assert_eq!((day.wYear, day.wMonth), (2001, 9));
        assert!([9, 10].contains(&day.wDay));
        assert!(date(1_000_036_800).contains("01"), "{}", date(1_000_036_800));
        let whole = date_and_time(1_000_036_800);
        assert!(whole.starts_with(&date(1_000_036_800)) && whole.contains(':'), "{whole}");
        assert!(local(1_720_000_000).unwrap().wHour < 24);
    }

    #[test]
    fn a_time_that_makes_no_sense_is_no_crash() {
        for seconds in [i64::MIN, i64::MAX, -20_000_000_000] {
            assert_eq!(date_and_time(seconds), "");
        }
    }
}
