//! Inline markup inside a run of character data: whitespace, smart
//! punctuation, TeX math and raw TeX.

use panoxide_core::ast::{Inline, MathType, QuoteType};
use panoxide_core::builder::push_inline;
use panoxide_core::util::is_alnum;
use panoxide_core::{ext, ReaderOptions};
use std::collections::HashSet;

/// Innermost quotation the text is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum QuoteContext {
    #[default]
    None,
    Single,
    Double,
}

/// Which markup is recognized in text, derived from the reader's extensions.
#[derive(Debug, Clone, Copy)]
pub struct TextMarkup {
    smart: bool,
    raw_tex: bool,
    dollars: bool,
    single_backslash: bool,
    double_backslash: bool,
}

impl TextMarkup {
    pub fn new(opts: &ReaderOptions) -> Self {
        TextMarkup {
            smart: opts.has(ext::SMART),
            raw_tex: opts.has(ext::RAW_TEX),
            dollars: opts.has(ext::TEX_MATH_DOLLARS),
            single_backslash: opts.has(ext::TEX_MATH_SINGLE_BACKSLASH),
            double_backslash: opts.has(ext::TEX_MATH_DOUBLE_BACKSLASH),
        }
    }
}

/// Windows-1252 meaning of the C1 control range, which HTML in the wild relies on.
fn fix_control(c: char) -> char {
    const MAP: [char; 32] = [
        '€', '?', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '?', 'Ž', '?', '?', '‘', '’', '“', '”', '•',
        '–', '—', '˜', '™', 'š', '›', 'œ', '?', 'ž', 'Ÿ',
    ];
    match c {
        '\u{80}'..='\u{9f}' => MAP[c as usize - 0x80],
        c => c,
    }
}

/// Parses character data. With `pre`, spaces become no-break spaces and
/// newlines hard line breaks.
pub fn parse(s: &str, markup: TextMarkup, quotes: QuoteContext, pre: bool) -> Vec<Inline> {
    let last_close = |q: char, any: bool| {
        s.char_indices().rfind(|&(i, c)| c == q && (any || !s[i + 1..].starts_with(is_alnum))).map_or(0, |(i, _)| i + 1)
    };
    let mut p = Text {
        s,
        i: 0,
        m: markup,
        pre,
        quotes,
        after_str: false,
        failed: HashSet::new(),
        last_double: if markup.smart { last_close('"', true) } else { 0 },
        last_single: if markup.smart { last_close('\'', false) } else { 0 },
        last_dollar: if markup.dollars { last_close('$', true) } else { 0 },
    };
    let mut out = Vec::new();
    while p.inline(&mut out) {}
    out
}

struct Text<'a> {
    s: &'a str,
    i: usize,
    m: TextMarkup,
    pre: bool,
    quotes: QuoteContext,
    /// The previous inline was an ordinary word, so a quote here cannot open.
    after_str: bool,
    /// Quotes known to stay unclosed, by position and context.
    failed: HashSet<(usize, QuoteContext)>,
    /// End of the last character that could close each construct.
    last_double: usize,
    last_single: usize,
    last_dollar: usize,
}

const SPACES: [char; 4] = [' ', '\t', '\n', '\r'];
const SPECIAL: [char; 10] = [' ', '\t', '\n', '\r', '\'', '"', '-', '.', '$', '\\'];

