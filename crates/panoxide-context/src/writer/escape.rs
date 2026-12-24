//! Escaping of text, references and URLs.

pub fn text(s: &str, smart: bool) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '{' | '}' | '#' | '$' => {
                out.push('\\');
                out.push(c);
            }
            '\\' => out.push_str("\\letterbackslash{}"),
            '|' => out.push_str("\\letterbar{}"),
            '%' => out.push_str("\\letterpercent{}"),
            '~' => out.push_str("\\lettertilde{}"),
            '[' => out.push_str("{[}"),
            ']' => out.push_str("{]}"),
            '\u{A0}' => out.push('~'),
            '\u{2026}' => out.push_str("\\ldots{}"),
            '\u{2013}' if smart => out.push_str("--"),
            '\u{2014}' if smart => out.push_str("---"),
            '\u{2019}' if smart => out.push('\''),
            c => out.push(c),
        }
    }
    out
}

/// A name used as a reference, without characters that are special in options.
pub fn label(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '#' | '[' | ']' | '{' | '}' | ',' | '%' | '(' | ')' | '|' | '"' | '=') {
            out.push_str(&format!("ux{:x}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

pub fn url(s: &str) -> String {
    s.replace('#', "\\#").replace('%', "\\%")
}
