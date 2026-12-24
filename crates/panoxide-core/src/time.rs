//! Build time stamps, honouring `SOURCE_DATE_EPOCH`.

use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

static FROZEN: OnceLock<i64> = OnceLock::new();

/// Stops the clock of this process at `t`, as for conversions without access to the system.
pub fn freeze(t: i64) {
    let _ = FROZEN.set(t);
}

/// Seconds since 1970.
pub fn now() -> i64 {
    FROZEN
        .get()
        .copied()
        .unwrap_or_else(|| SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64))
}

/// Seconds since 1970: `SOURCE_DATE_EPOCH` if set to a number, otherwise the current time.
pub fn timestamp() -> i64 {
    let fixed = || std::env::var("SOURCE_DATE_EPOCH").ok()?.trim().parse().ok();
    if FROZEN.get().is_some() {
        now()
    } else {
        fixed().unwrap_or_else(now)
    }
}

/// Year, month and day in the local time zone.
#[cfg(unix)]
pub fn local_date(t: i64) -> (i64, u32, u32) {
    let time = t as libc::time_t;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both pointers are valid, and a zeroed `tm` is a valid value.
    let tm = unsafe {
        if libc::localtime_r(&time, tm.as_mut_ptr()).is_null() {
            let (y, m, d, ..) = civil(t);
            return (y, m, d);
        }
        tm.assume_init()
    };
    (i64::from(tm.tm_year) + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32)
}

#[cfg(not(unix))]
pub fn local_date(t: i64) -> (i64, u32, u32) {
    let (y, m, d, ..) = civil(t);
    (y, m, d)
}

/// Year, month, day, hour, minute and second in UTC.
pub fn civil(t: i64) -> (i64, u32, u32, u32, u32, u32) {
    let (days, secs) = (t.div_euclid(86400), t.rem_euclid(86400) as u32);
    // Years start in March here, so that leap days come last.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month as u32, (doy - (153 * mp + 2) / 5 + 1) as u32, secs / 3600, secs / 60 % 60, secs % 60)
}

/// `2023-11-14T22:13:20Z`
pub fn iso8601(t: i64) -> String {
    let (y, m, d, h, min, s) = civil(t);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}Z")
}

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

/// The date in `s` as `YYYY-MM-DD`, if it is written in one of the notations
/// that pandoc knows: `2020-01-05`, `01/05/2020`, `01/05/20`, `20200105`,
/// `202001`, `2020`, `January 5, 2020`, `Jan. 5, 2020`, `5 January 2020` or
/// `05 Jan 2020`. The year must be between 1601 and 9999.
pub fn normalize_date(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_lowercase();
    let number = |s: &str, widths: std::ops::RangeInclusive<usize>| {
        let valid = widths.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
        valid.then(|| s.parse::<u32>().ok()).flatten()
    };
    let month = |s: &str| MONTHS.iter().position(|m| *m == s).map(|i| i as u32 + 1);
    let short_month = |s: &str| MONTHS.iter().position(|m| m[..3] == *s).map(|i| i as u32 + 1);
    let fields = |sep: char| {
        let mut parts = s.split(sep);
        let fields = (parts.next()?, parts.next()?, parts.next()?);
        parts.next().is_none().then_some(fields)
    };
    let words: Vec<&str> = s.split_ascii_whitespace().collect();
    let (y, m, d) = if let Some((y, m, d)) = fields('-') {
        (number(y, 4..=4)?, number(m, 2..=2)?, number(d, 2..=2)?)
    } else if let Some((m, d, y)) = fields('/') {
        let year = match number(y, 2..=2) {
            Some(y) if y < 69 => 2000 + y,
            Some(y) => 1900 + y,
            None => number(y, 4..=4)?,
        };
        (year, number(m, 2..=2)?, number(d, 2..=2)?)
    } else if let [a, b, y] = words[..] {
        let y = number(y, 4..=4)?;
        if let Some(d) = b.strip_suffix(',') {
            (y, month(a).or_else(|| short_month(a.strip_suffix('.')?))?, number(d, 1..=2)?)
        } else {
            (y, month(b).or_else(|| short_month(b).filter(|_| a.len() == 2))?, number(a, 1..=2)?)
        }
    } else {
        let n = number(&s, 4..=8)?;
        match s.len() {
            4 => (n, 1, 1),
            6 => (n / 100, n % 100, 1),
            8 => (n / 10_000, n / 100 % 100, n % 100),
            _ => return None,
        }
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    let valid = (1601..=9999).contains(&y) && (1..=days).contains(&d);
    valid.then(|| format!("{y:04}-{m:02}-{d:02}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn date_notations() {
        let known = [
            "2020-01-05",
            "01/05/2020",
            "01/05/20",
            "20200105",
            "January 5, 2020",
            "JANUARY  05, 2020",
            "jan. 5, 2020",
            "5 January 2020",
            "05 Jan 2020",
        ];
        for s in known {
            assert_eq!(super::normalize_date(s).as_deref(), Some("2020-01-05"), "{s}");
        }
        assert_eq!(super::normalize_date("2019").as_deref(), Some("2019-01-01"));
        assert_eq!(super::normalize_date("201902").as_deref(), Some("2019-02-01"));
        assert_eq!(super::normalize_date("01/05/69").as_deref(), Some("1969-01-05"));
        let unknown = [
            "",
            "Jan 5, 2020",
            "5 Jan 2020",
            "January 5 2020",
            "2019-02-29",
            "2020-1-5",
            "1/5/2020",
            "13/05/2020",
            "1600",
            "1500-01-01",
            "20201",
            "2020-01-05T10:00:00Z",
            "May 2020",
            "01/05/202",
        ];
        for s in unknown {
            assert_eq!(super::normalize_date(s), None, "{s}");
        }
    }

    #[test]
    fn dates() {
        assert_eq!(super::iso8601(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(super::iso8601(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(super::iso8601(0), "1970-01-01T00:00:00Z");
    }
}
