//! Character classes with the Unicode versions of the reference pandoc.

use crate::char_data::{NEWER_THAN_17, WORD};

fn in_ranges(table: &[(u32, u32)], c: char) -> bool {
    let c = c as u32;
    let i = table.partition_point(|r| r.1 < c);
    table.get(i).is_some_and(|r| r.0 <= c)
}

/// Letters, numbers and marks.
pub fn is_word_char(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric()
    } else {
        in_ranges(WORD, c)
    }
}

/// Like [`is_word_char`], for the older Unicode version pandoc uses in identifiers.
pub fn is_identifier_char(c: char) -> bool {
    is_word_char(c) && (c.is_ascii() || !in_ranges(NEWER_THAN_17, c))
}

/// Haskell's `isSpace`.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() && !matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Uppercase letters newer than the case mapping used by the reference.
pub fn keeps_case(c: char) -> bool {
    matches!(c, '\u{a7ce}' | '\u{a7d2}' | '\u{a7d4}' | '\u{16ea0}'..='\u{16eb8}')
}

/// Connector punctuation such as `_`.
pub fn is_connector(c: char) -> bool {
    matches!(
        c,
        '_' | '\u{203f}' | '\u{2040}' | '\u{2054}' | '\u{fe33}' | '\u{fe34}' | '\u{fe4d}'..='\u{fe4f}' | '\u{ff3f}'
    )
}

/// Appends the full lowercase mapping of `c`.
pub fn push_lowercase(c: char, out: &mut impl Extend<char>) {
    if keeps_case(c) {
        out.extend([c]);
    } else {
        out.extend(c.to_lowercase());
    }
}
