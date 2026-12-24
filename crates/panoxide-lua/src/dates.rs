//! Date normalization.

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

fn digits(s: &str, len: std::ops::RangeInclusive<usize>) -> Option<u32> {
    (len.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

fn month(s: &str, abbreviated: bool) -> Option<u32> {
    let s = s.to_lowercase();
    MONTHS.iter().position(|m| if abbreviated { m[..3] == s } else { *m == s }).map(|i| i as u32 + 1)
}

fn parse(s: &str) -> Option<(u32, u32, u32)> {
    let slashes: Vec<&str> = s.split('/').collect();
    if let [m, d, y] = slashes[..] {
        let year = match digits(y, 4..=4) {
            Some(y) => y,
            None => digits(y, 2..=2).map(|y| if y < 69 { 2000 + y } else { 1900 + y })?,
        };
        return Some((year, digits(m, 2..=2)?, digits(d, 2..=2)?));
    }
    let dashes: Vec<&str> = s.split('-').collect();
    if let [y, m, d] = dashes[..] {
        return Some((digits(y, 4..=4)?, digits(m, 2..=2)?, digits(d, 2..=2)?));
    }
    let words: Vec<&str> = s.split_whitespace().collect();
    if let [a, b, y] = words[..] {
        let year = digits(y, 4..=4)?;
        if let Some(d) = digits(a, 1..=2) {
            // `01 Jan 2020` or `1 January 2020`
            let m = month(b, false).or_else(|| if a.len() == 2 { month(b, true) } else { None })?;
            return Some((year, m, d));
        }
        // `Jan. 1, 2020` or `January 1, 2020`
        let d = digits(b.strip_suffix(',')?, 1..=2)?;
        let m = match a.strip_suffix('.') {
            Some(a) => month(a, true)?,
            None => month(a, false)?,
        };
        return Some((year, m, d));
    }
    if digits(s, 4..=8).is_none() || words.len() != 1 {
        return None;
    }
    match s.len() {
        8 => Some((s[..4].parse().ok()?, s[4..6].parse().ok()?, s[6..].parse().ok()?)),
        6 => Some((s[..4].parse().ok()?, s[4..].parse().ok()?, 1)),
        4 => Some((s.parse().ok()?, 1, 1)),
        _ => None,
    }
}

/// Converts common date formats to `YYYY-MM-DD`; `None` for anything else and
/// for years outside of 1601 to 9999.
pub fn normalize_date(s: &str) -> Option<String> {
    let (y, m, d) = parse(s.trim())?;
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let last = match m {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    ((1601..=9999).contains(&y) && (1..=last).contains(&d)).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

#[cfg(test)]
mod tests {
    use super::normalize_date as n;

    #[test]
    fn accepts_the_formats_pandoc_accepts() {
        for (s, want) in [
            ("01/02/2020", Some("2020-01-02")),
            ("12/31/68", Some("2068-12-31")),
            ("12/31/69", Some("1969-12-31")),
            ("1 Jan 2020", None),
            ("01 Jan 2020", Some("2020-01-01")),
            ("Jan. 1, 2020", Some("2020-01-01")),
            ("Jan 1, 2020", None),
            ("May 3, 2020", Some("2020-05-03")),
            ("202001", Some("2020-01-01")),
            ("2020-02-30", None),
            ("1600-01-01", None),
        ] {
            assert_eq!(n(s).as_deref(), want, "{s}");
        }
    }
}
