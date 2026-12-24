//! Reads Creole 1.0.

use super::common::builder::{self, image, link, plain, row, Inlines};
use super::common::parser::P as Cursor;
use super::common::{in_file, parse_error, source, with_deep_stack};
use panoxide_core::ast::*;
use panoxide_core::builder::simple_cell;
use panoxide_core::uri::{escape_uri, scan_uri};
use panoxide_core::{Env, Input, ReaderOptions, Result};
use std::collections::HashMap;

/// Reads `creole`.
pub fn read_creole(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = source(input, opts);
    let result = with_deep_stack(|| {
        let mut p = P { c: Cursor::new(&text, ()), error: None, items: HashMap::new(), unclosed: HashMap::new() };
        let mut out = Vec::new();
        loop {
            p.c.blank_lines();
            if p.c.rest().trim().is_empty() || p.error.is_some() {
                break;
            }
            p.block(&mut out);
        }
        match p.error {
            Some((at, what)) => Err(parse_error(&text, at, what)),
            None => Ok(Pandoc::new(Meta::new(), out)),
        }
    });
    in_file(result, env)
}

struct P<'a> {
    c: Cursor<'a, ()>,
    /// Position of malformed markup that makes the document invalid.
    error: Option<(usize, &'static str)>,
    /// Whether a list item of some level starts at a position.
    items: HashMap<(usize, usize), bool>,
    /// Emphasis without an end, by position: its content and where it stops.
    unclosed: HashMap<usize, (Inlines, usize)>,
}

/// What ends the inlines of a block.
#[derive(Clone, Copy, PartialEq)]
enum Until {
    Paragraph,
    Item(usize),
    Cell,
    /// `**` or `//`
    Closing(&'static str),
}

fn is_special(c: char) -> bool {
    "\"'()<>[]{}|*/~\\".contains(c)
}

/// The rest of a line after spaces.
fn unindented(s: &str) -> &str {
    s.trim_start_matches([' ', '\t'])
}

fn first_line(s: &str) -> &str {
    s.split('\n').next().unwrap_or_default()
}

fn is_blank(s: &str) -> bool {
    first_line(s).trim_matches([' ', '\t']).is_empty()
}

/// Level and text of a heading.
fn heading(s: &str) -> Option<(i64, &str)> {
    let l = unindented(first_line(s));
    let rest = l.trim_start_matches('=');
    let level = l.len() - rest.len();
    if level == 0 || level > 6 {
        return None;
    }
    let text = unindented(rest).trim_end_matches([' ', '\t']).trim_end_matches('=').trim_end_matches([' ', '\t']);
    Some((level as i64, text))
}

fn is_rule(s: &str) -> bool {
    unindented(first_line(s)).trim_end_matches([' ', '\t']) == "----"
}

/// Content of a preformatted block and its length including the fences.
fn nowiki(s: &str) -> Option<(String, usize)> {
    let mut lines = s.split_inclusive('\n');
    let first = lines.next()?;
    if !first.starts_with("{{{") || !is_blank(&first[3..]) {
        return None;
    }
    let mut n = first.len();
    let mut out: Vec<&str> = Vec::new();
    for l in lines {
        n += l.len();
        let l = l.strip_suffix('\n').unwrap_or(l);
        if !out.is_empty() && l.trim_end_matches([' ', '\t']) == "}}}" {
            return Some((out.join("\n"), n));
        }
        // A space keeps braces from closing the block.
        let escaped = l.trim_start_matches(' ').starts_with("}}}") && l.starts_with(' ');
        out.push(if escaped { &l[1..] } else { l });
    }
    None
}

fn starts_table(s: &str) -> bool {
    unindented(first_line(s)).strip_prefix('|').is_some_and(|r| !is_blank(r))
}

impl P<'_> {
    fn block(&mut self, out: &mut Vec<Block>) {
        let rest = self.c.rest();
        if let Some((s, n)) = nowiki(rest) {
            self.c.pos += n;
            out.push(Block::CodeBlock(Attr::empty(), s));
        } else if let Some((level, text)) = heading(rest) {
            self.c.line();
            out.push(Block::Header(level, Attr::empty(), vec![Inline::Str(text.to_string())]));
        } else if is_rule(rest) {
            self.c.line();
            out.push(Block::HorizontalRule);
        } else if self.marker(self.c.pos, 1).is_some() {
            out.extend(self.list(1));
        } else if let Some(t) = starts_table(rest).then(|| self.table()).flatten() {
            out.push(t);
        } else {
            let ils = self.inlines(Until::Paragraph).trimmed();
            if !ils.is_empty() {
                out.push(Block::Para(ils.0));
            }
        }
    }

    /// The start of the next line if the cursor is at the end of one.
    fn next_line(&self) -> usize {
        self.c.pos + usize::from(self.c.looking_at("\n"))
    }

