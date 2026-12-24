//! Dates in the notation of `strftime`.

use panoxide_core::time::civil;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Formats a UTC time given in seconds since 1970.
pub(super) fn format_time(t: i64, format: &str) -> String {
    let mut out = String::new();
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut spec = chars.next();
        let modifier = spec.filter(|m| "-_0^#".contains(*m));
        if modifier.is_some() {
            spec = chars.next();
        }
        match (spec, modifier) {
            (Some(c), Some('^')) => out.push_str(&field(t, c, None).to_uppercase()),
            (Some(c), Some('#')) => out.push_str(&field(t, c, None).to_lowercase()),
            (Some(c), m) => out.push_str(&field(t, c, m)),
            (None, _) => {}
        }
    }
    out
}

fn field(t: i64, c: char, pad: Option<char>) -> String {
    let (year, month, day, hour, minute, second) = civil(t);
    let days = t.div_euclid(86400);
    let weekday = (days + 4).rem_euclid(7);
    let monday_based = (weekday + 6) % 7;
    let leap = i64::from(year % 4 == 0 && year % 100 != 0 || year % 400 == 0);
    let before: i64 = [31, 28 + leap, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][..month as usize - 1].iter().sum();
    let yday = before + day as i64 - 1;
    let iso = || {
        // The week belongs to the year of its Thursday.
        let week = (yday - monday_based + 10) / 7;
        let weeks_in = |y: i64| {
            let p = |y: i64| (y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400)).rem_euclid(7);
            if p(y) == 4 || p(y - 1) == 3 {
                53
            } else {
                52
            }
        };
        match week {
            0 => (year - 1, weeks_in(year - 1)),
            53 if weeks_in(year) == 52 => (year + 1, 1),
            w => (year, w),
        }
    };
    let number = |n: i64, width: usize, default: char| match pad.unwrap_or(default) {
        '-' => n.to_string(),
        '_' => format!("{n:width$}"),
        _ => format!("{n:0width$}"),
    };
    let hour12 = (hour as i64 + 11) % 12 + 1;
    let recurse = |f: &str| format_time(t, f);
    match c {
        '%' => "%".into(),
        'n' => "\n".into(),
        't' => "\t".into(),
        'Y' => year.to_string(),
        'C' => number(year.div_euclid(100), 2, '0'),
        'y' => number(year.rem_euclid(100), 2, '0'),
        'm' => number(month as i64, 2, '0'),
        'd' => number(day as i64, 2, '0'),
        'e' => number(day as i64, 2, '_'),
        'j' => number(yday + 1, 3, '0'),
        'B' => MONTHS[month as usize - 1].into(),
        'b' | 'h' => MONTHS[month as usize - 1][..3].into(),
        'A' => DAYS[weekday as usize].into(),
        'a' => DAYS[weekday as usize][..3].into(),
        'u' => (monday_based + 1).to_string(),
        'w' => weekday.to_string(),
        'U' => number((yday + 7 - weekday) / 7, 2, '0'),
        'W' => number((yday + 7 - monday_based) / 7, 2, '0'),
        'V' => number(iso().1, 2, '0'),
        'G' => iso().0.to_string(),
        'g' => number(iso().0.rem_euclid(100), 2, '0'),
        'f' => number(iso().0.div_euclid(100), 2, '0'),
        'H' => number(hour as i64, 2, '0'),
        'k' => number(hour as i64, 2, '_'),
        'I' => number(hour12, 2, '0'),
        'l' => number(hour12, 2, '_'),
        'M' => number(minute as i64, 2, '0'),
        'S' => number(second as i64, 2, '0'),
        'p' => if hour < 12 { "AM" } else { "PM" }.into(),
        'P' => if hour < 12 { "am" } else { "pm" }.into(),
        's' => t.to_string(),
        'q' => "0".repeat(12),
        'z' => "+0000".into(),
        'Z' => "UTC".into(),
        'D' | 'x' => recurse("%m/%d/%y"),
        'F' => recurse("%Y-%m-%d"),
        'T' | 'X' => recurse("%H:%M:%S"),
        'R' => recurse("%H:%M"),
        'r' => recurse("%I:%M:%S %p"),
        'c' => recurse("%a %b %e %H:%M:%S UTC %Y"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::format_time;

    #[test]
    fn weeks_and_padding() {
        // 2021-01-03 05:06:07, a Sunday in the last ISO week of 2020.
        let t = 1_609_650_367;
        assert_eq!(format_time(t, "%F %G-W%V-%u %U %W %j"), "2021-01-03 2020-W53-7 01 00 003");
        assert_eq!(format_time(t, "%-d|%e|%_H|%l%P|%^b|%%"), "3| 3| 5| 5am|JAN|%");
    }
}
