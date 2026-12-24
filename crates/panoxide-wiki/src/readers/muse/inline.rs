//! Inline markup.

use super::block::{is_blank, Context, Reader};
use super::note_marker;
use crate::readers::common::builder::{self, attr, code, Inlines};
use crate::readers::common::chars::is_alnum;
use crate::readers::common::{notes, parse_error};
use panoxide_core::ast::*;
use panoxide_core::Error;

/// What to do at the end of a line outside of other inline elements.
#[derive(Clone, Copy)]
pub enum Lines<'c> {
    /// Stop.
    Single,
    /// Go on until the paragraph ends.
    Paragraph(&'c Context<'c>),
    /// Go on until a blank line or a line that starts with `#`.
    Directive,
}

/// What ends a sequence of inlines, besides the end of the paragraph.
#[derive(Clone, Copy, PartialEq)]
pub enum Until {
    End,
    /// `::` after the term of a definition list.
    Colons,
    /// This many bars between the cells of a table, from a position on.
    Bars(usize, usize),
    /// A run of `*` or `_`; also has the position where the content starts.
    Run(char, usize, usize),
    Text(&'static str),
}

pub struct InlineParser<'r, 'a, 'c> {
    r: &'r Reader<'a>,
    /// The document up to the end of the text to be parsed.
    s: &'a str,
    pub pos: usize,
    lines: Lines<'c>,
    depth: usize,
    /// Whether links and notes are recognized.
    links: bool,
    /// Text before this position is known not to have a closing `=`.
    no_code_before: usize,
    error: Option<(usize, &'static str)>,
}

impl<'r, 'a, 'c> InlineParser<'r, 'a, 'c> {
    pub fn new(r: &'r Reader<'a>, s: &'a str, pos: usize, lines: Lines<'c>) -> Self {
        InlineParser { r, s, pos, lines, depth: 0, links: true, no_code_before: 0, error: None }
    }

    /// The error for an element that has to be closed but is not.
    pub fn result(&self, out: Inlines) -> Result<Inlines, Error> {
        match self.error {
            Some((at, what)) => Err(parse_error(self.s, at, what)),
            None => Ok(out),
        }
    }

    pub fn rest(&self) -> &'a str {
        &self.s[self.pos..]
    }

    fn eat(&mut self, s: &str) -> bool {
        let ok = self.rest().starts_with(s);
        if ok {
            self.pos += s.len();
        }
        ok
    }

    fn prev(&self) -> Option<char> {
        self.s[..self.pos].chars().next_back()
    }

    pub fn inlines(&mut self, until: Until) -> Inlines {
        self.depth += 1;
        let mut out = Inlines::new();
        if self.at_line_start() {
            self.anchor(&mut out);
        }
        while let Some(c) = self.rest().chars().next() {
            if self.ends(until, c) {
                break;
            }
            if c == ' ' || c == '\n' {
                let start = self.pos;
                self.pos += self.rest().len() - self.rest().trim_start_matches(' ').len();
                if !self.rest().starts_with('\n') {
                    out.push(Inline::Space);
                } else if !self.next_line(&mut out) {
                    self.pos = start;
                    break;
                }
            } else {
                self.inline(c, &mut out);
            }
        }
        self.depth -= 1;
        out
    }

    fn at_line_start(&self) -> bool {
        self.pos == 0 || self.s[..self.pos].ends_with('\n')
    }

    fn ends(&self, until: Until, c: char) -> bool {
        let rest = self.rest();
        match until {
            Until::End => false,
            Until::Text(s) => rest.starts_with(s),
            Until::Colons => {
                let after = rest.strip_prefix("::");
                after.is_some_and(|r| r.starts_with([' ', '\n'])) && self.prev() != Some(':')
            }
            Until::Bars(n, from) => {
                c == '|'
                    && self.pos >= from
                    && self.prev().is_some_and(|c| c == ' ')
                    && rest.trim_start_matches('|').len() + n == rest.len()
                    && rest[n..].starts_with([' ', '\n'])
            }
            Until::Run(mark, n, from) => {
                c == mark
                    && self.pos > from
                    && !self.prev().is_some_and(char::is_whitespace)
                    && rest.len() >= n
                    && rest.as_bytes()[..n].iter().all(|b| *b == mark as u8)
                    && !rest[n..].starts_with(|c| is_alnum(c) || (c == mark && mark == '*'))
            }
        }
    }