    /// The marker character and the position after a marker of `level`.
    fn marker(&self, pos: usize, level: usize) -> Option<(char, usize)> {
        let s = &self.c.s[pos..];
        let l = unindented(s);
        let c = l.chars().next().filter(|c| matches!(c, '*' | '#'))?;
        let after = l.trim_start_matches(c);
        (l.len() - after.len() == level).then(|| (c, pos + s.len() - after.len()))
    }

    /// Whether an item of `level` with some content starts at `pos`.
    fn item_starts(&mut self, pos: usize, level: usize) -> bool {
        if let Some(b) = self.items.get(&(pos, level)) {
            return *b;
        }
        let found = self.marker(pos, level).is_some_and(|(_, after)| {
            let s = &self.c.s[after..];
            let content = unindented(s);
            match content.strip_prefix('\n') {
                // The content may begin on the next line.
                Some(r) => !self.block_ends(self.c.s.len() - r.len(), Until::Item(level)),
                None => !content.is_empty(),
            }
        });
        self.items.insert((pos, level), found);
        found
    }

    /// Whether a block ends before the line starting at `pos`.
    fn block_ends(&mut self, pos: usize, until: Until) -> bool {
        let s = &self.c.s[pos..];
        if is_blank(s) || nowiki(s).is_some() {
            return true;
        }
        let levels = match until {
            Until::Closing(_) => return false,
            Until::Cell => return true,
            Until::Paragraph => 1,
            Until::Item(n) => n + 1,
        };
        heading(s).is_some() || is_rule(s) || self.table_follows(pos) || (1..=levels).any(|n| self.item_starts(pos, n))
    }

    fn table_follows(&mut self, pos: usize) -> bool {
        let s = &self.c.s[pos..];
        if !starts_table(s) {
            return false;
        }
        if !unindented(s).starts_with("|=") {
            return true;
        }
        // A heading row alone is not a table.
        let here = std::mem::replace(&mut self.c.pos, pos);
        let found = self.table().is_some();
        self.c.pos = here;
        found
    }

