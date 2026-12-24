//! Rendering of documents.
//!
//! Ported from doclayout 0.6.1 (`Text.DocLayout`).
//! Copyright (C) 2010-2019 John MacFarlane. License: BSD-3-Clause.

use crate::font::{write_link_escape, Font, Run};
use crate::width::{char_width, real_length, Measure};
use crate::{Doc, Line, StyleReq};
use std::rc::Rc;

/// Elements of a document with styles and links flattened into open/close tags.
enum Flat<'a> {
    Text(usize, &'a str),
    Block(usize, &'a [Line]),
    VFill(usize, &'a str),
    Prefixed(&'a str, Vec<Flat<'a>>),
    BeforeNonBlank(Vec<Flat<'a>>),
    Flush(Vec<Flat<'a>>),
    BreakingSpace,
    AfterBreak(&'a str),
    CarriageReturn,
    NewLine,
    BlankLines(usize),
    StyleOpen(StyleReq),
    StyleClose,
    LinkOpen(&'a str),
    LinkClose,
}

fn flatten<'a>(d: &'a Doc, out: &mut Vec<Flat<'a>>) {
    let inner = |d: &'a Doc| {
        let mut v = Vec::new();
        flatten(d, &mut v);
        (!v.is_empty()).then_some(v)
    };
    match d {
        Doc::Empty => {}
        Doc::Text(n, s) => out.push(Flat::Text(*n, s)),
        Doc::Block(n, ls) => out.push(Flat::Block(*n, ls)),
        Doc::VFill(n, s) => out.push(Flat::VFill(*n, s)),
        Doc::Prefixed(p, d) => out.extend(inner(d).map(|v| Flat::Prefixed(p, v))),
        Doc::BeforeNonBlank(d) => out.extend(inner(d).map(Flat::BeforeNonBlank)),
        Doc::Flush(d) => out.extend(inner(d).map(Flat::Flush)),
        Doc::BreakingSpace => out.push(Flat::BreakingSpace),
        Doc::AfterBreak(t) if t.is_empty() => {}
        Doc::AfterBreak(t) => out.push(Flat::AfterBreak(t)),
        Doc::CarriageReturn => out.push(Flat::CarriageReturn),
        Doc::NewLine => out.push(Flat::NewLine),
        Doc::BlankLines(n) => out.push(Flat::BlankLines(*n)),
        Doc::Concat(v) => v.iter().for_each(|d| flatten(d, out)),
        Doc::Styled(s, d) => {
            out.push(Flat::StyleOpen(*s));
            flatten(d, out);
            out.push(Flat::StyleClose);
        }
        Doc::Linked(l, d) => {
            out.push(Flat::LinkOpen(l));
            flatten(d, out);
            out.push(Flat::LinkClose);
        }
    }
}

/// Merges adjacent spacing elements in place.
fn normalize(items: &mut Vec<Flat>) {
    use Flat::*;
    let mut kept = 0;
    for i in 0..items.len() {
        if kept > 0 {
            let merged = match (&items[kept - 1], &items[i]) {
                (BlankLines(m), BlankLines(n)) => Some(BlankLines(*m.max(n))),
                (BlankLines(m), BreakingSpace | CarriageReturn | NewLine) => Some(BlankLines(*m)),
                (NewLine | CarriageReturn | BreakingSpace, BlankLines(m)) => Some(BlankLines(*m)),
                (NewLine, BreakingSpace | CarriageReturn) => Some(NewLine),
                (CarriageReturn, CarriageReturn | BreakingSpace) => Some(CarriageReturn),
                (BreakingSpace, CarriageReturn) => Some(CarriageReturn),
                (BreakingSpace, NewLine) => Some(NewLine),
                (BreakingSpace, BreakingSpace) => Some(BreakingSpace),
                _ => None,
            };
            if let Some(m) = merged {
                items[kept - 1] = m;
                continue;
            }
        }
        items.swap(kept, i);
        kept += 1;
    }
    items.truncate(kept);
    match items.last() {
        Some(NewLine | BlankLines(_)) => *items.last_mut().unwrap() = CarriageReturn,
        Some(BreakingSpace) => {
            items.pop();
        }
        _ => {}
    }
}

struct Renderer {
    out: Vec<Run>,
    column: usize,
    newlines: usize,
    width: Option<usize>,
    prefix: String,
    /// The prefix on otherwise empty lines.
    prefix_trimmed: String,
    prefix_len: usize,
    use_prefix: bool,
    fonts: Vec<Font>,
    link: Option<Rc<str>>,
    /// Nested links that were opened inside `link` and are ignored.
    ignored_links: usize,
}

impl Renderer {
    fn new(width: Option<usize>) -> Self {
        Renderer {
            out: Vec::new(),
            column: 0,
            newlines: 2,
            width,
            prefix: String::new(),
            prefix_trimmed: String::new(),
            prefix_len: 0,
            use_prefix: true,
            fonts: Vec::new(),
            link: None,
            ignored_links: 0,
        }
    }

    fn font(&self) -> Font {
        self.fonts.last().copied().unwrap_or_default()
    }

    fn push(&mut self, link: Option<Rc<str>>, font: Font, text: &str) {
        match self.out.last_mut() {
            Some(r) if r.font == font && r.link == link => r.text.push_str(text),
            _ if text.is_empty() => {}
            _ => self.out.push(Run { link, font, text: text.to_string() }),
        }
    }

    fn push_prefix(&mut self, trimmed: bool) {
        let p = std::mem::take(if trimmed { &mut self.prefix_trimmed } else { &mut self.prefix });
        self.push(None, Font::default(), &p);
        *(if trimmed { &mut self.prefix_trimmed } else { &mut self.prefix }) = p;
    }

    fn newline(&mut self) {
        if self.column == 0 && self.use_prefix && !self.prefix.is_empty() {
            self.push_prefix(true);
        }
        self.push(None, Font::default(), "\n");
        self.column = 0;
        self.newlines += 1;
    }

    /// Prints the prefix if this is the start of a line.
    fn begin_text(&mut self, plain: bool) {
        let no_prefix = !self.use_prefix || self.prefix.is_empty();
        if self.column == 0 && !(no_prefix && plain) {
            if !no_prefix {
                self.push_prefix(false);
            }
            self.column = self.prefix_len;
        }
    }

    fn text(&mut self, width: usize, s: &str) {
        let font = self.font();
        self.begin_text(font == Font::default());
        self.push(self.link.clone(), font, s);
        self.column += width;
        self.newlines = 0;
    }

    fn cooked(&mut self, width: usize, runs: &[Run]) {
        self.begin_text(true);
        for r in runs {
            self.push(r.link.clone(), r.font, &r.text);
        }
        self.column += width;
        self.newlines = 0;
    }

    fn list(&mut self, mut items: Vec<Flat>) {
        normalize(&mut items);
        let mut i = 0;
        while i < items.len() {
            let (head, rest) = items.split_at_mut(i + 1);
            match &mut head[i] {
                Flat::Prefixed(p, d) => {
                    let (p, d) = (*p, std::mem::take(d));
                    let (len, trimmed) = (self.prefix.len(), std::mem::take(&mut self.prefix_trimmed));
                    let old_len = self.prefix_len;
                    self.prefix.push_str(p);
                    self.prefix_trimmed = self.prefix.trim_end().to_string();
                    self.prefix_len = real_length(&self.prefix);
                    self.list(d);
                    self.prefix.truncate(len);
                    self.prefix_trimmed = trimmed;
                    self.prefix_len = old_len;
                }
                Flat::Flush(d) => {
                    let d = std::mem::take(d);
                    let old = std::mem::replace(&mut self.use_prefix, false);
                    self.list(d);
                    self.use_prefix = old;
                }
                Flat::BeforeNonBlank(d) => {
                    let next = rest.iter().find(|x| {
                        !matches!(x, Flat::LinkOpen(_) | Flat::LinkClose | Flat::StyleOpen(_) | Flat::StyleClose)
                    });
                    if next.is_some_and(|x| !starts_blank(x)) {
                        let d = std::mem::take(d);
                        self.list(d);
                    }
                }
                Flat::Text(w, s) => {
                    let (w, s) = (*w, *s);
                    self.text(w, s);
                }
                Flat::BreakingSpace => {
                    let off: usize = rest.iter().take_while(|x| !is_breakable(x)).map(offset_of).sum();
                    match self.width {
                        Some(l) if self.column + 1 + off > l => self.newline(),
                        _ if self.column > 0 => self.text(1, " "),
                        _ => {}
                    }
                }
                Flat::AfterBreak(t) => {
                    if self.newlines > 0 {
                        for (k, part) in t.split('\n').enumerate() {
                            if k > 0 {
                                self.newline();
                            }
                            if !part.is_empty() {
                                self.text(real_length(part), part);
                            }
                        }
                    }
                }
                Flat::CarriageReturn => {
                    if self.newlines == 0 {
                        self.newline();
                    }
                }
                Flat::NewLine => self.newline(),
                Flat::BlankLines(n) => {
                    let n = *n;
                    while self.newlines <= n {
                        self.newline();
                    }
                }
                Flat::StyleOpen(s) => {
                    let f = self.font().with(*s);
                    self.fonts.push(f);
                }
                Flat::StyleClose => {
                    self.fonts.pop();
                }
                Flat::LinkOpen(t) => {
                    if self.link.is_some() {
                        self.ignored_links += 1;
                    } else {
                        self.link = Some((*t).into());
                    }
                }
                Flat::LinkClose => {
                    if self.ignored_links > 0 {
                        self.ignored_links -= 1;
                    } else {
                        self.link = None;
                    }
                }
                Flat::Block(..) | Flat::VFill(..) => {
                    let n = rest.iter().take_while(|x| matches!(x, Flat::Block(..) | Flat::VFill(..))).count();
                    self.blocks(&items[i..=i + n]);
                    i += n;
                }
            }
            i += 1;
        }
    }

    /// Lays out adjacent blocks side by side.
    fn blocks(&mut self, blocks: &[Flat]) {
        let height = blocks.iter().map(|b| if let Flat::Block(_, ls) = b { ls.len() } else { 1 }).max().unwrap_or(1);
        let font = self.font();
        let mut lines: Vec<(usize, Line)> = vec![(0, Vec::new()); height];
        let mut total = 0;
        for b in blocks {
            let (w, fill) = match b {
                Flat::VFill(w, t) => (*w, Some(Run { link: self.link.clone(), font, text: t.to_string() })),
                Flat::Block(w, _) => (*w, None),
                _ => unreachable!("only blocks are passed"),
            };
            for (k, (len, line)) in lines.iter_mut().enumerate() {
                // Everything before this block is padded to its full width.
                if total > *len {
                    line.push(Run { link: None, font: Font::default(), text: " ".repeat(total - *len) });
                }
                *len = total;
                match (b, &fill) {
                    (_, Some(run)) => {
                        *len += real_length(&run.text);
                        line.push(run.clone());
                    }
                    (Flat::Block(_, ls), _) => {
                        if let Some(l) = ls.get(k) {
                            *len += line_length(l);
                            line.extend(l.iter().cloned());
                        }
                    }
                    _ => {}
                }
            }
            total += w;
        }
        let (old_prefix, old_len) = (self.prefix.len(), self.prefix_len);
        if self.column > self.prefix_len {
            let n = self.column - self.prefix_len;
            self.prefix.extend(std::iter::repeat_n(' ', n));
            self.prefix_len += n;
        }
        let mut first = true;
        for (_, line) in lines.iter().filter(|(_, l)| l.iter().any(|r| !r.text.is_empty())) {
            if !first && self.newlines == 0 {
                self.newline();
            }
            first = false;
            self.cooked(line_length(line), line);
        }
        self.prefix.truncate(old_prefix);
        self.prefix_len = old_len;
    }
}

fn is_breakable(x: &Flat) -> bool {
    matches!(x, Flat::BreakingSpace | Flat::CarriageReturn | Flat::NewLine | Flat::BlankLines(_))
}

fn offset_of(x: &Flat) -> usize {
    match x {
        Flat::Text(n, _) | Flat::Block(n, _) | Flat::VFill(n, _) => *n,
        Flat::BreakingSpace => 1,
        _ => 0,
    }
}

fn starts_blank(x: &Flat) -> bool {
    let blank = |s: &str| s.starts_with(char::is_whitespace);
    match x {
        Flat::Text(_, t) | Flat::AfterBreak(t) => blank(t),
        Flat::Block(n, ls) => {
            *n > 0 && ls.iter().all(|l| l.iter().find(|r| !r.text.is_empty()).is_some_and(|r| blank(&r.text)))
        }
        Flat::VFill(n, t) => *n > 0 && blank(t),
        Flat::BeforeNonBlank(v) | Flat::Prefixed(_, v) | Flat::Flush(v) => v.first().is_some_and(starts_blank),
        _ => true,
    }
}

fn line_length(l: &[Run]) -> usize {
    let mut m = Measure::new();
    for r in l {
        m.push_str(&r.text);
    }
    m.finish()
}

fn runs(doc: &Doc, width: Option<usize>) -> Vec<Run> {
    let mut items = Vec::new();
    flatten(doc, &mut items);
    let mut r = Renderer::new(width);
    r.list(items);
    r.out
}

pub fn plain(doc: &Doc, width: Option<usize>) -> String {
    let mut rs = runs(doc, width);
    if rs.len() == 1 {
        return rs.pop().unwrap().text;
    }
    rs.iter().map(|r| r.text.as_str()).collect()
}

pub fn ansi(doc: &Doc, width: Option<usize>) -> String {
    let mut out = String::new();
    let mut font = Font::default();
    let mut link: Option<Rc<str>> = None;
    for r in runs(doc, width) {
        if r.font != font {
            r.font.write_escape(&mut out);
            font = r.font;
        }
        if r.link != link {
            write_link_escape(r.link.as_deref(), &mut out);
            link = r.link;
        }
        out.push_str(&r.text);
    }
    Font::default().write_escape(&mut out);
    write_link_escape(None, &mut out);
    out
}

/// Renders `doc` to `width` columns; `pad` gives the left padding for a line of some length.
pub fn block(width: usize, doc: Doc, pad: fn(usize, usize) -> usize) -> Doc {
    let width = if width < 1 && !doc.is_empty() { 1 } else { width };
    let mut lines = chop(width, runs(&doc, Some(width)));
    for l in &mut lines {
        let n = pad(width, line_length(l));
        if n > 0 {
            l.insert(0, Run { link: None, font: Font::default(), text: " ".repeat(n) });
        }
    }
    Doc::Block(width, lines)
}

/// Splits into lines and breaks lines longer than `width`. Zero-width
/// characters stay with the character before them.
fn chop(width: usize, rs: Vec<Run>) -> Vec<Line> {
    let mut lines: Vec<Line> = vec![Vec::new()];
    for r in rs {
        for (i, part) in r.text.split('\n').enumerate() {
            if i > 0 {
                lines.push(Vec::new());
            }
            if !part.is_empty() {
                lines.last_mut().unwrap().push(Run { link: r.link.clone(), font: r.font, text: part.to_string() });
            }
        }
    }
    if lines.last().is_some_and(|l| line_length(l) == 0) {
        lines.pop();
    }
    let mut out = Vec::with_capacity(lines.len());
    for l in lines {
        if line_length(&l) <= width {
            out.push(l);
            continue;
        }
        let mut w = 0;
        let mut cur: Line = Vec::new();
        for r in l {
            let mut pending = String::new();
            for c in r.text.chars() {
                let cw = char_width(c);
                if w + cw > width && w > 0 {
                    if !pending.is_empty() {
                        cur.push(Run { text: std::mem::take(&mut pending), ..r.clone() });
                    }
                    out.push(std::mem::take(&mut cur));
                    w = 0;
                }
                pending.push(c);
                w += cw;
            }
            if !pending.is_empty() {
                cur.push(Run { text: pending, ..r });
            }
        }
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::*;

    #[test]
    fn upstream_examples() {
        assert_eq!(nest(3, literal("**thisIsGoingToBeTooLongAnyway**") + blankline()).offset(), 35);
        assert_eq!((literal("hello") + nest(2, literal("world"))).offset(), 10);
        assert_eq!((literal("aa") + nest(2, literal("bb") + cr() + "cc")).offset(), 4);
        assert_eq!(lblock(4, literal("hi there")).render(None), "hi t\nhere");
        assert_eq!(lblock(3, literal("abcdefg")).render(None), "abc\ndef\ng");
        assert_eq!(lblock(2, literal("ab\u{302}cd")).render(None), "ab\u{302}\ncd");
        assert!(lblock(4, bold(literal("hi there"))).render_ansi(None).contains("\x1b[1m"));
    }
}