    /// Moves from the end of a line to the next one if the text goes on there.
    fn next_line(&mut self, out: &mut Inlines) -> bool {
        let next = self.pos + 1;
        let line = &self.s[next..];
        if is_blank(line) {
            return false;
        }
        if self.depth == 1 {
            let goes_on = match self.lines {
                Lines::Single => false,
                Lines::Paragraph(context) => !self.r.ends_paragraph(next, context),
                Lines::Directive => !line.starts_with('#'),
            };
            if !goes_on {
                return false;
            }
        }
        out.push(Inline::SoftBreak);
        self.pos = next + line.len() - line.trim_start_matches(' ').len();
        if self.pos == next {
            self.anchor(out);
        }
        true
    }

    /// `#name` at the start of a line.
    fn anchor(&mut self, out: &mut Inlines) {
        if let Some(n) = anchor_name(self.rest()) {
            let name = &self.rest()[1..n];
            out.push(Inline::Span(attr(name, &[], &[]), Vec::new()));
            self.pos += n;
            self.pos += self.rest().len() - self.rest().trim_start_matches(' ').len();
        }
    }

    fn inline(&mut self, c: char, out: &mut Inlines) {
        let start = self.pos;
        let found = match c {
            '*' => {
                let run = self.rest().len() - self.rest().trim_start_matches('*').len();
                let found = if run <= 3 { self.run('*', run) } else { None };
                if found.is_none() {
                    self.pos = start + run;
                    return out.push_str(&self.s[start..self.pos]);
                }
                found.map(|ils| match run {
                    1 => Inline::Emph(ils),
                    2 => Inline::Strong(ils),
                    _ => Inline::Strong(vec![Inline::Emph(ils)]),
                })
            }
            '_' if !self.r.amuse => self.run('_', 1).map(Inline::Underline),
            '=' => self.code(),
            '~' if self.eat("~~") => return out.push_str("\u{a0}"),
            '<' if self.rest().starts_with("<<<") => self.direction("<<<", ">>>", "rtl"),
            '>' if self.rest().starts_with(">>>") => self.direction(">>>", "<<<", "ltr"),
            '<' => {
                if let Some(text) = self.verbatim() {
                    return out.push_text(text);
                }
                self.element()
            }
            '[' if self.links && self.rest().starts_with("[[") => self.link(),
            '[' | '{' if self.links => self.note(),
            _ => {
                let rest = self.rest();
                let first = c.len_utf8();
                let n = rest[first..].find([' ', '\n', '*', '_', '=', '~', '<', '>', '[', ']', '{', ':', '|']);
                self.pos += first + n.unwrap_or(rest.len() - first);
                return out.push_str(&self.s[start..self.pos]);
            }
        };
        match found {
            Some(x) => out.push(x),
            None => {
                self.pos = start + c.len_utf8();
                out.push_str(&self.s[start..self.pos]);
            }
        }
    }

    /// Text between runs of `n` marks.
    fn run(&mut self, mark: char, n: usize) -> Option<Vec<Inline>> {
        let start = self.pos;
        let after = &self.rest()[n..];
        if self.prev().is_some_and(is_alnum) || after.starts_with([' ', '\n']) {
            return None;
        }
        self.enclosed(start + n, Until::Run(mark, n, start + n), n)
    }

    /// Content from `from` up to the closing text, which has length `close`.
    fn enclosed(&mut self, from: usize, until: Until, close: usize) -> Option<Vec<Inline>> {
        let key = (from, self.links);
        if self.r.unclosed.borrow().contains(&key) {
            return None;
        }
        self.pos = from;
        let content = self.inlines(until);
        if self.rest().chars().next().is_some_and(|c| self.ends(until, c)) {
            self.pos += close;
            return Some(content.0);
        }
        self.r.unclosed.borrow_mut().insert(key);
        None
    }

