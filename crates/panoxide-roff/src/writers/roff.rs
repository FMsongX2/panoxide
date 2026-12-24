//! Escaping, fonts, sentence breaks and tables shared by the man and ms writers.

use super::groff_char::{GLYPHS, LONG_GLYPHS};
use panoxide_core::ast::{Alignment, Attr};
use panoxide_highlight::{first_line_number, SourceLine, Style, TokenStyle, TokenType};
use panoxide_layout::{after_break, literal, Doc};
use std::fmt::Write;

/// Characters that are special to groff, and typographic ones that every
/// output device can print under a glyph name.
fn special(c: char) -> Option<&'static str> {
    Some(match c {
        '"' => "\\(dq",
        '\'' => "\\(aq",
        '@' => "\\(at",
        '\\' => "\\(rs",
        '^' => "\\(ha",
        '`' => "\\(ga",
        '~' => "\\(ti",
        '\u{a0}' => "\\ ",
        '–' => "\\(en",
        '—' => "\\(em",
        '‘' => "\\(oq",
        '’' => "\\(cq",
        '“' => "\\(lq",
        '”' => "\\(rq",
        '…' => "\\&...",
        _ => return None,
    })
}

/// How text is escaped.
#[derive(Clone, Copy)]
pub struct Escape {
    /// Write hyphens as `\-`, so that they stay ASCII in man pages.
    pub hyphens: bool,
    /// Name all characters outside ASCII (`--ascii`).
    pub ascii: bool,
}

impl Escape {
    /// A period at the start of a line would begin a request; callers care
    /// about the first line, which may continue another one.
    pub fn text(self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            if c == '.' && out.ends_with('\n') {
                out.push_str("\\&.");
            } else if let Some(e) = special(c) {
                out.push_str(e);
            } else if c == '-' && self.hyphens {
                out.push_str("\\-");
            } else if c.is_ascii() || !self.ascii {
                out.push(c);
            } else if let Ok(i) = GLYPHS.binary_search_by_key(&c, |g| g.0) {
                let _ = write!(out, "\\({}", GLYPHS[i].1);
            } else if let Ok(i) = LONG_GLYPHS.binary_search_by_key(&c, |g| g.0) {
                let _ = write!(out, "\\C'{}'", LONG_GLYPHS[i].1);
            } else {
                let _ = write!(out, "\\C'u{:04X}'", c as u32);
            }
        }
        out
    }

    /// Text of an inline.
    pub fn inline(self, s: &str) -> Doc {
        let text = literal(&self.text(s));
        if s.starts_with('.') {
            after_break("\\&") + text
        } else {
            text
        }
    }
}

/// The font selected by the enclosing emphasis.
#[derive(Clone, Copy, Default)]
pub struct Font {
    pub code: bool,
    pub bold: bool,
    pub italic: bool,
    /// Within an ms heading, where the normal font is bold.
    pub heading: bool,
}

impl Font {
    pub fn select(self) -> &'static str {
        match (self.code, self.bold || self.heading, self.italic) {
            (false, false, false) => "\\f[R]",
            (false, false, true) => "\\f[I]",
            (false, true, false) => "\\f[B]",
            (false, true, true) => "\\f[BI]",
            (true, false, false) => "\\f[CR]",
            (true, false, true) => "\\f[CI]",
            (true, true, false) => "\\f[CB]",
            (true, true, true) => "\\f[CBI]",
        }
    }
}

/// groff ends sentences only at line ends, so a space after one becomes a newline.
pub fn break_sentences(d: Doc) -> Doc {
    let Doc::Concat(mut parts) = d else { return d };
    for i in 1..parts.len() {
        if !matches!(parts[i], Doc::BreakingSpace) {
            continue;
        }
        let before = if matches!(parts[i - 1], Doc::AfterBreak(_)) { i.checked_sub(2) } else { Some(i - 1) };
        if before.is_some_and(|b| matches!(&parts[b], Doc::Text(_, t) if ends_sentence(t))) {
            parts[i] = Doc::NewLine;
        }
    }
    Doc::Concat(parts)
}

