//! Character classes and case mappings with the semantics of GHC's `Data.Char` and `Data.Text`.

use crate::lang::Lang;
use unicode_general_category::{get_general_category, GeneralCategory as G};

pub fn is_upper(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_uppercase();
    }
    matches!(get_general_category(c), G::UppercaseLetter | G::TitlecaseLetter)
}

pub fn is_lower(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_lowercase();
    }
    get_general_category(c) == G::LowercaseLetter
}

pub fn is_letter(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphabetic();
    }
    matches!(
        get_general_category(c),
        G::UppercaseLetter | G::LowercaseLetter | G::TitlecaseLetter | G::ModifierLetter | G::OtherLetter
    )
}

pub fn is_alphanum(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    is_letter(c) || matches!(get_general_category(c), G::DecimalNumber | G::LetterNumber | G::OtherNumber)
}

pub fn is_punctuation(c: char) -> bool {
    matches!(
        get_general_category(c),
        G::ConnectorPunctuation
            | G::DashPunctuation
            | G::OpenPunctuation
            | G::ClosePunctuation
            | G::InitialPunctuation
            | G::FinalPunctuation
            | G::OtherPunctuation
    )
}

pub fn is_final_quote(c: char) -> bool {
    get_general_category(c) == G::FinalPunctuation
}

pub fn is_space(c: char) -> bool {
    if c.is_ascii() {
        return c == ' ' || ('\t'..='\r').contains(&c);
    }
    get_general_category(c) == G::SpaceSeparator
}

fn is_turkish(lang: Option<&Lang>) -> bool {
    lang.is_some_and(|l| l.language == "tr")
}

/// Uppercases without the context rules of `str::to_uppercase`.
pub fn to_upper(lang: Option<&Lang>, s: &str) -> String {
    let tr = is_turkish(lang);
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'i' if tr => out.push('İ'),
            c => out.extend(c.to_uppercase()),
        }
    }
    out
}

/// Lowercases character by character (no final sigma rule).
pub fn to_lower(lang: Option<&Lang>, s: &str) -> String {
    let tr = is_turkish(lang);
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'İ' if tr => out.push('i'),
            'I' if tr => out.push('ı'),
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// Full case folding.
pub fn fold_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
        } else if c == 'ı' {
            out.push(c);
        } else {
            for u in c.to_uppercase() {
                out.extend(u.to_lowercase());
            }
        }
    }
    out
}

/// Parses an optionally negative run of ASCII digits.
pub fn read_int(s: &str) -> Option<i64> {
    let digits = s.strip_prefix('-').unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

pub fn starts_with_space(s: &str) -> bool {
    s.chars().next().is_some_and(is_space)
}

pub fn ends_with_space(s: &str) -> bool {
    s.chars().next_back().is_some_and(is_space)
}
