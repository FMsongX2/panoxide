//! Numerals of ordered lists.

/// Value of a roman numeral written in a single case. Up to four equal digits
/// may follow each other.
pub fn roman(s: &str) -> Option<i64> {
    if s.is_empty() || (s.bytes().any(|b| b.is_ascii_uppercase()) && s.bytes().any(|b| b.is_ascii_lowercase())) {
        return None;
    }
    let upper = s.to_ascii_uppercase();
    let mut r = upper.trim_start_matches('M');
    let mut value = 1000 * (upper.len() - r.len()) as i64;
    for (nine, five, four, one, unit) in
        [("CM", 'D', "CD", b'C', 100), ("XC", 'L', "XL", b'X', 10), ("IX", 'V', "IV", b'I', 1)]
    {
        if let Some(rest) = r.strip_prefix(nine) {
            value += 9 * unit;
            r = rest;
        } else if let Some(rest) = r.strip_prefix(four) {
            value += 4 * unit;
            r = rest;
        } else {
            if let Some(rest) = r.strip_prefix(five) {
                value += 5 * unit;
                r = rest;
            }
            let n = r.bytes().take_while(|b| *b == one).count().min(4);
            value += n as i64 * unit;
            r = &r[n..];
        }
    }
    r.is_empty().then_some(value)
}