fn ends_sentence(text: &str) -> bool {
    let t = text.strip_suffix([')', ']']).unwrap_or(text);
    let mut chars = t.chars().rev();
    match chars.next() {
        Some('!' | '?') => true,
        // A single capital letter is an initial.
        Some('.') => !(chars.next().is_some_and(char::is_uppercase) && chars.next().is_none()),
        _ => false,
    }
}

/// Drops line ends at the end of the body, where the template adds its own.
/// As in pandoc, three or more of them leave a blank line.
pub fn trim_end(d: Doc) -> Doc {
    match d {
        Doc::Concat(mut v) => {
            let text = v.iter().rposition(|d| !matches!(d, Doc::CarriageReturn)).map_or(0, |i| i + 1);
            let line_ends = v.len() - text;
            v.truncate(text);
            if line_ends > 2 {
                v.extend([Doc::CarriageReturn, Doc::NewLine]);
            }
            Doc::Concat(v)
        }
        d => d,
    }
}

/// Column letters of a tbl format line; widths are fractions of a 70n line.
/// `all_widths` writes widths of columns that have none, if others do.
pub fn column_formats(aligns: &[Alignment], widths: &[f64], all_widths: bool) -> Doc {
    let any = widths.iter().any(|w| *w > 0.0);
    let mut s = String::new();
    for (a, w) in aligns.iter().zip(widths) {
        if !s.is_empty() {
            s.push(' ');
        }
        s.push(match a {
            Alignment::AlignRight => 'r',
            Alignment::AlignCenter => 'c',
            Alignment::AlignLeft | Alignment::AlignDefault => 'l',
        });
        if any && (all_widths || *w > 0.0) {
            let _ = write!(s, "w({})", column_width(*w));
        }
    }
    s.push('.');
    literal(&s)
}

pub fn column_width(w: f64) -> String {
    fixed(70.0 * w, 1) + "n"
}

/// Tokens of code in a known language, or of any code with numbered lines.
pub fn tokenize(attr: &Attr, code: &str) -> Option<Vec<SourceLine>> {
    panoxide_highlight::tokenize(attr, code).or_else(|| {
        first_line_number(attr)?;
        Some(code.lines().map(|l| vec![(TokenType::Normal, l.to_string())]).collect())
    })
}

/// Appearance of a token class in a highlighting style.
pub fn token_style(style: &Style, t: TokenType) -> Option<&TokenStyle> {
    style.tokens.iter().find(|(k, _)| *k == t).map(|(_, s)| s)
}

/// Decimal notation rounded to `digits` places. Halves in the shortest
/// decimal form of `x` are rounded to the even digit.
pub fn fixed(x: f64, digits: usize) -> String {
    let s = format!("{:.digits$}", x.abs());
    let exact = x.abs().to_string();
    let half = exact.split_once('.').is_some_and(|(_, f)| f.len() == digits + 1 && f.ends_with('5'));
    if !half {
        return if x < 0.0 { format!("-{s}") } else { s };
    }
    let kept: String = exact[..exact.len() - 1].chars().filter(|c| *c != '.').collect();
    let n: u128 = kept.parse().unwrap_or(0);
    let n = n + n % 2;
    let width = digits + 1;
    let padded = format!("{n:0>width$}");
    let (whole, fraction) = padded.split_at(padded.len() - digits);
    let sign = if x < 0.0 { "-" } else { "" };
    if digits == 0 {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    }
}

#[cfg(test)]
mod tests {
    use super::fixed;

    #[test]
    fn halves_round_to_even() {
        for (x, digits, s) in [
            (0.125, 2, "0.12"),
            (0.175, 2, "0.18"),
            (0.005, 2, "0.00"),
            (8.75, 1, "8.8"),
            (26.25, 1, "26.2"),
            (2.5, 0, "2"),
        ] {
            assert_eq!(fixed(x, digits), s);
        }
        assert_eq!(fixed(70.0 * 0.135, 1), "9.5");
        assert_eq!(fixed(0.0, 2), "0.00");
    }
}
