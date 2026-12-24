//! Emoji aliases, ported from emojis 0.1.5, `Text.Emoji`. Copyright John
//! MacFarlane (c) 2019. BSD-3-Clause, see `licenses/emojis.txt`.

use crate::emoji_data::{BY_ALIAS, FIRST_ALIAS};

/// The emoji for an alias such as `smile`.
pub fn from_alias(alias: &str) -> Option<&'static str> {
    BY_ALIAS.binary_search_by_key(&alias, |e| e.0).ok().map(|i| BY_ALIAS[i].1)
}

/// The first alias of an emoji.
pub fn alias_of(emoji: &str) -> Option<&'static str> {
    FIRST_ALIAS.binary_search_by_key(&emoji, |e| e.0).ok().map(|i| FIRST_ALIAS[i].1)
}

/// Replaces emoji in `text` by their first aliases.
pub fn replace_with_aliases(text: &str) -> String {
    /// Length of the longest emoji in characters.
    const LONGEST: usize = 8;
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let ends = rest.char_indices().map(|(i, c)| i + c.len_utf8()).take(LONGEST);
        // Only digits, `#` and `*` start an emoji among ASCII characters.
        let candidates = if c.is_ascii_alphabetic() || c == ' ' { Vec::new() } else { ends.collect() };
        let found = candidates.iter().rev().find_map(|&n| Some((alias_of(&rest[..n])?, n)));
        match found {
            Some((alias, n)) => {
                out.push_str(alias);
                rest = &rest[n..];
            }
            None => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}