    fn list(&mut self, level: usize) -> Option<Block> {
        let (kind, _) = self.marker(self.c.pos, level)?;
        let mut items = Vec::new();
        let mut at = self.c.pos;
        while let Some((_, after)) = self.marker(at, level).filter(|m| m.0 == kind) {
            if !(self.item_starts(at, level) || items.is_empty()) {
                break;
            }
            self.c.pos = after;
            self.c.skip_spaces();
            let content = self.inlines(Until::Item(level));
            if content.is_empty() {
                self.error.get_or_insert((self.c.pos, "()"));
                return None;
            }
            let mut item = plain(content.trimmed());
            let next = self.next_line();
            if self.item_starts(next, level + 1) {
                self.c.pos = next;
                item.extend(self.list(level + 1));
            }
            items.push(item);
            at = self.next_line();
        }
        if items.is_empty() {
            return None;
        }
        Some(if kind == '*' {
            Block::BulletList(items)
        } else {
            let attrs = ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim);
            Block::OrderedList(attrs, items)
        })
    }

    fn table(&mut self) -> Option<Block> {
        let start = self.c.pos;
        let mut head = self.row("|=").into_iter().collect::<Vec<_>>();
        let mut body = Vec::new();
        while let Some(r) = self.row("|") {
            body.push(r);
        }
        if body.is_empty() {
            self.c.pos = start;
            return None;
        }
        let width = head.iter().chain(&body).map(|r: &Row| r.1.len()).max().unwrap_or(0);
        if head.is_empty() {
            head.push(row(Vec::new()));
        }
        Some(builder::simple_table(builder::default_specs(width), head, body))
    }

    /// A table row all of whose cells begin with `mark`.
    fn row(&mut self, mark: &str) -> Option<Row> {
        let start = self.c.pos;
        self.c.skip_spaces();
        let mut cells = Vec::new();
        while self.c.looking_at("|") {
            if is_blank(&self.c.rest()[1..]) {
                break;
            }
            if !self.c.eat(mark) {
                self.c.pos = start;
                return None;
            }
            let ils = self.inlines(Until::Cell);
            if mark == "|=" && (ils.is_empty() || (self.c.peek() != Some('|') && ils.0 == [Inline::Space])) {
                self.c.pos = start;
                return None;
            }
            cells.push(simple_cell(plain(ils.trimmed())));
        }
        if cells.is_empty() {
            self.c.pos = start;
            return None;
        }
        self.c.eat("|");
        self.c.line();
        Some(row(cells))
    }

    fn inlines(&mut self, until: Until) -> Inlines {
        let mut out = Inlines::new();
        while let Some(c) = self.c.peek() {
            if self.error.is_some() {
                break;
            }
            match (until, c) {
                (Until::Closing(s), _) if self.c.looking_at(s) && !out.is_empty() => break,
                (Until::Cell, '|') => break,
                (_, '\n') => {
                    if self.block_ends(self.c.pos + 1, until) {
                        break;
                    }
                    self.c.pos += 1;
                    out.push(Inline::Space);
                }
                _ => self.inline(c, &mut out),
            }
        }
        out
    }

    fn inline(&mut self, c: char, out: &mut Inlines) {
        if c == ' ' || c == '\t' {
            self.c.skip_spaces();
            if !self.c.at_end() {
                out.push(Inline::Space);
            }
            return;
        }
        if let Some((n, label)) = scan_uri(self.c.rest()) {
            let url = &self.c.rest()[..n];
            out.push(link(Inlines::str(label), escape_uri(url), ""));
            self.c.pos += n;
            return;
        }
        if !is_special(c) {
            out.push_str(self.c.take_while(|c| !(is_special(c) || matches!(c, ' ' | '\t' | '\n'))));
            return;
        }
        let found = match c {
            '*' if self.c.looking_at("**") => return self.emphasis("**", Inline::Strong, out),
            '/' if self.c.looking_at("//") => return self.emphasis("//", Inline::Emph, out),
            '\\' if self.c.eat("\\\\") => Some(Inline::LineBreak),
            '~' => {
                self.c.pos += 1;
                if let Some((n, _)) = scan_uri(self.c.rest()) {
                    out.push_str(&self.c.rest()[..n]);
                    self.c.pos += n;
                } else {
                    let start = self.c.pos;
                    match self.c.eat_if(|c| !c.is_whitespace()) {
                        Some(_) => out.push_str(&self.c.s[start..self.c.pos]),
                        None => out.push_str("~"),
                    }
                }
                return;
            }
            '{' if self.c.looking_at("{{{") => {
                let rest = &self.c.rest()[3..];
                let end = rest.find("}}}").unwrap_or(rest.len());
                let line = rest.find('\n').unwrap_or(rest.len());
                if line < end || end == rest.len() {
                    self.error.get_or_insert((self.c.pos + 3 + line, "'\\n'"));
                    return;
                }
                // Further braces belong to the content.
                let extra = rest[end + 3..].bytes().take_while(|b| *b == b'}').count();
                self.c.pos += 3 + end + extra + 3;
                Some(builder::code(&rest[..end + extra]))
            }
            '{' => self.image(),
            '[' => self.link(),
            '<' if self.c.looking_at("<<<") => {
                if self.c.until(">>>").is_some() {
                    return;
                }
                None
            }
            _ => None,
        };
        match found {
            Some(x) => out.push(x),
            None => {
                self.c.pos += 1;
                out.push_str(c.encode_utf8(&mut [0; 4]));
            }
        }
    }

    /// Emphasis up to `delim` or, failing that, up to the end of the block.
    fn emphasis(&mut self, delim: &'static str, build: fn(Vec<Inline>) -> Inline, out: &mut Inlines) {
        let start = self.c.pos;
        if let Some((content, end)) = self.unclosed.get(&start) {
            self.c.pos = *end;
            out.append(content.clone());
            return;
        }
        self.c.eat(delim);
        let mut content = self.inlines(Until::Closing(delim));
        if content.is_empty() {
            out.push_str(delim);
            return;
        }
        let closed = self.c.eat(delim);
        if !closed {
            self.c.pos = start + delim.len();
            content = self.inlines(Until::Paragraph);
        }
        let blank = content.0.iter().all(|i| *i == Inline::Space);
        let found = if closed || !blank { build(content.0).into() } else { Inlines::str(delim) };
        if !closed {
            self.unclosed.insert(start, (found.clone(), self.c.pos));
        }
        out.append(found);
    }

    fn image(&mut self) -> Option<Inline> {
        let (s, n) = delimited(self.c.rest(), "{{", '}')?;
        self.c.pos += n;
        let (url, alt) = s.split_once('|').unwrap_or((s, ""));
        Some(image(Inlines::str(alt), url, ""))
    }

    fn link(&mut self) -> Option<Inline> {
        let start = self.c.pos;
        let rest = self.c.rest();
        // The label may be an image, which can contain a bar itself.
        if let Some(bar) = rest.starts_with("[[").then(|| rest.find(['|', ']', '\n'])).flatten() {
            if rest[bar..].starts_with("|{{") {
                self.c.pos += bar + 1;
                if let Some(img) = self.image() {
                    if self.c.eat("]]") {
                        return Some(link(vec![img], &rest[2..bar], ""));
                    }
                    self.c.pos = start;
                    return None;
                }
                self.c.pos = start;
            }
        }
        let (s, n) = delimited(rest, "[[", ']')?;
        self.c.pos += n;
        let (url, label) = s.split_once('|').unwrap_or((s, s));
        Some(link(Inlines::str(label), url, ""))
    }
}

/// Text within one line between `open` and two `close` characters, and its
/// length including these.
fn delimited<'a>(s: &'a str, open: &str, close: char) -> Option<(&'a str, usize)> {
    let r = s.strip_prefix(open)?;
    let n = r.find([close, '\n'])?;
    let after = r[n..].strip_prefix(close)?;
    after.starts_with(close).then(|| (&r[..n], n + 4))
}
