//! `{#id .class key=value}` attributes.

use panoxide_core::ast::Attr;
use panoxide_core::uri::decode_entities;
use panoxide_core::util::is_alnum;

fn is_letter(c: char) -> bool {
    is_alnum(c) && c.is_alphabetic()
}

/// Length of an identifier: a run of alphanumerics and `-_:.`.
fn name_len(s: &str) -> usize {
    s.find(|c: char| !(is_alnum(c) || matches!(c, '-' | '_' | ':' | '.'))).unwrap_or(s.len())
}

/// Skips spaces and at most one newline (a blank line ends the attribute).
fn skip_ws(s: &str, mut i: usize) -> Option<usize> {
    let mut newline = false;
    loop {
        match s.as_bytes().get(i) {
            Some(b' ' | b'\t') => i += 1,
            Some(b'\n') if newline => return None,
            Some(b'\n') => {
                newline = true;
                i += 1;
            }
            _ => return Some(i),
        }
    }
}

/// A quoted value starting at `i` (at the quote): the raw text and the end offset.
fn quoted(s: &str, i: usize) -> Option<(String, usize)> {
    let q = s.as_bytes()[i] as char;
    let mut out = String::new();
    // The value cannot start with a space.
    if s[i + 1..].starts_with(char::is_whitespace) {
        return None;
    }
    let mut it = s[i + 1..].char_indices().peekable();
    while let Some((k, c)) = it.next() {
        match c {
            _ if c == q => return Some((decode_entities(&out).into_owned(), i + 1 + k + 1)),
            '\\' if it.peek().is_some_and(|p| p.1.is_ascii_punctuation()) => out.push(it.next()?.1),
            '\n' => {
                // A blank line ends the attributes.
                skip_ws(s, i + 1 + k)?;
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    None
}

/// Parses `{...}` at the start of `s`; returns the attributes and the length consumed.
pub fn parse_attributes(s: &str) -> Option<(Attr, usize)> {
    if !s.starts_with('{') {
        return None;
    }
    let mut attr = Attr::default();
    let mut i = 1;
    loop {
        i = skip_ws(s, i)?;
        let c = s[i..].chars().next()?;
        match c {
            '}' => return Some((attr, i + 1)),
            '#' => {
                let n = name_len(&s[i + 1..]);
                if n == 0 {
                    return None;
                }
                attr.0 = s[i + 1..i + 1 + n].to_string();
                i += 1 + n;
            }
            '.' => {
                let rest = &s[i + 1..];
                if !rest.starts_with(|c: char| is_letter(c) || c == '_' || c == '-') {
                    return None;
                }
                let n = name_len(rest);
                attr.1.push(rest[..n].to_string());
                i += 1 + n;
            }
            '-' => {
                attr.1.push("unnumbered".to_string());
                i += 1;
            }
            c if is_letter(c) || c == '_' || c == ':' => {
                let n = name_len(&s[i..]);
                if s.as_bytes().get(i + n) != Some(&b'=') {
                    return None;
                }
                let key = &s[i..i + n];
                i += n + 1;
                let value = match s.as_bytes().get(i) {
                    Some(b'"' | b'\'') => quoted(s, i),
                    _ => None,
                };
                let value = match value {
                    Some((v, end)) => {
                        i = end;
                        v
                    }
                    None => {
                        let mut v = String::new();
                        let mut it = s[i..].char_indices().peekable();
                        let mut end = s.len();
                        while let Some((k, c)) = it.next() {
                            match c {
                                '\\' if it.peek().is_some_and(|p| p.1.is_ascii_punctuation()) => v.push(it.next()?.1),
                                ' ' | '\t' | '\n' | '}' => {
                                    end = i + k;
                                    break;
                                }
                                _ => v.push(c),
                            }
                        }
                        i = end;
                        v
                    }
                };
                match key {
                    "id" => attr.0 = value,
                    "class" => attr.1.extend(value.split_whitespace().map(String::from)),
                    _ => attr.2.push((key.to_string(), value)),
                }
            }
            _ => return None,
        }
    }
}

/// Parses `{=format}` at the start of `s`.
pub fn parse_raw_attribute(s: &str) -> Option<(String, usize)> {
    let rest = s.strip_prefix('{')?;
    let lead = rest.len() - rest.trim_start_matches([' ', '\t']).len();
    let rest = rest[lead..].strip_prefix('=')?;
    let n = rest.find(|c: char| !(is_alnum(c) || c == '-' || c == '_')).unwrap_or(rest.len());
    if n == 0 {
        return None;
    }
    let tail = rest[n..].len() - rest[n..].trim_start_matches([' ', '\t']).len();
    rest[n + tail..].starts_with('}').then(|| (rest[..n].to_string(), 1 + lead + 1 + n + tail + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_with_quotes_and_shorthand() {
        let source = "{#i .c k=v k2=\"x \\\"y\" -} rest";
        let (a, n) = parse_attributes(source).unwrap();
        assert_eq!(a.0, "i");
        assert_eq!(a.1, ["c", "unnumbered"]);
        assert_eq!(a.2, [("k".into(), "v".into()), ("k2".into(), "x \"y".into())]);
        assert_eq!(&source[n..], " rest");
        assert!(parse_attributes("{.a/b}").is_none());
        assert!(parse_attributes("{.a\n\n.b}").is_none());
        assert_eq!(parse_raw_attribute("{=html}").unwrap().0, "html");
    }
}
