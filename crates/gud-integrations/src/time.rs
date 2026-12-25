//! The times that hosts and trackers write. The models keep them as they came.

/// Seconds since 1970 of `2026-12-22T10:30:00Z`, also with parts of a second and
/// with an offset such as `+01:00` or Jira's `+0100`. None for anything else.
///
/// By hand on purpose: this is the only thing about dates that is needed.
pub fn epoch(text: &str) -> Option<i64> {
    let (date, rest) = text.split_once('T')?;
    let [year, month, day] = numbers(date, '-')?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let cut = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
    let (time, offset) = rest.split_at(cut);
    let [hours, minutes, seconds] = numbers(time.split('.').next()?, ':')?;
    if hours > 23 || minutes > 59 || seconds > 60 {
        return None;
    }
    let offset = match (offset.get(..1), offset.get(1..)) {
        (None, _) | (Some("Z"), Some("")) => 0,
        (Some("+"), Some(offset)) => offset_seconds(offset)?,
        (Some("-"), Some(offset)) => -offset_seconds(offset)?,
        _ => return None,
    };
    Some(days_from_civil(year, month, day) * 86_400 + hours * 3600 + minutes * 60 + seconds - offset)
}

/// Exactly so many, each short enough that nothing can overflow.
fn numbers<const N: usize>(text: &str, sign: char) -> Option<[i64; N]> {
    let number = |part: &str| {
        let is_one = (1..=4).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit());
        is_one.then(|| part.parse().ok()).flatten()
    };
    text.split(sign).map(number).collect::<Option<Vec<i64>>>()?.try_into().ok()
}

fn offset_seconds(offset: &str) -> Option<i64> {
    let digits = offset.replace(':', "");
    let [number] = numbers(&digits, ':')?;
    (digits.len() == 4).then_some((number / 100) * 3600 + (number % 100) * 60)
}

/// Days since 1970 in the calendar of today (`days_from_civil` by Hinnant).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_of_hosts_are_read() {
        // 2026-12-22 is day 355 of the year.
        assert_eq!(epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch("2000-01-01T00:00:00Z"), Some(10_957 * 86_400));
        assert_eq!(epoch("2026-12-22T00:00:00Z"), Some(1_797_897_600));
        assert_eq!(epoch("2026-12-22T10:30:00Z"), Some(1_797_935_400));
        assert_eq!(epoch("2026-12-22T10:30:00+01:00"), Some(1_797_931_800));
        assert_eq!(epoch("2026-12-22T10:30:00.123Z"), Some(1_797_935_400));
        assert_eq!(epoch("2026-12-22T10:30:00.123+0100"), Some(1_797_931_800));
        assert_eq!(epoch("2026-12-22T10:30:00-01:30"), Some(1_797_940_800));
        assert_eq!(epoch("2026-12-22T10:30:00"), Some(1_797_935_400));
    }

    #[test]
    fn nothing_else_is_a_time() {
        for text in [
            "not a date",
            "",
            "T",
            "2026-13-22T00:00:00Z",
            "2026-12-22T25:00:00Z",
            "2026-12-22",
            "2026-12-22T10:30Z",
            "2026-12-22T10:30:00Zz",
            "2026-12-22T10:30:00+1",
            "2026-12-22T10:30:00+\u{e9}1",
            "99999999999999999-01-01T00:00:00Z",
            "2026-01-01T00:00:00+9999999999999999:00",
        ] {
            assert_eq!(epoch(text), None, "{text}");
        }
    }
}
