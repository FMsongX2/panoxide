//! Escaping of text, code, URLs and labels.

use panoxide_core::util::is_alpha;
use std::borrow::Cow;
use std::cell::Cell;
use unicode_normalization::UnicodeNormalization;

/// How characters are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    Text,
    Code,
}

#[derive(Debug, Clone, Default)]
pub struct Escaper {
    /// Write quotation marks, dashes and ellipses as TeX ligatures and commands.
    pub smart: bool,
    /// Write accented letters and some symbols as commands.
    pub ascii: bool,
    /// Whether a zero-width non-joiner was written.
    pub joiner: Cell<bool>,
}

/// Space characters without the line and paragraph separators.
fn is_space(c: char) -> bool {
    c.is_whitespace() && !matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}')
}

impl Escaper {
    pub fn note_joiner(&self, s: &str) {
        if s.contains('\u{200C}') {
            self.joiner.set(true);
        }
    }

    pub fn escape(&self, context: Context, s: &str) -> String {
        self.note_joiner(s);
        let decompose = self.ascii && !s.is_ascii();
        let s: Cow<str> = if decompose { s.nfd().collect::<String>().into() } else { s.into() };
        let smart = self.smart && context == Context::Text;
        let accented = if decompose && context == Context::Text { self.accent_pairs(&s) } else { Vec::new() };
        let mut out = String::with_capacity(s.len() + 8);
        let mut chars = s.chars().enumerate().peekable();
        while let Some((i, c)) = chars.next() {
            if accented.get(i) == Some(&true) {
                let (_, mark) = chars.next().unwrap();
                out.push_str(accent(mark).unwrap());
                out.push('{');
                out.push_str(&self.escape(context, c.encode_utf8(&mut [0; 4])));
                out.push('}');
                continue;
            }
            // An accent command is not affected by what comes before it.
            let next = if accented.get(i + 1) == Some(&true) { Some('\\') } else { chars.peek().map(|&(_, c)| c) };
            if let Some(name) = self.command(context, c) {
                out.push_str(name);
                match next {
                    _ if context == Context::Code => out.push_str("{}"),
                    None => out.push_str("{}"),
                    // These are written as commands themselves.
                    Some('\u{A0}' | '\u{202F}') => {}
                    Some(n) if is_space(n) => out.push_str("{}"),
                    Some(n) if is_alpha(n) => out.push(' '),
                    Some(_) => {}
                }
                continue;
            }
            match c {
                '{' | '}' | '$' | '%' | '&' | '_' | '#' => {
                    out.push('\\');
                    out.push(c);
                }
                '[' => out.push_str("{[}"),
                ']' => out.push_str("{]}"),
                '^' => out.push_str("\\^{}"),
                ' ' if context == Context::Code => out.push_str("\\ "),
                '-' if matches!(next, Some('-')) || (smart && matches!(next, Some('\u{2013}' | '\u{2014}'))) => {
                    out.push_str("-\\/")
                }
                '!' | '?' if context == Context::Text && self.is_ligature_quote(next) => {
                    out.push(c);
                    out.push_str("{\\kern0pt}");
                }
                '\u{A0}' => out.push('~'),
                '\u{AD}' => out.push_str("\\-"),
                '\u{200B}' => out.push_str("\\hspace{0pt}"),
                '\u{202F}' => out.push_str("\\,"),
                '\u{2013}' if smart => out.push_str("--"),
                '\u{2014}' if smart => out.push_str("---"),
                '\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}' if smart => {
                    out.push_str(match c {
                        '\u{2018}' => "`",
                        '\u{2019}' => "'",
                        '\u{201C}' => "``",
                        _ => "''",
                    });
                    if matches!(next, Some('\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}' | '`')) {
                        out.push_str("\\,");
                    }
                }
                c => out.push(c),
            }
        }
        out
    }

