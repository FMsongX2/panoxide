//! Text and formatting codes of Pod paragraphs.

use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline};
use panoxide_core::uri::named_entity;
use panoxide_core::util::{auto_identifier, stringify};
use panoxide_core::{Error, Result};
use std::collections::HashMap;

const MAX_DEPTH: usize = 200;

/// Where a run of inlines ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct End {
    /// Number of closing brackets, or 0 for the end of the paragraph.
    brackets: usize,
    /// Whether blanks come before the closing brackets.
    spaced: bool,
    /// Also ends (without being consumed) at one of these.
    bar: bool,
    slash: bool,
}

/// What ended a run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Closed,
    Bar,
    Slash,
}

struct Text<'a> {
    src: &'a [char],
    pos: usize,
    depth: usize,
    /// Results of codes by position, as they may be tried more than once.
    seen: HashMap<usize, Option<(Vec<Inline>, usize)>>,
}

/// The inlines of a paragraph.
pub fn parse(src: &[char]) -> Result<Vec<Inline>> {
    let mut text = Text { src, pos: 0, depth: 0, seen: HashMap::new() };
    Ok(text.run(End { brackets: 0, spaced: false, bar: false, slash: false })?.0)
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn unclosed<T>() -> Result<T> {
    Err(Error::Parse("unexpected end of paragraph in a Pod formatting code".into()))
}

impl Text<'_> {
    fn peek(&self) -> Option<char> {
        self.src.get(self.pos).copied()
    }

    /// The position after the closing brackets, if they are here.
    fn close(&self, end: End) -> Option<usize> {
        let mut i = self.pos;
        if end.brackets == 0 {
            return (i >= self.src.len()).then_some(i);
        }
        if end.spaced {
            while self.src.get(i).is_some_and(|c| is_blank(*c)) {
                i += 1;
            }
            if i == self.pos {
                return None;
            }
        }
        let brackets = self.src[i..].iter().take(end.brackets);
        (brackets.filter(|c| **c == '>').count() == end.brackets).then_some(i + end.brackets)
    }

    /// Inlines up to an end, which is consumed.
    fn run(&mut self, end: End) -> Result<(Vec<Inline>, Stop)> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Error::not_implemented("Pod formatting codes nested too deeply"));
        }
        let mut out = Vec::new();
        let stop = loop {
            if let Some(i) = self.close(end) {
                self.pos = i;
                break Stop::Closed;
            }
            let Some(c) = self.peek() else { return unclosed() };
            if end.bar && c == '|' {
                self.pos += 1;
                break Stop::Bar;
            }
            if end.slash && c == '/' {
                self.pos += 1;
                break Stop::Slash;
            }
            if c.is_whitespace() {
                let mut newline = false;
                while let Some(c) = self.peek().filter(|c| c.is_whitespace()) {
                    if self.close(end).is_some() {
                        break;
                    }
                    newline |= c == '\n';
                    self.pos += 1;
                }
                if end.spaced && newline && self.close(End { spaced: false, ..end }).is_some() {
                    return unclosed();
                }
                push_inline(&mut out, Inline::Space);
            } else if c.is_ascii_uppercase() && self.src.get(self.pos + 1) == Some(&'<') {
                let code = self.code(c)?;
                append_inlines(&mut out, code);
            } else {
                self.pos += 1;
                if let Some(Inline::Str(s)) = out.last_mut() {
                    s.push(c);
                } else {
                    out.push(Inline::Str(c.into()));
                }
            }
        };
        self.depth -= 1;
        Ok((out, stop))
    }

    fn code(&mut self, name: char) -> Result<Vec<Inline>> {
        if !"BCEFILSXZ".contains(name) {
            return Err(Error::Parse(format!("unknown Pod formatting code {name}")));
        }
        let start = self.pos;
        if let Some(seen) = self.seen.get(&start) {
            return match seen {
                Some((inlines, end)) => {
                    self.pos = *end;
                    Ok(inlines.clone())
                }
                None => unclosed(),
            };
        }
        let depth = self.depth;
        self.pos += 1;
        // Brackets followed by a blank need as many after a blank to close.
        let brackets = self.src[self.pos..].iter().take_while(|c| **c == '<').count();
        let mut result = unclosed();
        if self.src.get(self.pos + brackets).is_some_and(|c| is_blank(*c)) {
            self.pos += brackets;
            while self.peek().is_some_and(is_blank) {
                self.pos += 1;
            }
            result = self.contents(name, End { brackets, spaced: true, bar: false, slash: false });
        }
        if matches!(result, Err(Error::Parse(_))) {
            self.depth = depth;
            self.pos = start + 2;
            result = self.contents(name, End { brackets: 1, spaced: false, bar: false, slash: false });
        }
        match &result {
            Ok(inlines) => {
                self.seen.insert(start, Some((inlines.clone(), self.pos)));
            }
            Err(Error::Parse(_)) => {
                self.seen.insert(start, None);
            }
            Err(_) => {}
        }
        result
    }

    fn contents(&mut self, name: char, end: End) -> Result<Vec<Inline>> {
        if name == 'L' {
            return self.link(end);
        }
        let (inner, _) = self.run(end)?;
        Ok(match name {
            'B' => vec![Inline::Strong(inner)],
            'I' => vec![Inline::Emph(inner)],
            'C' => vec![Inline::Code(Attr::empty(), stringify(&inner))],
            'F' => vec![Inline::Span(Attr(String::new(), vec!["filename".into()], vec![]), inner)],
            'S' => inner,
            'E' => {
                let name = stringify(&inner);
                vec![Inline::Str(character(&name).unwrap_or_else(|| format!("E<{name}>")))]
            }
            _ => vec![],
        })
    }

    /// The target after a scheme, if there is one here.
    fn is_url(&self) -> bool {
        let rest = &self.src[self.pos..];
        let scheme = rest.iter().take_while(|c| c.is_ascii_alphanumeric()).count();
        scheme > 0 && rest.get(scheme) == Some(&':') && rest.get(scheme + 1) != Some(&':')
    }

    fn link(&mut self, end: End) -> Result<Vec<Inline>> {
        let start = self.pos;
        let text = match self.run(End { bar: true, ..end })? {
            (text, Stop::Bar) => Some(text),
            _ => {
                self.pos = start;
                None
            }
        };
        if self.is_url() {
            let (url, _) = self.run(end)?;
            if url.contains(&Inline::Space) {
                return unclosed();
            }
            let url = stringify(&url);
            let text = text.unwrap_or_else(|| vec![Inline::Str(url.clone())]);
            return Ok(vec![Inline::Link(Attr::empty(), text, Target(url, String::new()))]);
        }
        let (name, stop) = self.run(End { slash: true, ..end })?;
        let mut attr = Attr::empty();
        let mut url = String::new();
        let default = if stop == Stop::Slash {
            let (mut section, _) = self.run(end)?;
            if section.is_empty() {
                return unclosed();
            }
            unquote(&mut section);
            let title = stringify(&section);
            let mut text = vec![Inline::Quoted(QuoteType::DoubleQuote, section)];
            if name.is_empty() {
                let id = auto_identifier(&[Inline::Str(title)], false);
                url = format!("#{id}");
            } else {
                attr.2 = vec![("manual".into(), stringify(&name)), ("section".into(), title)];
                text.extend([Inline::Space, Inline::Str("in".into()), Inline::Space]);
                append_inlines(&mut text, name);
            }
            text
        } else {
            attr.2 = vec![("manual".into(), stringify(&name))];
            name
        };
        Ok(vec![Inline::Link(attr, text.unwrap_or(default), Target(url, String::new()))])
    }
}