    /// `=code=`
    fn code(&mut self) -> Option<Inline> {
        let rest = &self.rest()[1..];
        if self.prev().is_some_and(is_alnum) || rest.starts_with([' ', '\n']) || self.pos < self.no_code_before {
            return None;
        }
        let from = self.pos + 1;
        let mut prev = None;
        for (i, c) in rest.char_indices() {
            if c == '=' && prev.is_some_and(|p: char| !p.is_whitespace() && p != '=') {
                if rest[i + 1..].starts_with(is_alnum) {
                    return None;
                }
                self.pos = from + i + 1;
                return Some(code(&rest[..i]));
            }
            if c == '\n' && is_blank(&rest[i + 1..]) {
                self.no_code_before = from + i;
                return None;
            }
            prev = Some(c);
        }
        self.no_code_before = self.s.len();
        None
    }

    fn direction(&mut self, open: &str, close: &'static str, dir: &str) -> Option<Inline> {
        let content = self.enclosed(self.pos + open.len(), Until::Text(close), close.len())?;
        Some(Inline::Span(attr("", &[], &[("dir", dir)]), content))
    }

    /// The text up to the closing tag of `name`.
    fn raw(&mut self, from: usize, close: &str) -> Option<&'a str> {
        let Some(n) = self.s[from..].find(close) else {
            self.error.get_or_insert((self.s.len(), "end of input"));
            return None;
        };
        self.pos = from + n + close.len();
        Some(&self.s[from..from + n])
    }

    fn verbatim(&mut self) -> Option<&'a str> {
        let (name, _, n) = tag(self.rest())?;
        if name != "verbatim" {
            return None;
        }
        self.raw(self.pos + n, "</verbatim>")
    }

    fn element(&mut self) -> Option<Inline> {
        let (name, attrs, n) = tag(self.rest())?;
        let from = self.pos + n;
        let mut enclosed = |close: &'static str| self.enclosed(from, Until::Text(close), close.len());
        Some(match name {
            "em" => Inline::Emph(enclosed("</em>")?),
            "strong" => Inline::Strong(enclosed("</strong>")?),
            "del" => Inline::Strikeout(enclosed("</del>")?),
            "sup" => Inline::Superscript(enclosed("</sup>")?),
            "sub" => Inline::Subscript(enclosed("</sub>")?),
            "br" => {
                self.pos = from;
                Inline::LineBreak
            }
            "code" => code(self.raw(from, "</code>")?),
            "math" => Inline::Math(MathType::InlineMath, self.raw(from, "</math>")?.to_string()),
            "literal" => {
                let n = self.s[from..].find("</literal>")?;
                self.pos = from + n + "</literal>".len();
                Inline::RawInline(literal_format(&attrs).into(), self.s[from..from + n].to_string())
            }
            "class" => {
                let content = self.enclosed(from, Until::Text("</class>"), "</class>".len());
                if content.is_none() {
                    let next = self.pos + self.rest().find('\n').map_or(0, |n| n + 1);
                    let error = match self.s[next..].find('\n') {
                        Some(n) => (next + n + 1, "'\\n'"),
                        None => (self.s.len(), "end of input\nexpecting inline"),
                    };
                    self.error.get_or_insert(error);
                }
                let name = get(&attrs, "name").unwrap_or_default();
                Inline::Span(
                    Attr(String::new(), name.split_whitespace().map(str::to_string).collect(), Vec::new()),
                    content?,
                )
            }
            _ => return None,
        })
    }

    fn note(&mut self) -> Option<Inline> {
        let n = note_marker(self.rest())?;
        let marker = &self.rest()[..n];
        if !self.r.known.contains(marker) {
            return None;
        }
        self.pos += n;
        Some(notes::reference(marker))
    }

    /// `[[target]]` or `[[target][label]]`
    fn link(&mut self) -> Option<Inline> {
        let r = &self.rest()[2..];
        let n = r.find(']')?;
        let start = self.pos;
        let mut label = None;
        if r[n..].starts_with("]]") {
            self.pos += n + 4;
        } else {
            if !r[n..].starts_with("][") {
                return None;
            }
            self.links = false;
            self.pos += n + 4;
            let found = self.enclosed_label();
            self.links = true;
            if found.is_none() {
                self.pos = start;
            }
            label = Some(found?);
        }
        let target = &r[..n];
        if let Some(url) = target.strip_prefix("URL:") {
            return Some(builder::link(label.unwrap_or_else(|| Inlines::str(url).0), url, ""));
        }
        if let Some((url, a)) = image(target) {
            return Some(Inline::Image(a, label.unwrap_or_default(), Target(url.to_string(), String::new())));
        }
        Some(builder::link(label.unwrap_or_else(|| Inlines::str(target).0), target, ""))
    }

    /// The label of a link; a single closing bracket cannot be part of it.
    fn enclosed_label(&mut self) -> Option<Vec<Inline>> {
        let content = self.enclosed(self.pos, Until::Text("]"), 1)?;
        self.eat("]").then_some(content)
    }
}

