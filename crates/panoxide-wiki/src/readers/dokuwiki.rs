//! Reads DokuWiki markup.

use super::common::builder::{self, code, plain, row, Inlines};
use super::common::chars::is_alnum;
use super::common::headings::HeadingIds;
use super::common::smart::{dollar_math, punctuation, Quote};
use super::common::{in_file, parse_error, source, with_deep_stack};
use panoxide_core::ast::*;
use panoxide_core::builder::simple_cell;
use panoxide_core::uri::{decode_entity, escape_uri, scan_email, scan_uri};
use panoxide_core::util::stringify;
use panoxide_core::{ext, Env, Input, ReaderOptions, Result};
use std::cell::{Cell as Shared, RefCell};
use std::collections::HashSet;

/// Reads `dokuwiki`.
pub fn read_dokuwiki(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = source(input, opts);
    let result = with_deep_stack(|| {
        let mut r = Reader {
            text: &text,
            opts,
            ids: HeadingIds::default(),
            unclosed: RefCell::default(),
            dead: RefCell::default(),
            no_table: Shared::default(),
            last: RefCell::default(),
        };
        Ok(Pandoc::new(Meta::new(), r.blocks()?))
    });
    in_file(result, env)
}

fn first_line(s: &str) -> &str {
    s.split('\n').next().unwrap_or_default()
}

fn is_blank(s: &str) -> bool {
    first_line(s).trim().is_empty()
}

fn indent(s: &str) -> usize {
    s.len() - s.trim_start_matches(' ').len()
}

fn is_rule(s: &str) -> bool {
    let l = first_line(s);
    l.len() >= 4 && l.bytes().all(|b| b == b'-')
}

/// Nesting level and kind of the list item on this line.
fn list_marker(s: &str) -> Option<(usize, u8)> {
    let l = first_line(s);
    let n = indent(l);
    let r = &l[n..];
    let kind = *r.as_bytes().first().filter(|b| matches!(b, b'*' | b'-'))?;
    (n >= 2 && r[1..].starts_with(' ') && !r[1..].trim().is_empty()).then_some((n / 2, kind))
}

/// The number of `>` before the text of a quoted line.
fn quote_level(s: &str) -> Option<usize> {
    let l = first_line(s);
    let n = l.len() - l.trim_start_matches('>').len();
    (n > 0 && !l[n..].trim().is_empty()).then_some(n)
}

/// `<code language file>..</code>` or the same with `file`, and its length.
fn code_element(s: &str) -> Option<(Block, usize)> {
    let (name, close) = if s.starts_with("<code") { ("<code", "</code>") } else { ("<file", "</file>") };
    let r = s.strip_prefix(name)?;
    let n = r.find(['>', '\n']).filter(|n| r[*n..].starts_with('>'))?;
    let mut a = Attr::empty();
    if n > 0 {
        let language = r[..n].strip_prefix(' ')?;
        let language = language.split(' ').next().unwrap_or_default();
        if language != "-" {
            a.1.push(language.to_string());
        }
    }
    let body = &r[n + 1..];
    let end = body.find(close)?;
    let content = body[..end].strip_prefix('\n').unwrap_or(&body[..end]);
    Some((Block::CodeBlock(a, content.to_string()), s.len() - body.len() + end + close.len()))
}

/// `<HTML>` or `<PHP>` and its length.
fn raw_block(s: &str) -> Option<(Block, usize)> {
    let (open, close) = if s.starts_with("<HTML>") { ("<HTML>", "</HTML>") } else { ("<PHP>", "</PHP>") };
    let r = s.strip_prefix(open)?;
    let n = r.find(close)?;
    let content = r[..n].strip_prefix('\n').unwrap_or(&r[..n]);
    let content = if open == "<PHP>" { format!("<?php {content} ?>") } else { content.to_string() };
    Some((Block::RawBlock("html".into(), content), n + open.len() + close.len()))
}