    /// Marks the characters that are written together with the accent after them.
    /// Pairs are formed from the end, so in a run of accents the last one applies
    /// to the accent before it.
    fn accent_pairs(&self, s: &str) -> Vec<bool> {
        let chars: Vec<char> = s.chars().collect();
        let mut paired = vec![false; chars.len()];
        let is_quote = |c: char| self.smart && matches!(c, '\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}');
        for i in (0..chars.len().saturating_sub(1)).rev() {
            let c = chars[i];
            paired[i] = accent(chars[i + 1]).is_some()
                && !paired[i + 1]
                && !is_quote(c)
                && self.command(Context::Text, c).is_none();
        }
        paired
    }

    /// Whether `?` or `!` before this character would form a ligature.
    fn is_ligature_quote(&self, next: Option<char>) -> bool {
        self.smart && matches!(next, Some('`' | '\u{2018}' | '\u{201C}'))
    }

    /// The command for characters written as one.
    fn command(&self, context: Context, c: char) -> Option<&'static str> {
        Some(match c {
            '\\' => "\\textbackslash",
            '|' => "\\textbar",
            '<' => "\\textless",
            '>' => "\\textgreater",
            '~' => "\\textasciitilde",
            '\'' => "\\textquotesingle",
            '`' if context == Context::Code => "\\textasciigrave",
            '\u{2026}' if self.smart && context == Context::Text => "\\ldots",
            _ if !self.ascii || c.is_ascii() => return None,
            '£' => "\\pounds",
            '€' => "\\euro",
            '©' => "\\copyright",
            'Æ' => "\\AE",
            'æ' => "\\ae",
            'Ø' => "\\O",
            'ø' => "\\o",
            'ß' => "\\ss",
            'ı' => "\\i",
            'ȷ' => "\\j",
            'Ł' => "\\L",
            'ł' => "\\l",
            'Œ' => "\\OE",
            'œ' => "\\oe",
            _ => return None,
        })
    }
}

/// Command for a combining accent.
fn accent(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{300}' => "\\`",
        '\u{301}' => "\\'",
        '\u{302}' => "\\^",
        '\u{303}' => "\\~",
        '\u{304}' => "\\=",
        '\u{306}' => "\\u",
        '\u{307}' => "\\.",
        '\u{308}' => "\\\"",
        '\u{309}' => "\\h",
        '\u{30A}' => "\\r",
        '\u{30B}' => "\\H",
        '\u{30C}' => "\\v",
        '\u{30D}' => "\\|",
        '\u{30E}' => "\\U",
        '\u{30F}' => "\\G",
        '\u{311}' => "\\f",
        '\u{323}' => "\\d",
        '\u{327}' => "\\c",
        '\u{328}' => "\\k",
        '\u{331}' => "\\b",
        '\u{361}' => "\\t",
        _ => return None,
    })
}

/// A URL as an argument of `\href` or `\url`.
pub fn url(s: &str) -> String {
    encode(s, true)
}

/// Escapes characters that are special in TeX, and with `all` also others that
/// are not allowed in URLs.
fn encode(s: &str, all: bool) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '#' | '%' => {
                out.push('\\');
                out.push(c);
            }
            '\\' => out.push('/'),
            '{' | '}' | '|' | '^' | '[' | ']' | '`' => percent(c, &mut out),
            c if all && (matches!(c, '<' | '>' | '"') || is_space(c)) => percent(c, &mut out),
            c => out.push(c),
        }
    }
    out
}

fn percent(c: char, out: &mut String) {
    for b in c.encode_utf8(&mut [0; 4]).bytes() {
        out.push_str(&format!("\\%{b:02X}"));
    }
}

/// A file name as an argument of `\includegraphics`.
pub fn file_name(s: &str) -> String {
    encode(s, false)
}

/// An identifier as an argument of `\label` and `\hyperref`.
pub fn label(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in encode(s, false).chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '=' | ':' | ';' | '.') {
            out.push(c);
        } else {
            out.push_str(&format!("ux{:x}", c as u32));
        }
    }
    out
}