impl<'a> Text<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    /// Parses one inline element; `false` at the end of the text.
    fn inline(&mut self, out: &mut Vec<Inline>) -> bool {
        let rest = self.rest();
        let Some(c) = rest.chars().next() else { return false };
        let after_str = std::mem::replace(&mut self.after_str, false);
        if self.pre && (c == '\n' || c == ' ') {
            self.i += 1;
            push_inline(out, if c == '\n' { Inline::LineBreak } else { Inline::Str("\u{a0}".into()) });
            return true;
        }
        if !self.pre && SPACES.contains(&c) {
            let end = rest.find(|c| !SPACES.contains(&c)).unwrap_or(rest.len());
            self.i += end;
            let brk = rest[..end].contains(['\n', '\r']);
            push_inline(out, if brk { Inline::SoftBreak } else { Inline::Space });
            return true;
        }
        if let Some((len, i)) = self.tex(rest, c) {
            self.i += len;
            push_inline(out, i);
            return true;
        }
        if self.m.smart {
            if let Some(i) = self.smart(rest, c, after_str) {
                push_inline(out, i);
                return true;
            }
        }
        let len = if SPECIAL.contains(&c) {
            1
        } else {
            self.after_str = true;
            rest.find(SPECIAL).unwrap_or(rest.len())
        };
        self.i += len;
        push_inline(out, Inline::Str(rest[..len].chars().map(fix_control).collect()));
        true
    }

    fn smart(&mut self, rest: &str, c: char, after_str: bool) -> Option<Inline> {
        let (len, text) = match c {
            '-' if rest.starts_with("---") => (3, "—"),
            '-' if rest.starts_with("--") => (2, "–"),
            '.' if rest.starts_with("...") => (3, "…"),
            '"' | '\'' => {
                let double = c == '"';
                let own = if double { QuoteContext::Double } else { QuoteContext::Single };
                let can_open =
                    self.quotes != own && !after_str && rest[1..].chars().next().is_some_and(|c| !SPACES.contains(&c));
                if can_open {
                    if let Some(content) = self.quoted(own) {
                        let kind = if double { QuoteType::DoubleQuote } else { QuoteType::SingleQuote };
                        return Some(Inline::Quoted(kind, content));
                    }
                }
                (
                    1,
                    if !double {
                        "’"
                    } else if can_open {
                        "“"
                    } else {
                        "”"
                    },
                )
            }
            _ => return None,
        };
        self.i += len;
        Some(Inline::Str(text.into()))
    }

    /// Content of a quotation starting at the quote character at `self.i`.
    fn quoted(&mut self, kind: QuoteContext) -> Option<Vec<Inline>> {
        let start = self.i;
        let double = kind == QuoteContext::Double;
        let last = if double { self.last_double } else { self.last_single };
        if last <= start + 1 || self.failed.contains(&(start, self.quotes)) {
            return None;
        }
        let outer = std::mem::replace(&mut self.quotes, kind);
        self.i += 1;
        let mut content = Vec::new();
        let closed = loop {
            let r = self.rest();
            if double && r.starts_with('"') {
                break true;
            }
            if !double && r.strip_prefix('\'').is_some_and(|t| !t.starts_with(is_alnum)) {
                break !content.is_empty();
            }
            if !self.inline(&mut content) {
                break false;
            }
        };
        self.quotes = outer;
        self.after_str = false;
        if closed {
            self.i += 1;
            Some(content)
        } else {
            self.i = start;
            self.failed.insert((start, outer));
            None
        }
    }

    /// Math or raw TeX at the start of `rest`, with its length.
    fn tex(&self, rest: &str, c: char) -> Option<(usize, Inline)> {
        let inline = |t: &str| Inline::Math(MathType::InlineMath, t.trim_matches(is_space).into());
        let display = |t: &str| Inline::Math(MathType::DisplayMath, t.trim_matches(is_space).into());
        match c {
            '$' if self.m.dollars => {
                if let Some(body) = rest.strip_prefix("$$") {
                    if self.last_dollar > self.i + 3 {
                        if let Some(n) = delimited(body, "$$").filter(|n| *n > 0) {
                            return Some((n + 4, display(&body[..n])));
                        }
                    }
                }
                if self.last_dollar <= self.i + 1 {
                    return None;
                }
                let n = dollar_math(&rest[1..])?;
                Some((n + 2, inline(&rest[1..1 + n])))
            }
            '\\' => {
                if self.m.raw_tex {
                    if let Some(n) = raw_tex(rest) {
                        return Some((n, Inline::RawInline("tex".into(), rest[..n].into())));
                    }
                }
                let slashes = [(self.m.single_backslash, "\\"), (self.m.double_backslash, "\\\\")];
                for (_, slash) in slashes.into_iter().filter(|(on, _)| *on) {
                    let Some(after) = rest.strip_prefix(slash) else { continue };
                    let skip = slash.len() + 1;
                    if let Some(body) = after.strip_prefix('(') {
                        if let Some(n) = delimited(body, &format!("{slash})")).filter(|n| *n > 0) {
                            return Some((n + 2 * skip, inline(&body[..n])));
                        }
                    } else if let Some(body) = after.strip_prefix('[') {
                        if let Some(n) = delimited(body, &format!("{slash}]")).filter(|n| *n > 0) {
                            return Some((n + 2 * skip, display(&body[..n])));
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }
}

fn is_space(c: char) -> bool {
    SPACES.contains(&c)
}

/// Length of the whitespace at the start of `s` unless it contains a blank line.
fn math_space(s: &str) -> Option<usize> {
    let n = s.find(|c| !is_space(c)).unwrap_or(s.len());
    (s[..n].matches('\n').count() < 2).then_some(n)
}

/// Length of a `{...}` or `[...]` group with balanced braces, escapes and comments.
fn group(s: &str, close: char) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0usize;
    let mut i = 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1 + s[i + 1..].chars().next()?.len_utf8(),
            b'%' => i += s[i..].find('\n')? + 1,
            c if c == close as u8 && depth == 0 => return Some(i + 1),
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth = depth.checked_sub(1)?;
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

/// Length of a comment with its line ending, unless a blank line follows.
fn math_comment(s: &str) -> Option<usize> {
    let n = s.find('\n')? + 1;
    let next = s[n..].trim_start_matches([' ', '\t', '\r']);
    (!next.starts_with('\n')).then_some(n)
}

/// Length of a `{...}` group without blank lines.
fn math_group(s: &str) -> Option<usize> {
    let n = group(s, '}')?;
    let mut newline = false;
    for c in s[..n].chars() {
        if c == '\n' && std::mem::replace(&mut newline, true) {
            return None;
        }
        newline &= is_space(c);
    }
    Some(n)
}

/// Length of the content of `$...$` whose opening dollar has been removed.
fn dollar_math(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.first().is_none_or(|c| is_space(*c as char) || *c == b'$') {
        return None;
    }
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'$' => return (!b.get(i + 1).is_some_and(u8::is_ascii_digit)).then_some(i),
            b'\\' => i += 1 + s[i + 1..].chars().next()?.len_utf8(),
            b'{' => i += math_group(&s[i..])?,
            b'%' => i += math_comment(&s[i..])?,
            c if is_space(c as char) => {
                i += math_space(&s[i..])?;
                if b.get(i) == Some(&b'$') {
                    return None;
                }
            }
            _ => i += 1,
        }
    }
    None
}

/// Length of math content up to `close`; blank lines end the
/// search. Delimiters inside braces and comments do not count.
fn delimited(s: &str, close: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if s[i..].starts_with(close) {
            return Some(i);
        }
        match b[i] {
            b'\\' => i += 1 + s[i + 1..].chars().next()?.len_utf8(),
            b'{' => i += math_group(&s[i..])?,
            b'%' => i += math_comment(&s[i..])?,
            c if is_space(c as char) => i += math_space(&s[i..])?,
            _ => i += s[i..].chars().next()?.len_utf8(),
        }
    }
    None
}

const MATH_ENVIRONMENTS: &[&str] = &[
    "align",
    "alignat",
    "displaymath",
    "dmath",
    "eqnarray",
    "equation",
    "flalign",
    "gather",
    "math",
    "multline",
    "subequations",
];

/// Length of raw TeX that MathJax would process: references and math environments.
fn raw_tex(s: &str) -> Option<usize> {
    if let Some(r) = s.strip_prefix("\\begin") {
        let after = r.trim_start_matches(is_space).strip_prefix('{')?;
        let name = &after[..after.find('}')?];
        if !MATH_ENVIRONMENTS.contains(&name.strip_suffix('*').unwrap_or(name)) {
            return None;
        }
        let body = &after[name.len() + 1..];
        let mut i = 0;
        while let Some(n) = body[i..].find(['\\', '%']) {
            i += n;
            if body[i..].starts_with('%') {
                i += body[i..].find('\n')? + 1;
                continue;
            }
            let end = body[i..]
                .strip_prefix("\\end")
                .and_then(|t| t.trim_start_matches(is_space).strip_prefix('{'))
                .and_then(|t| t.strip_prefix(name)?.strip_prefix('}'));
            if let Some(tail) = end {
                return Some(s.len() - tail.len());
            }
            i += 1 + body[i + 1..].chars().next()?.len_utf8();
        }
        return None;
    }
    if !s.starts_with("\\ref") && !s.starts_with("\\eqref") {
        return None;
    }
    let skip_blanks = |i: usize| i + s[i..].len() - s[i..].trim_start_matches([' ', '\t']).len();
    let mut i = 1 + s[1..].find(|c: char| !c.is_alphabetic()).unwrap_or(s.len() - 1);
    if s[i..].starts_with('*') {
        i += 1;
    }
    i = skip_blanks(i);
    while s[i..].starts_with('[') {
        i = skip_blanks(i + group(&s[i..], ']')?);
    }
    let next = i + math_space(&s[i..]).unwrap_or(0);
    match number(&s[next..]) {
        0 => {}
        n => i = next + n,
    }
    while s[i..].starts_with('{') {
        i += group(&s[i..], '}')?;
    }
    Some(i)
}

/// Length of a number or dimension, which can be an argument without braces, at
/// the start of `s`.
fn number(s: &str) -> usize {
    const UNITS: [&str; 11] = ["pt", "pc", "in", "bp", "cm", "mm", "dd", "cc", "sp", "ex", "em"];
    let digits = |i: usize| s[i..].bytes().take_while(u8::is_ascii_digit).count();
    let mut start = s.starts_with('=') as usize;
    start += s[start..].starts_with('-') as usize;
    let mut end = start + digits(start);
    if s[end..].starts_with('.') {
        let frac = digits(end + 1);
        if frac > 0 {
            end += 1 + frac;
        }
    }
    if end == start {
        return 0;
    }
    if s.get(end..end + 2).is_some_and(|u| UNITS.contains(&u)) {
        end += 2;
    }
    if s[end..].strip_prefix('.').unwrap_or(&s[end..]).starts_with(char::is_alphabetic) {
        0
    } else {
        end
    }
}