/// Drops the quotes around a section name.
fn unquote(v: &mut Vec<Inline>) {
    let (Some(Inline::Str(first)), Some(Inline::Str(last))) = (v.first(), v.last()) else { return };
    let single = v.len() == 1;
    if !first.starts_with('"') || !last.ends_with('"') || (single && first.len() < 2) {
        return;
    }
    if let Some(Inline::Str(s)) = v.last_mut() {
        s.pop();
    }
    if let Some(Inline::Str(s)) = v.first_mut() {
        s.remove(0);
    }
    v.retain(|i| !matches!(i, Inline::Str(s) if s.is_empty()));
}

/// The character named in `E<...>`.
fn character(name: &str) -> Option<String> {
    let named = match name {
        "verbar" => "|",
        "sol" => "/",
        "lchevron" => "«",
        "rchevron" => "»",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.into());
    }
    let number = |s: &str, radix: u32| {
        let digits = !s.is_empty() && s.chars().all(|c| c.is_digit(radix));
        digits.then(|| u32::from_str_radix(s, radix).unwrap_or(u32::MAX))
    };
    let code = match name.strip_prefix("0x") {
        Some(hex) => number(hex, 16),
        None => name.strip_prefix('0').and_then(|octal| number(octal, 8)).or_else(|| number(name, 10)),
    };
    if let Some(code) = code {
        return Some(char::from_u32(code).filter(|c| *c != '\0').unwrap_or('\u{fffd}').into());
    }
    named_entity(name).or_else(|| named_entity(&format!("{name};"))).map(str::to_string)
}
