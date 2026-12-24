//! Escaping of text.

use crate::writer::{Variant, Writer};
use panoxide_core::ext::*;
use panoxide_core::uri::{decode_entity, to_ascii_references};
use panoxide_core::util::is_alnum;

impl Writer<'_> {
    /// Text of a `Str` in the output format.
    pub fn text(&self, s: &str) -> String {
        let text = match self.variant {
            Variant::Markua => return escape_markua(s),
            Variant::Plain if self.has(SMART) => {
                let mut out = String::with_capacity(s.len());
                s.chars().for_each(|c| push_straight(&mut out, c));
                out
            }
            Variant::Plain => s.to_string(),
            _ => self.escape(s),
        };
        if self.opts.ascii {
            to_ascii_references(&text).into_owned()
        } else {
            text
        }
    }

    fn escape(&self, s: &str) -> String {
        let ext = self.opts.extensions;
        let commonmark = self.variant == Variant::Commonmark;
        let smart = ext.has(SMART);
        let escape_angles = ext.has(ALL_SYMBOLS_ESCAPABLE) || commonmark;
        let mut out = String::with_capacity(s.len() + s.len() / 8);
        let mut prev = None;
        let mut i = 0;
        while let Some(c) = s[i..].chars().next() {
            let len = c.len_utf8();
            let rest = &s[i + len..];
            let next = rest.chars().next();
            let escaped = match c {
                '<' | '>' => {
                    out.push_str(match (escape_angles, c) {
                        (true, '<') => "\\<",
                        (true, _) => "\\>",
                        (false, '<') => "&lt;",
                        (false, _) => "&gt;",
                    });
                    prev = Some(c);
                    i += len;
                    continue;
                }
                '\\' => ext.has(RAW_TEX) || !next.is_some_and(is_alnum),
                '*' | '`' | '[' | ']' => true,
                '_' => {
                    !(ext.has(INTRAWORD_UNDERSCORES) || commonmark)
                        || !(prev.is_some_and(is_alnum) && next.is_some_and(is_alnum))
                }
                '!' if next == Some('[') => {
                    // The backslash before the exclamation mark is enough.
                    out.push_str("\\![");
                    prev = Some('[');
                    i += 2;
                    continue;
                }
                '&' => decode_entity(&s[i..]).is_some_and(|(_, n)| s.as_bytes()[i + n - 1] == b';'),
                '@' => {
                    ext.has(CITATIONS)
                        && !prev.is_some_and(|p| !p.is_whitespace())
                        && next.is_some_and(|n| n == '_' || n == '{' || is_alnum(n))
                }
                '#' if prev.is_none_or(char::is_whitespace) => {
                    !ext.has(SPACE_IN_ATX_HEADER)
                        || rest.trim_start_matches('#').chars().next().is_none_or(char::is_whitespace)
                }
                '|' => ext.has(PIPE_TABLES),
                '^' => ext.has(SUPERSCRIPT),
                '~' => ext.has(SUBSCRIPT) || (ext.has(STRIKEOUT) && next == Some('~')),
                '$' => ext.has(TEX_MATH_DOLLARS),
                '\'' | '"' => smart,
                '-' => smart && next == Some('-'),
                '=' => ext.has(MARK) && next == Some('='),
                '.' if smart && rest.starts_with("..") => {
                    out.push_str("\\...");
                    prev = Some('.');
                    i += 3;
                    continue;
                }
                ':' if ext.has(FENCED_DIVS) && rest.starts_with("::") => {
                    // All colons of the run are printed, but only three of them are consumed.
                    let n = s[i..].bytes().take_while(|&b| b == b':').count();
                    out.push('\\');
                    out.push_str(&s[i..i + n]);
                    prev = Some(':');
                    i += 3;
                    continue;
                }
                _ => false,
            };
            if escaped {
                out.push('\\');
            }
            if smart {
                push_straight(&mut out, c);
            } else {
                out.push(c);
            }
            prev = Some(c);
            i += len;
        }
        out
    }
}

/// Typographic characters as the ASCII sequences that `smart` readers expect.
fn push_straight(out: &mut String, c: char) {
    match c {
        '\u{2018}' | '\u{2019}' => out.push('\''),
        '\u{201C}' | '\u{201D}' => out.push('"'),
        '\u{2013}' => out.push_str("--"),
        '\u{2014}' => out.push_str("---"),
        '\u{2026}' => out.push_str("..."),
        c => out.push(c),
    }
}

/// Markua knows no backslash escapes; doubled markup characters are kept apart.
fn escape_markua(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '*' | '-' | '^' | '/' | ',') && chars.next_if_eq(&c).is_some() {
            out.push('~');
            out.push(c);
            out.push('~');
        }
        out.push(c);
    }
    out
}

/// Position of the characters to escape in a word that would start an ordered
/// list item: the opening parenthesis, if any, and the final delimiter.
pub fn list_marker(word: &str) -> Option<(bool, usize)> {
    list_marker_with(word, false)
}

/// Whether a word could start a list item if spaces followed as needed.
pub fn may_start_list(word: &str) -> bool {
    list_marker_with(word, true).is_some()
}

fn list_marker_with(word: &str, lax: bool) -> Option<(bool, usize)> {
    let open = word.starts_with('(');
    let body = &word[usize::from(open)..];
    let number = body.strip_suffix(['.', ')'])?;
    let is_marker = match number.strip_prefix('@') {
        Some(label) => !label.starts_with('-') && label.chars().all(|c| is_alnum(c) || matches!(c, '_' | '-')),
        None => {
            let mut chars = number.chars();
            let first = chars.next()?;
            let single = chars.next().is_none();
            if first.is_ascii_digit() {
                (lax || number.len() <= 9) && number.bytes().all(|b| b.is_ascii_digit())
            } else if single {
                // An initial such as `B.` needs two spaces to start a list.
                first == '#'
                    || (first.is_ascii_alphabetic() && (lax || !(first.is_ascii_uppercase() && body.ends_with('.'))))
            } else {
                is_roman(number)
            }
        }
    };
    is_marker.then_some((open, word.len() - 1))
}

/// Whether `s` is a roman numeral in one case. Signs may repeat (`iiii`).
fn is_roman(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    if s != lower && s != s.to_ascii_uppercase() {
        return false;
    }
    let mut rest = lower.trim_start_matches('m');
    for (nine, five, four, one) in [("cm", "d", "cd", 'c'), ("xc", "l", "xl", 'x'), ("ix", "v", "iv", 'i')] {
        for sign in [nine, five, four] {
            rest = rest.strip_prefix(sign).unwrap_or(rest);
        }
        rest = rest.trim_start_matches(one);
    }
    rest.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_list_markers() {
        for m in ["1.", "123456789)", "(a)", "(a.", "iv.", "iiii.", "B)", "#.", "(@)", "(@a-b)", "dcd."] {
            assert!(list_marker(m).is_some(), "{m}");
        }
        for m in ["A.", "(A.", "1234567890.", "ab.", "ic.", "vix.", "(@-)", "1", "(1", "1.a", "(@a.b)", ".", ")"] {
            assert!(list_marker(m).is_none(), "{m}");
        }
    }
}
