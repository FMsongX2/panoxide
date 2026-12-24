//! Dates in metadata.

/// Year, month and day of a date in one of the usual formats.
pub(super) fn parse_date(s: &str) -> Option<(i64, u32, u32)> {
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let number = |s: &str, max_len: usize| {
        (!s.is_empty() && s.len() <= max_len && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<u32>().ok())?
    };
    let year = |s: &str| {
        let digits = s.strip_prefix('-').unwrap_or(s);
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<i64>().ok())?
    };
    let two = |s: &str| if s.len() == 2 { number(s, 2) } else { None };
    let month = |s: &str, short: bool| {
        let s = s.to_lowercase();
        MONTHS.iter().position(|m| if short { m[..3] == s } else { *m == s }).map(|i| i as u32 + 1)
    };
    let valid = |(y, m, d): (i64, u32, u32)| {
        let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
        let last = match m {
            2 => 28 + u32::from(leap),
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => return None,
        };
        (1..=last).contains(&d).then_some((y, m, d))
    };
    let s = s.trim();
    if let [m, d, y] = s.split('/').collect::<Vec<_>>()[..] {
        let y = y.trim();
        let century = two(y).map(|y| i64::from(y) + if y < 69 { 2000 } else { 1900 });
        return valid((century.or_else(|| year(y))?, two(m)?, two(d)?));
    }
    if let [a, b, y] = s.split_whitespace().collect::<Vec<_>>()[..] {
        let y = year(y)?;
        if let Some(d) = number(a, 2) {
            let m = month(b, false).or_else(|| if a.len() == 2 { month(b, true) } else { None })?;
            return valid((y, m, d));
        }
        let m = a.strip_suffix('.').map_or_else(|| month(a, false), |a| month(a, true))?;
        return valid((y, m, number(b.strip_suffix(',')?, 2)?));
    }
    if s.is_empty() || !s.is_ascii() {
        return None;
    }
    if let Some((rest, d)) = s.rsplit_once('-').filter(|(r, _)| r.len() > 1) {
        let (y, m) = rest.rsplit_once('-')?;
        return valid((year(y)?, two(m)?, two(d)?));
    }
    // Digits alone: the year gets what is left of day and month.
    let y = year(s)?;
    let tail = |from_end: usize| {
        let i = s.len().checked_sub(from_end).filter(|&i| i > 0)?;
        Some((year(&s[..i])?, two(&s[i..i + 2])?))
    };
    tail(4)
        .and_then(|(y, m)| valid((y, m, two(&s[s.len() - 2..])?)))
        .or_else(|| tail(2).and_then(|(y, m)| valid((y, m, 1))))
        .or(Some((y, 1, 1)))
}

/// A date in the format of RFC 822, which covers the years 1601 to 9999 here.
pub(super) fn rfc822(s: &str) -> Option<String> {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (year, month, day) = parse_date(s).filter(|(year, ..)| (1601..=9999).contains(year))?;
    // Years start in March here, so that leap days come last.
    let months = i64::from((month + 9) % 12);
    let y = year - i64::from(month < 3);
    let weekday = (y + y / 4 - y / 100 + y / 400 + (153 * months + 2) / 5 + i64::from(day) + 2) % 7;
    Some(format!("{}, {day:02} {} {year} 00:00:00 UTC", DAYS[weekday as usize], MONTHS[month as usize - 1]))
}