struct Reader<'a> {
    text: &'a str,
    opts: &'a ReaderOptions,
    ids: HeadingIds,
    /// Openers known not to be closed, with the quotes around them.
    unclosed: RefCell<HashSet<(usize, &'static str, Quote)>>,
    /// Positions after which the closing text is known to be missing.
    dead: RefCell<HashSet<(usize, Until, Quote, Lines)>>,
    /// Lines in which no table starts because a row further on has an error.
    no_table: Shared<(usize, usize)>,
    /// Where closing texts occur last.
    last: RefCell<Vec<(&'static str, Option<usize>)>>,
}

#[allow(clippy::large_enum_variant)]
enum Quoted {
    Line(Inlines),
    Block(Block),
}

impl Reader<'_> {
    fn next_line(&self, pos: usize) -> usize {
        self.text[pos..].find('\n').map_or(self.text.len(), |n| pos + n + 1)
    }

    fn blocks(&mut self) -> Result<Vec<Block>> {
        let mut out = Vec::new();
        let mut pos = 0;
        while pos < self.text.len() {
            if is_blank(&self.text[pos..]) {
                pos = self.next_line(pos);
            } else {
                self.block(&mut pos, &mut out)?;
            }
        }
        Ok(out)
    }

    fn block(&mut self, pos: &mut usize, out: &mut Vec<Block>) -> Result<()> {
        let rest = &self.text[*pos..];
        let line_start = *pos == 0 || self.text[..*pos].ends_with('\n');
        if let Some((b, n)) = code_element(rest).or_else(|| raw_block(rest)) {
            *pos += n;
            out.push(b);
            return Ok(());
        }
        if line_start {
            if let Some((level, ils, end)) = self.heading(*pos) {
                *pos = end;
                out.push(self.ids.heading(self.opts, level, Attr::empty(), ils.0));
                return Ok(());
            }
            if is_rule(rest) {
                *pos = self.next_line(*pos);
                out.push(Block::HorizontalRule);
                return Ok(());
            }
            if let Some((1, kind)) = list_marker(rest) {
                out.push(self.list(pos, 1, kind));
                return Ok(());
            }
            if rest.starts_with("  ") {
                let mut text = String::new();
                while let Some(l) = self.text[*pos..].strip_prefix("  ") {
                    text.push_str(first_line(l));
                    text.push('\n');
                    *pos = self.next_line(*pos);
                }
                out.push(Block::CodeBlock(Attr::empty(), text));
                return Ok(());
            }
            if quote_level(rest).is_some() {
                out.push(self.quote(pos));
                return Ok(());
            }
            if rest.starts_with(['|', '^']) {
                out.push(self.table(pos)?);
                return Ok(());
            }
        }
        let mut ip = InlineParser::new(self, *pos, Lines::Paragraph);
        let ils = ip.inlines(Until::End).trimmed();
        *pos = ip.pos;
        if !ils.is_empty() {
            out.push(Block::Para(ils.0));
        }
        if self.text[*pos..].starts_with('\n') {
            *pos += 1;
        }
        Ok(())
    }

    /// Whether the line at `pos` ends the paragraph before it.
    fn starts_block(&self, pos: usize) -> bool {
        let s = &self.text[pos..];
        s.starts_with("  ")
            || (s.starts_with(['|', '^']) && self.starts_table(pos))
            || is_rule(s)
            || quote_level(s).is_some()
            || raw_block(s).is_some()
            || self.heading(pos).is_some()
    }

    fn starts_table(&self, pos: usize) -> bool {
        let (start, end) = self.no_table.get();
        if (start..end).contains(&pos) {
            return false;
        }
        let mut end = pos;
        let found = self.table(&mut end).is_ok();
        if !found {
            self.no_table.set((pos, end + 1));
        }
        found
    }

    fn starts_code(&self, pos: usize) -> bool {
        let closed = self.occurs(pos, "</code>") || self.occurs(pos, "</file>");
        closed && code_element(&self.text[pos..]).is_some()
    }

    /// Whether `text` occurs at `from` or later.
    fn occurs(&self, from: usize, text: &'static str) -> bool {
        let mut last = self.last.borrow_mut();
        let found = last.iter().find(|(t, _)| *t == text).map(|(_, at)| *at);
        let at = found.unwrap_or_else(|| {
            let at = self.text.rfind(text);
            last.push((text, at));
            at
        });
        at.is_some_and(|at| at >= from)
    }

    /// Level, content and end of a heading.
    fn heading(&self, pos: usize) -> Option<(i64, Inlines, usize)> {
        let s = &self.text[pos..];
        let n = s.bytes().take_while(|b| *b == b'=').count();
        if !(1..=6).contains(&n) {
            return None;
        }
        let mut ip = InlineParser::new(self, pos + n, Lines::Any);
        let ils = ip.inlines(Until::Text("=="));
        if !ip.rest().starts_with("==") {
            return None;
        }
        let r = ip.rest().trim_start_matches('=').trim_start_matches(' ');
        let end = self.text.len() - r.len() + usize::from(r.starts_with('\n'));
        Some((7 - n as i64, ils.trimmed(), end))
    }

    fn list(&mut self, pos: &mut usize, level: usize, kind: u8) -> Block {
        let mut items = Vec::new();
        while list_marker(&self.text[*pos..]) == Some((level, kind)) {
            *pos += indent(&self.text[*pos..]) + 2;
            let mut content = Vec::new();
            loop {
                if let Some((b, n)) = code_element(&self.text[*pos..]) {
                    *pos += n;
                    content.push(b);
                }
                if *pos >= self.text.len() || self.text[*pos..].starts_with('\n') {
                    break;
                }
                let mut ip = InlineParser::new(self, *pos, Lines::Single);
                let ils = ip.inlines(Until::End);
                *pos = ip.pos;
                content.extend(plain(ils));
            }
            *pos = (*pos + 1).min(self.text.len());
            while let Some((l, kind)) = list_marker(&self.text[*pos..]).filter(|(l, _)| *l == level + 1) {
                content.push(self.list(pos, l, kind));
            }
            items.push(content);
        }
        if kind == b'*' {
            Block::BulletList(items)
        } else {
            let attrs = ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim);
            Block::OrderedList(attrs, items)
        }
    }

    fn quote(&mut self, pos: &mut usize) -> Block {
        let mut lines = Vec::new();
        while let Some(level) = quote_level(&self.text[*pos..]) {
            *pos += level;
            *pos += indent(&self.text[*pos..]);
            if let Some((b, n)) = code_element(&self.text[*pos..]) {
                *pos += n;
                lines.push((level, Quoted::Block(b)));
            } else {
                let mut ip = InlineParser::new(self, *pos, Lines::Single);
                let ils = ip.inlines(Until::End);
                *pos = ip.pos;
                lines.push((level, Quoted::Line(ils.trimmed())));
            }
            if !is_blank(&self.text[*pos..]) {
                break;
            }
            *pos = self.next_line(*pos);
        }
        Block::BlockQuote(quoted(&mut lines.into_iter().peekable(), 1))
    }

    fn table(&self, pos: &mut usize) -> Result<Block> {
        let has_head = self.text[*pos..].starts_with('^');
        let mut rows = Vec::new();
        while self.text[*pos..].starts_with(['|', '^']) {
            let mut cells = Vec::new();
            loop {
                *pos += 1;
                if !cells.is_empty() && self.text[*pos..].starts_with('\n') {
                    break;
                }
                let start = *pos;
                let mut ip = InlineParser::new(self, start, Lines::Single);
                let ils = ip.inlines(Until::Cell).trimmed();
                if !ip.rest().starts_with(['|', '^']) {
                    if cells.is_empty() {
                        return Err(parse_error(self.text, ip.pos, "end of table cell"));
                    }
                    // Text after the last separator is ignored.
                    break;
                }
                *pos = ip.pos;
                let raw = &self.text[start..*pos];
                let left = indent(raw) >= 2;
                let right = raw.ends_with("  ");
                let align = match (left, right) {
                    (true, true) => Alignment::AlignCenter,
                    (true, false) => Alignment::AlignRight,
                    (false, true) => Alignment::AlignLeft,
                    _ => Alignment::AlignDefault,
                };
                cells.push((align, ils));
            }
            *pos = self.next_line(*pos);
            rows.push(cells);
        }
        let specs: Vec<ColSpec> = rows[0].iter().map(|c| ColSpec(c.0, ColWidth::ColWidthDefault)).collect();
        let mut rows = rows.into_iter().map(|r| row(r.into_iter().map(|c| simple_cell(plain(c.1))).collect()));
        let head = has_head.then(|| rows.next()).flatten().into_iter().collect();
        Ok(builder::simple_table(specs, head, rows.collect()))
    }
}

