//! Markers of ordered list items.

use panoxide_core::ast::{ListAttributes, ListNumberDelim, ListNumberStyle};

/// The marker of item number `n`, e.g. `3.`, `(iv)` or `C)`.
pub fn list_marker(n: i64, style: ListNumberStyle, delim: ListNumberDelim) -> String {
    let num = match style {
        ListNumberStyle::DefaultStyle | ListNumberStyle::Example | ListNumberStyle::Decimal => n.to_string(),
        ListNumberStyle::LowerAlpha => alpha(n, b'a'),
        ListNumberStyle::UpperAlpha => alpha(n, b'A'),
        ListNumberStyle::UpperRoman => roman(n),
        ListNumberStyle::LowerRoman => roman(n).to_lowercase(),
    };
    match delim {
        ListNumberDelim::DefaultDelim | ListNumberDelim::Period => num + ".",
        ListNumberDelim::OneParen => num + ")",
        ListNumberDelim::TwoParens => format!("({num})"),
    }
}

/// Markers for successive items of a list, without end.
pub fn list_markers(attrs: &ListAttributes) -> impl Iterator<Item = String> {
    let ListAttributes(mut start, style, delim) = *attrs;
    if matches!(style, ListNumberStyle::LowerAlpha | ListNumberStyle::UpperAlpha) {
        start = start.max(1);
    }
    (start..).map(move |n| list_marker(n, style, delim))
}

/// Letters repeat after 26 items.
fn alpha(n: i64, first: u8) -> String {
    ((first + (n - 1).rem_euclid(26) as u8) as char).to_string()
}

/// Uppercase roman numeral; `?` when out of range.
pub fn roman(mut n: i64) -> String {
    const DIGITS: &[(i64, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    if !(0..4000).contains(&n) {
        return "?".into();
    }
    let mut s = String::new();
    for &(v, d) in DIGITS {
        while n >= v {
            s.push_str(d);
            n -= v;
        }
    }
    s
}
