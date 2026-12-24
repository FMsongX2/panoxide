//! Dates, times and their display formats.
//!
//! The format language is ported from typst-hs 0.12 (module `Typst.Methods`).
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.

use super::value::{fail, Res};

/// Days since 1970-01-01 of a proleptic Gregorian date.
pub fn days(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

pub fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, doy - (153 * mp + 2) / 5 + 1)
}

pub fn month_length(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// 1 (Monday) to 7 (Sunday).
pub fn weekday(days: i64) -> i64 {
    (days + 3).rem_euclid(7) + 1
}

pub fn iso_date(days: i64) -> String {
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}")
}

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
const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

#[derive(Clone, Copy, PartialEq)]
enum Pad {
    Default,
    Zero,
    Space,
}

/// Formats a date and/or time; without a format the ISO form is used.
pub fn display(date: Option<i64>, time: Option<i64>, format: Option<&str>) -> Res<String> {
    let clock = |t: i64| format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60);
    let Some(format) = format else {
        return Ok(match (date, time) {
            (Some(d), Some(t)) => format!("{} {}", clock(t), iso_date(d)),
            (Some(d), None) => iso_date(d),
            (None, Some(t)) => clock(t),
            (None, None) => String::new(),
        });
    };
    let bad = || fail("Could not parse display format");
    let mut out = String::new();
    let mut rest = format;
    while let Some(c) = rest.chars().next() {
        if c != '[' {
            let end = rest.find('[').unwrap_or(rest.len());
            if date.is_some() || time.is_some() {
                out.push_str(&rest[..end]);
            }
            rest = &rest[end..];
            continue;
        }
        let Some(end) = rest.find(']') else { return bad() };
        let mut words = rest[1..end].split_whitespace();
        let name = words.next().filter(|n| n.chars().all(char::is_alphabetic));
        let Some(name) = name else { return bad() };
        let mut mods = Vec::new();
        for w in words {
            match w.split_once(':') {
                Some((k, v)) if v.chars().all(char::is_alphanumeric) => mods.push((k, v)),
                _ => return bad(),
            }
        }
        if date.is_some() || time.is_some() {
            out.push_str(&component(date, time, name, &mods));
        }
        rest = &rest[end + 1..];
    }
    Ok(out)
}

fn component(date: Option<i64>, time: Option<i64>, name: &str, mods: &[(&str, &str)]) -> String {
    let get = |k: &str| mods.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    let pad = match get("padding") {
        Some("zero") => Pad::Zero,
        Some("space") => Pad::Space,
        _ => Pad::Default,
    };
    // Default padding is zeros to the given width.
    let num = |n: i64, width: usize, pad: Pad| match pad {
        Pad::Space => format!("{n:>width$}"),
        _ => format!("{n:0width$}"),
    };
    let or_space = if pad == Pad::Zero { Pad::Zero } else { Pad::Space };
    // Components of a missing date or time vanish.
    let on_date = |f: &dyn Fn(i64) -> String| date.map(f).unwrap_or_default();
    let on_time = |f: &dyn Fn(i64) -> String| time.map(f).unwrap_or_default();
    match name {
        "year" => on_date(&|d| {
            let y = civil(d).0;
            match (get("repr"), pad) {
                (Some("last_two"), p) => num(y.rem_euclid(100), 2, p),
                (_, Pad::Default) => y.to_string(),
                (_, p) => num(y, 4, p),
            }
        }),
        "month" => on_date(&|d| {
            let m = civil(d).1;
            let long = MONTHS[(m - 1) as usize];
            match get("repr") {
                // Sic: typst-hs nests two format directives here.
                Some("numerical") => match pad {
                    Pad::Default => "%m".into(),
                    _ => format!("%{}%m", if pad == Pad::Zero { '0' } else { '_' }),
                },
                Some("long" | "short") => long[..3].into(),
                _ => num(m, 2, pad),
            }
        }),
        "day" => on_date(&|d| num(civil(d).2, 2, or_space)),
        "week_number" => on_date(&|d| {
            let year = civil(d).0;
            let jan1 = days(year, 1, 1);
            let week = match get("repr") {
                Some("sunday") => (d - jan1 + 7 - weekday(d) % 7) / 7,
                Some("monday") => (d - jan1 + 7 - (weekday(d) - 1)) / 7,
                _ => {
                    // The ISO week is that of its Thursday.
                    let thursday = d - weekday(d) + 4;
                    (thursday - days(civil(thursday).0, 1, 1)) / 7 + 1
                }
            };
            num(week, 2, pad)
        }),
        "weekday" => on_date(&|d| {
            let w = weekday(d);
            let long = WEEKDAYS[(w - 1) as usize];
            match get("repr") {
                Some("long") => long.into(),
                Some("short") => long[..3].into(),
                Some("sunday") => (w % 7).to_string(),
                Some("monday") => w.to_string(),
                _ => String::new(),
            }
        }),
        "hour" => on_time(&|t| {
            let h = t / 3600;
            let h = if get("hour") == Some("12") { (h + 11) % 12 + 1 } else { h };
            let p = if get("hour").is_some() { or_space } else { Pad::Space };
            num(h, 2, p)
        }),
        "period" => on_time(&|t| {
            let p = if t < 43_200 { "am" } else { "pm" };
            if get("case") == Some("lower") {
                p.into()
            } else {
                p.to_uppercase()
            }
        }),
        "minute" => on_time(&|t| num(t / 60 % 60, 2, Pad::Zero)),
        "second" => on_time(&|t| num(t % 60, 2, Pad::Zero)),
        _ => "?".into(),
    }
}