fn quoted(lines: &mut std::iter::Peekable<std::vec::IntoIter<(usize, Quoted)>>, level: usize) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut after_line = false;
    while let Some((l, _)) = lines.peek().filter(|(l, _)| *l >= level) {
        if *l > level {
            out.push(Block::BlockQuote(quoted(lines, level + 1)));
            after_line = false;
            continue;
        }
        match lines.next() {
            Some((_, Quoted::Line(ils))) => {
                match out.last_mut() {
                    Some(Block::Plain(last)) if after_line => {
                        last.push(Inline::LineBreak);
                        last.extend(ils.0);
                    }
                    _ => out.push(Block::Plain(ils.0)),
                }
                after_line = true;
            }
            Some((_, Quoted::Block(b))) => {
                out.push(b);
                after_line = false;
            }
            None => {}
        }
    }
    out
}

/// What to do at the end of a line outside of other inline elements.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Lines {
    Single,
    /// Go on unless another block starts.
    Paragraph,
    /// Go on unless the next line is blank.
    Any,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Until {
    End,
    /// The separator after a table cell.
    Cell,
    Text(&'static str),
    /// The end of single quotes.
    Single,
}

struct InlineParser<'r, 'a> {
    r: &'r Reader<'a>,
    pos: usize,
    lines: Lines,
    depth: usize,
    quote: Quote,
}

impl<'r, 'a> InlineParser<'r, 'a> {
    fn new(r: &'r Reader<'a>, pos: usize, lines: Lines) -> Self {
        InlineParser { r, pos, lines, depth: 0, quote: Quote::None }
    }

    fn rest(&self) -> &'a str {
        &self.r.text[self.pos..]
    }

    fn inlines(&mut self, until: Until) -> Inlines {
        self.depth += 1;
        let mut out = Inlines::new();
        // If the closing text is missing, it is also missing for every opener
        // of the same kind in this text.
        let closes = matches!(until, Until::Text(_) | Until::Single);
        let mut seen = Vec::new();
        while let Some(c) = self.rest().chars().next() {
            if self.ends(until) {
                break;
            }
            if closes {
                let key = (self.pos, until, self.quote, self.lines);
                if self.r.dead.borrow().contains(&key) {
                    break;
                }
                seen.push(key);
            }
            match c {
                ' ' | '\t' | '\n' => {
                    let rest = self.rest();
                    let r = rest.trim_start_matches([' ', '\t']);
                    if let Some(next) = r.strip_prefix('\n') {
                        let at = self.r.text.len() - next.len();
                        let goes_on = !is_blank(next)
                            && match self.lines {
                                _ if self.depth > 1 => true,
                                Lines::Single => false,
                                Lines::Paragraph => !self.r.starts_block(at),
                                Lines::Any => true,
                            };
                        if !goes_on {
                            if self.lines == Lines::Single && r.len() < rest.len() {
                                out.push(Inline::Space);
                            }
                            self.pos = at - 1;
                            break;
                        }
                        out.push(Inline::SoftBreak);
                        self.pos = at + indent(next);
                    } else {
                        out.push(Inline::Space);
                        self.pos = self.r.text.len() - r.len();
                    }
                }
                '<' if self.r.starts_code(self.pos) => break,
                _ => self.inline(c, &mut out),
            }
        }
        if closes && !self.ends(until) {
            self.r.dead.borrow_mut().extend(seen);
        }
        self.depth -= 1;
        out
    }

    fn ends(&self, until: Until) -> bool {
        let rest = self.rest();
        match until {
            Until::End => false,
            Until::Cell => rest.starts_with(['|', '^']),
            Until::Text(s) => rest.starts_with(s),
            Until::Single => rest.strip_prefix('\'').is_some_and(|r| !r.starts_with(is_alnum)),
        }
    }

    /// Content up to the closing text, without spaces at either end.
    fn enclosed(&mut self, open: &'static str, close: &'static str) -> Option<Vec<Inline>> {
        let start = self.pos;
        let after = self.rest().strip_prefix(open)?;
        let key = (start, open, self.quote);
        if after.starts_with([' ', '\t']) || after.starts_with(close) || self.r.unclosed.borrow().contains(&key) {
            return None;
        }
        self.pos += open.len();
        let content = self.inlines(Until::Text(close));
        if self.rest().starts_with(close) && content.0.last() != Some(&Inline::Space) {
            self.pos += close.len();
            return Some(content.0);
        }
        self.pos = start;
        self.r.unclosed.borrow_mut().insert(key);
        None
    }

    fn quoted(&mut self, c: char) -> Option<Inline> {
        let start = self.pos;
        let (kind, until, mark) = if c == '"' {
            (Quote::Double, Until::Text("\""), QuoteType::DoubleQuote)
        } else {
            (Quote::Single, Until::Single, QuoteType::SingleQuote)
        };
        let key = (start, "quote", self.quote);
        if self.quote == kind
            || self.rest()[1..].starts_with(char::is_whitespace)
            || self.r.unclosed.borrow().contains(&key)
        {
            return None;
        }
        self.pos += 1;
        let outer = std::mem::replace(&mut self.quote, kind);
        let empty = self.ends(until);
        let content = self.inlines(until);
        self.quote = outer;
        if self.ends(until) && (c == '"' || !empty) {
            self.pos += 1;
            return Some(Inline::Quoted(mark, content.0));
        }
        self.pos = start;
        self.r.unclosed.borrow_mut().insert(key);
        None
    }

    /// The text of an element without markup inside.
    fn raw(&mut self, open: &str, close: &'static str) -> Option<&'a str> {
        let r = self.rest().strip_prefix(open).filter(|_| self.r.occurs(self.pos, close))?;
        let n = r.find(close)?;
        self.pos += open.len() + n + close.len();
        Some(&r[..n])
    }

    /// `%%text%%`
    fn percent(&mut self) -> Option<&'a str> {
        let r = first_line(self.rest().strip_prefix("%%")?);
        let mut n = r.find("%%").filter(|n| *n > 0 || r.starts_with("%%%"))?;
        n += r[n..].len() - r[n..].trim_start_matches('%').len() - 2;
        if n == 0 || r.starts_with(' ') || r[..n].ends_with(' ') {
            return None;
        }
        self.pos += n + 4;
        Some(&r[..n])
    }

    fn inline(&mut self, c: char, out: &mut Inlines) {
        let start = self.pos;
        let rest = self.rest();
        if is_alnum(c) {
            let found = scan_uri(rest).filter(|(n, _)| rest[..*n].ends_with(|c| is_alnum(c) || c == '/'));
            if let Some((n, text)) = found {
                self.pos += n;
                out.push(builder::link(Inlines::str(text), escape_uri(&rest[..n]), ""));
                return;
            }
            let n = rest.find(|c| !is_alnum(c)).unwrap_or(rest.len());
            self.pos += n;
            return out.push_str(&rest[..n]);
        }
        let smart = self.r.opts.has(ext::SMART);
        if smart {
            if let Some((s, n)) = punctuation(rest, false) {
                self.pos += n;
                return out.push_str(s);
            }
        }
        let found = match c {
            '*' => self.enclosed("**", "**").map(Inline::Strong),
            '/' => self.enclosed("//", "//").map(Inline::Emph),
            '_' => self.enclosed("__", "__").map(Inline::Underline),
            '\'' => {
                let found = self.enclosed("''", "''").map(|ils| code(stringify(&ils)));
                if found.is_none() && smart {
                    self.quoted(c)
                } else {
                    found
                }
            }
            '"' if smart => self.quoted(c),
            '(' => self.enclosed("((", "))").map(|ils| Inline::Note(vec![Block::Para(ils)])),
            '%' => match self.percent() {
                Some(s) => return out.push_text(s),
                None => None,
            },
            '<' => {
                if let Some(s) = self.raw("<nowiki>", "</nowiki>") {
                    return out.push_text(s.trim());
                }
                self.element()
            }
            '~' => match ["~~NOTOC~~", "~~NOCACHE~~"].iter().find(|m| rest.starts_with(**m)) {
                Some(m) => {
                    self.pos += m.len();
                    return;
                }
                None => None,
            },
            '\\' if rest[1..].starts_with('\\') && rest[2..].starts_with(char::is_whitespace) => {
                self.pos = self.r.text.len() - rest[2..].trim_start().len();
                if self.pos == self.r.text.len() {
                    // Leave the end of the line for the block.
                    self.pos -= 1;
                }
                Some(Inline::LineBreak)
            }
            '[' => self.link(),
            '{' => self.media(),
            '&' => match decode_entity(rest) {
                Some((s, n)) => {
                    self.pos += n;
                    return out.push_str(&s);
                }
                None => None,
            },
            '$' if self.r.opts.has(ext::TEX_MATH_DOLLARS) => dollar_math(rest).map(|(i, n)| {
                self.pos += n;
                i
            }),
            _ => None,
        };
        match found {
            Some(x) => out.push(x),
            None => {
                self.pos = start + c.len_utf8();
                match c {
                    '"' if smart && !self.rest().starts_with(char::is_whitespace) => out.push_str("“"),
                    '"' if smart => out.push_str("”"),
                    '\'' if smart => out.push_str("’"),
                    _ => out.push_str(&rest[..c.len_utf8()]),
                }
            }
        }
    }

    fn element(&mut self) -> Option<Inline> {
        let rest = self.rest();
        if rest.starts_with("<html>") {
            return self.raw("<html>", "</html>").map(|s| Inline::RawInline("html".into(), s.to_string()));
        }
        if rest.starts_with("<php>") {
            let s = self.raw("<php>", "</php>")?;
            return Some(Inline::RawInline("html".into(), format!("<?php {s} ?>")));
        }
        if rest.starts_with("<latex>") {
            return self.raw("<latex>", "</latex>").map(|s| Inline::RawInline("latex".into(), s.to_string()));
        }
        if let Some((n, address)) = scan_email(&rest[1..]).filter(|(n, _)| rest[1 + n..].starts_with('>')) {
            self.pos += n + 2;
            let url = format!("mailto:{address}");
            return Some(builder::link(Inlines::str(address), url, ""));
        }
        self.enclosed("<del>", "</del>")
            .map(Inline::Strikeout)
            .or_else(|| self.enclosed("<sub>", "</sub>").map(Inline::Subscript))
            .or_else(|| self.enclosed("<sup>", "</sup>").map(Inline::Superscript))
    }

    /// `[[target|label]]`
    fn link(&mut self) -> Option<Inline> {
        let start = self.pos;
        let content = self.raw("[[", "]]")?;
        let (target, label) = match content.split_once('|') {
            Some((t, l)) => (t.trim(), Some(l).filter(|l| !l.is_empty())),
            None => (content.trim(), None),
        };
        if target.is_empty() {
            self.pos = start;
            return None;
        }
        let label = match label {
            Some(l) => Inlines::text(l).trimmed(),
            None => match interwiki(target) {
                Some((_, page)) => Inlines::str(page),
                None => Inlines::str(default_label(target, &[':'])),
            },
        };
        Some(builder::link(label, link_target(target), ""))
    }

    /// `{{source?options|label}}`; spaces around the source align it.
    fn media(&mut self) -> Option<Inline> {
        let start = self.pos;
        let content = self.raw("{{", "}}")?;
        let (source, label) = match content.split_once('|') {
            Some((s, l)) => (s, Some(l).filter(|l| !l.is_empty())),
            None => (content, None),
        };
        let mut a = Attr::empty();
        match (source.starts_with(' '), source.ends_with(' ')) {
            (true, true) => a.1.push("align-center".into()),
            (true, false) => a.1.push("align-right".into()),
            (false, true) => a.1.push("align-left".into()),
            _ => {}
        }
        let source = source.trim();
        if source.is_empty() {
            self.pos = start;
            return None;
        }
        let (path, options) = match source.split_once('?') {
            Some((p, o)) => (p, Some(o)),
            None => (source, None),
        };
        let label = match label {
            Some(l) => Inlines::text(l).trimmed(),
            None => Inlines::str(default_label(path, &[':'])),
        };
        let target = local_target(path);
        if let Some(options) = options {
            if options.split('&').any(|o| o == "linkonly") {
                return Some(builder::link(label, target, ""));
            }
            let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            for o in options.split('&') {
                let (w, h) = o.split_once('x').map_or((o, None), |(w, h)| (w, Some(h)));
                if number(w) && h.is_none_or(number) {
                    a.2.push(("width".into(), w.into()));
                    a.2.extend(h.map(|h| ("height".into(), h.into())));
                    break;
                }
            }
            a.2.push(("query".into(), format!("?{options}")));
        }
        Some(Inline::Image(a, label.0, Target(target, String::new())))
    }
}