pub fn anchor_name(s: &str) -> Option<usize> {
    let r = s.strip_prefix('#').filter(|r| r.starts_with(|c: char| c.is_ascii_alphabetic()))?;
    Some(1 + r.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(r.len()))
}

pub type Attributes<'a> = Vec<(&'a str, &'a str)>;

/// Name, attributes and length of the opening tag at the start of `s`.
pub fn tag(s: &str) -> Option<(&str, Attributes<'_>, usize)> {
    let r = s.strip_prefix('<')?;
    let n = r.find(|c: char| !c.is_ascii_alphanumeric()).filter(|n| *n > 0)?;
    let name = &r[..n];
    let mut rest = &r[n..];
    let mut attrs = Vec::new();
    while !rest.starts_with('>') {
        let r = rest.trim_start_matches(' ');
        let eq = r.find(|c: char| !c.is_ascii_alphanumeric()).filter(|n| *n > 0 && r.len() < rest.len())?;
        let v = r[eq..].strip_prefix("=\"")?;
        let end = v.find('"')?;
        attrs.push((&r[..eq], &v[..end]));
        rest = &v[end + 1..];
    }
    Some((name, attrs, s.len() - rest.len() + 1))
}

pub fn get<'a>(attrs: &Attributes<'a>, key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

pub fn literal_format<'a>(attrs: &Attributes<'a>) -> &'a str {
    get(attrs, "style").unwrap_or("html")
}

/// Splits the target of a link to an image, which may be followed by the
/// width in percent and a letter for the alignment.
fn image(target: &str) -> Option<(&str, Attr)> {
    [".eps", ".gif", ".jpeg", ".jpg", ".png", ".tiff"].iter().find_map(|ext| {
        let end = target.rfind(ext)? + ext.len();
        let options = &target[end..];
        let (rest, align) = match options.chars().next_back() {
            Some(c @ ('r' | 'l' | 'f')) => (&options[..options.len() - 1], Some(c)),
            _ => (options, None),
        };
        let rest = if align.is_some() { rest.trim_end_matches(' ') } else { rest };
        let number = rest.trim_start_matches(' ');
        let spaced =
            number.is_empty() == rest.is_empty() && (!rest.is_empty() || align.is_none() || options.starts_with(' '));
        if !number.bytes().all(|b| b.is_ascii_digit()) || !spaced || (!rest.is_empty() && !rest.starts_with(' ')) {
            return None;
        }
        let mut a = Attr::empty();
        let mut width = number;
        match align {
            Some('r') => a.1.push("align-right".into()),
            Some('l') => a.1.push("align-left".into()),
            Some(_) if number.is_empty() => width = "100",
            _ => {}
        }
        if !width.is_empty() {
            a.2.push(("width".into(), format!("{width}%")));
        }
        if align == Some('f') {
            a.2.push(("height".into(), "75%".into()));
        }
        Some((&target[..end], a))
    })
}