fn has_scheme(s: &str) -> bool {
    s.find("://").is_some_and(|n| n > 0 && s[..n].bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// The last part of a target, which names a page or a file.
fn default_label<'a>(target: &'a str, separators: &[char]) -> &'a str {
    if has_scheme(target) {
        return target;
    }
    target.rsplit(separators).next().unwrap_or_default()
}

/// The name of another wiki and the page there.
fn interwiki(target: &str) -> Option<(&str, &str)> {
    target.split_once('>').filter(|(wiki, _)| !has_scheme(target) && wiki.chars().all(|c| is_alnum(c) || c == '.'))
}

fn link_target(target: &str) -> String {
    let Some((wiki, page)) = interwiki(target) else {
        return local_target(target);
    };
    let base = match wiki {
        "callto" => "callto://",
        "doku" => "https://www.dokuwiki.org/",
        "phpfn" => "https://secure.php.net/",
        "tel" => "tel:",
        "wp" => "https://en.wikipedia.org/wiki/",
        "wpde" => "https://de.wikipedia.org/wiki/",
        "wpes" => "https://es.wikipedia.org/wiki/",
        "wpfr" => "https://fr.wikipedia.org/wiki/",
        "wpjp" => "https://jp.wikipedia.org/wiki/",
        "wppl" => "https://pl.wikipedia.org/wiki/",
        _ => return target.to_string(),
    };
    format!("{base}{page}")
}

/// Turns the namespaces of a page or file into directories.
fn local_target(target: &str) -> String {
    if has_scheme(target) {
        return target.to_string();
    }
    let path = target.replace(':', "/");
    if let Some(r) = path.strip_prefix("..") {
        return format!("../{}", r.strip_prefix('/').unwrap_or(r));
    }
    if let Some(r) = path.strip_prefix('.') {
        return r.strip_prefix('/').unwrap_or(r).to_string();
    }
    if target.contains(':') && !path.starts_with('/') {
        return format!("/{path}");
    }
    path
}
