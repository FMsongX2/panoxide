//! Reads TikiWiki markup.

use super::common::builder::{self, code, plain, row, Inlines};
use super::common::headings::HeadingIds;
use super::common::parser::P as Cursor;
use super::common::{source, with_deep_stack};
use panoxide_core::ast::*;
use panoxide_core::builder::simple_cell;
use panoxide_core::uri::{decode_entities, decode_entity};
use panoxide_core::{Env, Input, ReaderOptions, Result};
use std::collections::HashSet;

/// Reads `tikiwiki`.
pub fn read_tikiwiki(input: &Input, opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let text = source(input, opts);
    with_deep_stack(|| {
        let mut r = Reader { opts, ids: HeadingIds::default() };
        Ok(Pandoc::new(Meta::new(), r.blocks(&text)))
    })
}

struct Reader<'a> {
    opts: &'a ReaderOptions,
    ids: HeadingIds,
}

fn first_line(s: &str) -> &str {
    s.split('\n').next().unwrap_or_default()
}

fn heading_level(s: &str) -> Option<usize> {
    let n = s.bytes().take_while(|b| *b == b'!').count();
    (1..=6).contains(&n).then_some(n)
}

fn is_rule(s: &str) -> bool {
    let l = first_line(s);
    l.len() >= 4 && l.bytes().all(|b| b == b'-')
}

/// Number of characters in the marker of a list item.
fn list_level(s: &str) -> Option<usize> {
    let kind = s.chars().next().filter(|c| matches!(c, '*' | '#'))?;
    Some(s.chars().take_while(|c| *c == kind).count())
}

/// Splits a table into the texts of its cells and gives its length.
fn table(s: &str) -> Option<(Vec<Vec<&str>>, usize)> {
    let mut rest = s.strip_prefix("||")?;
    let mut rows = vec![Vec::new()];
    loop {
        let n = rest.find(['|', '\n'])?;
        if n == 0 {
            return None;
        }
        rows.last_mut()?.push(&rest[..n]);
        rest = &rest[n..];
        if let Some(r) = rest.strip_prefix("||\n") {
            return Some((rows, s.len() - r.len()));
        }
        if let Some(r) = rest.strip_prefix("||").or_else(|| rest.strip_prefix('\n')) {
            rows.push(Vec::new());
            rest = r;
        } else {
            rest = &rest[1..];
        }
    }
}

/// Parses `{CODE(..)}..{CODE}` and gives its length.
fn code_block(s: &str) -> Option<(Block, usize)> {
    let mut rest = s.strip_prefix("{CODE(")?;
    let mut attr = Attr::empty();
    while !rest.starts_with(")}") {
        let eq = rest.find(['=', ')', '\n']).filter(|i| *i > 0)?;
        let key = &rest[..eq];
        rest = rest[eq..].strip_prefix('=')?;
        rest = rest.strip_prefix('"').unwrap_or(rest);
        let n = rest.find([')', '"', ' ', '\n']).filter(|i| *i > 0)?;
        attr.2.push((key.to_string(), rest[..n].to_string()));
        rest = &rest[n..];
        rest = rest.strip_prefix('"').unwrap_or(rest);
        rest = rest.trim_start_matches(' ');
    }
    let get = |k: &str| attr.2.iter().find(|(k2, _)| k2 == k).map(|(_, v)| v.clone());
    let numbered = !attr.2.is_empty() && get("ln").is_none_or(|v| v != "0");
    attr.1.extend(get("colors"));
    if numbered {
        attr.1.push("numberLines".into());
    }
    let body = &rest[2..];
    let end = body.find("{CODE}")?;
    if !body[end + "{CODE}".len()..].starts_with('\n') {
        return None;
    }
    let len = s.len() - body.len() + end + "{CODE}\n".len();
    Some((Block::CodeBlock(attr, body[..end].to_string()), len))
}

impl Reader<'_> {
    fn blocks(&mut self, text: &str) -> Vec<Block> {
        let mut p = Cursor::new(text, ());
        let mut out = Vec::new();
        loop {
            p.blank_lines();
            if p.rest().trim().is_empty() {
                return out;
            }
            self.block(&mut p, &mut out);
        }
    }

    fn block(&mut self, p: &mut Cursor<()>, out: &mut Vec<Block>) {
        let rest = p.rest();
        if let Some(level) = heading_level(rest) {
            p.pos += level;
            p.skip_spaces();
            let ils = line_inlines(p, Until::Heading).trimmed();
            out.push(self.ids.heading(self.opts, level as i64, Attr::empty(), ils.0));
        } else if is_rule(rest) {
            p.line();
            out.push(Block::HorizontalRule);
        } else if let Some(items) = list_items(p) {
            build_lists(&mut items.into_iter().peekable(), 0, out);
        } else if let Some((rows, n)) = table(rest) {
            p.pos += n;
            let width = rows.iter().map(Vec::len).max().unwrap_or(0);
            let head = row(vec![simple_cell(plain(Inlines::str(""))); width]);
            let body = rows
                .into_iter()
                .map(|r| row(r.into_iter().map(|c| simple_cell(plain(parse_inlines(c, true)))).collect()))
                .collect();
            out.push(builder::simple_table(builder::default_specs(width), vec![head], body));
        } else if let Some((b, n)) = code_block(rest) {
            p.pos += n;
            out.push(b);
        } else if let Some(items) = definitions(p) {
            out.push(items);
        } else {
            let mut ip = InlineParser::new(p);
            let ils = ip.inlines(Until::Paragraph).trimmed();
            p.pos = ip.p.pos;
            if !ils.is_empty() {
                out.push(Block::Para(ils.0));
            }
            // Definitions after a paragraph may be indented.
            let next = p.rest().trim_start().len();
            let mut q = Cursor { s: p.s, pos: p.s.len() - next, st: () };
            let blank = p.rest()[..p.rest().len() - next].matches('\n').count() > 1;
            if let Some(items) = (!blank).then(|| definitions(&mut q)).flatten() {
                p.pos = q.pos;
                out.push(items);
            }
        }
    }
}

/// Inlines up to the end of the line, which is skipped.
fn line_inlines(p: &mut Cursor<()>, until: Until) -> Inlines {
    let mut ip = InlineParser::new(p);
    let out = ip.inlines(until);
    p.pos = ip.p.pos;
    p.skip_spaces();
    p.eat("\n");
    out
}

fn parse_inlines(s: &str, links: bool) -> Inlines {
    let mut p = InlineParser { p: Cursor::new(s, ()), failed: HashSet::new(), links };
    p.inlines(Until::End)
}

struct Item {
    ordered: bool,
    level: usize,
    content: Vec<Block>,
}

/// Consecutive list items, which may make up several lists.
fn list_items(p: &mut Cursor<()>) -> Option<Vec<Item>> {
    let mut items = Vec::new();
    while let Some(level) = list_level(p.rest()) {
        let start = p.pos;
        let ordered = p.peek() == Some('#');
        p.pos += level;
        p.skip_spaces();
        let mut ils = line_inlines(p, Until::Line);
        // Lines starting with as many plus signs go on with the item.
        let more = "+".repeat(level);
        while p.eat(&more) {
            ils.push(Inline::Space);
            ils.append(line_inlines(p, Until::Line));
        }
        if level > 1 && p.looking_at("+") {
            p.pos = start;
            break;
        }
        items.push(Item { ordered, level, content: plain(ils) });
    }
    (!items.is_empty()).then_some(items)
}

fn build_lists(items: &mut std::iter::Peekable<std::vec::IntoIter<Item>>, outer: usize, out: &mut Vec<Block>) {
    while let Some(first) = items.next_if(|i| i.level > outer) {
        let (ordered, level) = (first.ordered, first.level);
        let mut list = vec![first.content];
        loop {
            if items.peek().is_some_and(|i| i.level > level) {
                if let Some(last) = list.last_mut() {
                    build_lists(items, level, last);
                }
            }
            match items.next_if(|i| i.level == level && i.ordered == ordered) {
                Some(i) => list.push(i.content),
                None => break,
            }
        }
        out.push(if ordered {
            let attrs = ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim);
            Block::OrderedList(attrs, list)
        } else {
            Block::BulletList(list)
        });
    }
}

/// Items of the form `;term:definition`.
fn definitions(p: &mut Cursor<()>) -> Option<Block> {
    let start = p.pos;
    let mut items = Vec::new();
    while let Some((term, pos)) = term(p) {
        p.pos = pos;
        let mut def = line_inlines(p, Until::Line);
        while p.eat("+") {
            def.push(Inline::Space);
            def.append(line_inlines(p, Until::Line));
        }
        items.push((term.0, vec![plain(def.trimmed())]));
    }
    if p.looking_at(";") || items.is_empty() {
        p.pos = start;
        return None;
    }
    Some(Block::DefinitionList(items))
}

/// A term and the position after its colon.
fn term(p: &Cursor<()>) -> Option<(Inlines, usize)> {
    if !p.looking_at(";") {
        return None;
    }
    let mut ip = InlineParser::new(p);
    ip.p.pos += 1;
    ip.p.skip_spaces();
    let term = ip.inlines(Until::Colon);
    (!term.is_empty() && ip.p.eat(":")).then_some((term, ip.p.pos))
}

#[derive(Clone, Copy, PartialEq)]
enum Until {
    End,
    Line,
    /// Like `Line`, but a line that ends in a space goes on.
    Heading,
    Colon,
    Paragraph,
    Closing(&'static str),
}

struct InlineParser<'a> {
    p: Cursor<'a, ()>,
    /// Openers known not to be closed.
    failed: HashSet<usize>,
    /// Whether links are recognized; labels cannot contain them.
    links: bool,
}

impl<'a> InlineParser<'a> {
    fn new(p: &Cursor<'a, ()>) -> Self {
        InlineParser { p: Cursor { s: p.s, pos: p.pos, st: () }, failed: HashSet::new(), links: true }
    }

    fn inlines(&mut self, until: Until) -> Inlines {
        let mut out = Inlines::new();
        while let Some(c) = self.p.peek() {
            match (until, c) {
                (Until::Heading, '\n') | (Until::Colon, ':') => break,
                (Until::Line, '\n' | ' ') if self.next_line().is_some() => break,
                (Until::Closing(s), _) if !out.is_empty() && self.closes(s) => break,
                (Until::Paragraph, '\n' | ' ') if self.next_line().is_some_and(|s| self.paragraph_ends(s)) => break,
                (_, '\n') if first_line(&self.p.rest()[1..]).trim().is_empty() => break,
                _ => self.inline(c, &mut out),
            }
        }
        out
    }

    /// The text after the current line if only spaces are left on it.
    fn next_line(&self) -> Option<&'a str> {
        self.p.rest().trim_start_matches(' ').strip_prefix('\n')
    }

    /// Whether `s` starts with a blank line or another block.
    fn paragraph_ends(&self, s: &'a str) -> bool {
        first_line(s).trim().is_empty()
            || heading_level(s).is_some()
            || is_rule(s)
            || list_items(&mut Cursor::new(s, ())).is_some()
            || table(s).is_some()
            || code_block(s).is_some()
            || definitions(&mut Cursor::new(s.trim_start_matches(' '), ())).is_some()
    }

    fn closes(&self, delim: &str) -> bool {
        self.p.looking_at(delim)
            && self.p.rest()[delim.len()..]
                .chars()
                .next()
                .is_none_or(|c| c.is_whitespace() || "!),.:?|_'".contains(c))
    }

    fn inline(&mut self, c: char, out: &mut Inlines) {
        if c.is_whitespace() {
            self.p.take_while(|c| c == ' ' || c == '\t');
            let after = self.p.rest().strip_prefix('\n');
            let goes_on = after.is_some_and(|s| s.is_empty() || !first_line(s).trim().is_empty());
            if goes_on {
                self.p.eat("\n");
            }
            if !goes_on || !self.p.at_end() {
                out.push(Inline::Space);
            }
            return;
        }
        let start = self.p.pos;
        let found = match c {
            '%' if self.p.eat("%%%") => Some(Inline::LineBreak),
            '\'' => self.enclosed("''", Inline::Emph),
            '_' => self.enclosed("__", Inline::Strong),
            '=' => self.enclosed("===", Inline::Underline),
            '-' => self.enclosed("--", Inline::Strikeout).or_else(|| self.code()),
            '~' => match self.tilde() {
                Some(s) => return out.push_str(&s),
                None => None,
            },
            '^' | ':' => match self.unsupported() {
                Some(s) => return out.push_str(&s),
                None => None,
            },
            '{' => self.image(),
            '[' if self.p.eat("[[") => return out.push_str("[["),
            '(' if self.links => self.link("((", "))"),
            '[' if self.links => self.link("[", "]"),
            '&' => match decode_entity(self.p.rest()) {
                Some((s, n)) => {
                    self.p.pos += n;
                    return out.push_str(&s);
                }
                None => None,
            },
            _ => {
                let special = |c: char| c.is_whitespace() || "%'_=-~^:{([&|".contains(c);
                self.p.next();
                self.p.take_while(|c| !special(c));
                return out.push_str(&self.p.s[start..self.p.pos]);
            }
        };
        match found {
            Some(x) => out.push(x),
            None => {
                self.p.pos = start + c.len_utf8();
                out.push_str(&self.p.s[start..self.p.pos]);
            }
        }
    }

    fn enclosed(&mut self, delim: &'static str, build: fn(Vec<Inline>) -> Inline) -> Option<Inline> {
        let start = self.p.pos;
        if self.failed.contains(&start) || !self.p.eat(delim) {
            return None;
        }
        if !self.p.peek().is_none_or(char::is_whitespace) && !self.closes(delim) {
            let content = self.inlines(Until::Closing(delim));
            if self.closes(delim) && content.0.last() != Some(&Inline::Space) {
                self.p.eat(delim);
                return Some(build(content.0));
            }
        }
        self.p.pos = start;
        self.failed.insert(start);
        None
    }

    /// `-+code+-`
    fn code(&mut self) -> Option<Inline> {
        let s = self.p.rest().strip_prefix("-+")?;
        let n = s.find(['+', '\n'])?;
        let text = &s[..n];
        if text.is_empty() || !s[n..].starts_with("+-") || text.starts_with(' ') || text.ends_with(' ') {
            return None;
        }
        self.p.pos += n + 4;
        Some(code(decode_entities(text)))
    }

    /// Unparsed text, character numbers and colored text.
    fn tilde(&mut self) -> Option<String> {
        let rest = self.p.rest();
        if let Some(r) = rest.strip_prefix("~np~") {
            let n = r.find("~/np~")?;
            self.p.pos += n + "~np~~/np~".len();
            return Some(r[..n].to_string());
        }
        if self.p.eat("~hs~") {
            return Some(" NOT SUPPORTED BEGIN: ~hs~ (non-breaking space) :END ".into());
        }
        let digits = rest[1..].bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && rest[1 + digits..].starts_with('~') {
            let c = match rest[1..=digits].parse().ok()? {
                0xD800..=0xDFFF => char::REPLACEMENT_CHARACTER,
                c => char::from_u32(c)?,
            };
            self.p.pos += digits + 2;
            return Some(c.to_string());
        }
        self.unsupported()
    }

    /// Markup that pandoc only reports.
    fn unsupported(&mut self) -> Option<String> {
        let (delim, name) = match self.p.peek()? {
            '^' => ("^", "boxed"),
            ':' => ("::", "centered"),
            _ => ("~~", "colored"),
        };
        let r = self.p.rest().strip_prefix(delim)?;
        let n = r.find(|c| c == '\n' || delim.contains(c)).filter(|n| *n > 0)?;
        if !r[n..].starts_with(delim) {
            return None;
        }
        self.p.pos += n + 2 * delim.len();
        Some(format!(" NOT SUPPORTED: {delim} ({name}) BEGIN: {delim}{}{delim} :END ", &r[..n]))
    }

    fn image(&mut self) -> Option<Inline> {
        let mut rest = self.p.rest().strip_prefix("{img ")?;
        let mut kvs: Vec<(String, String)> = Vec::new();
        while !rest.starts_with('}') {
            let eq = rest.find(['=', '}', '\n', '"']).filter(|n| *n > 0)?;
            let key = &rest[..eq];
            rest = rest[eq..].strip_prefix('=')?;
            rest = rest.strip_prefix('"').unwrap_or(rest);
            let n = rest.find(['}', '"', '\n']).filter(|n| *n > 0)?;
            kvs.push((key.to_string(), rest[..n].to_string()));
            rest = &rest[n..];
            rest = rest.strip_prefix('"').unwrap_or(rest);
            rest = rest.strip_prefix(',').unwrap_or(rest);
            rest = rest.trim_start_matches(' ');
        }
        self.p.pos = self.p.s.len() - rest.len() + 1;
        let get = |k: &str| kvs.iter().find(|(k2, _)| k2 == k).map(|(_, v)| v.clone());
        let Some(src) = get("src") else {
            let attrs: Vec<String> = kvs.iter().map(|(k, v)| format!("{k}=\"{v}\"")).collect();
            let attrs = attrs.join(" ");
            return Some(Inline::Str(format!(
                " NOT SUPPORTED: image without src attribute BEGIN: {{img {attrs}}} :END "
            )));
        };
        let title = get("desc").unwrap_or_else(|| src.clone());
        let alt = get("alt").unwrap_or_else(|| src.clone());
        // Options that are switched on become classes.
        let classes = kvs.iter().filter(|(_, v)| v == "y").map(|(k, _)| k.clone()).collect();
        Some(Inline::Image(Attr(String::new(), classes, kvs), vec![Inline::Str(alt)], Target(src, title)))
    }

    /// Links with an optional label; a third part in between belongs to the
    /// address.
    fn link(&mut self, open: &str, close: &str) -> Option<Inline> {
        let end = close.chars().next()?;
        let r = self.p.rest().strip_prefix(open)?;
        let n = r.find(['|', end, '\n']).filter(|n| *n > 0)?;
        let mut url = r[..n].to_string();
        let mut label = &r[..n];
        let mut rest = &r[n..];
        if let Some(r) = rest.strip_prefix('|') {
            let mut n = r.find(['|', end]).filter(|n| *n > 0)?;
            label = &r[..n];
            rest = &r[n..];
            if let Some(r) = rest.strip_prefix('|') {
                url.push_str(label);
                n = r.find(['|', end]).filter(|n| *n > 0)?;
                label = &r[..n];
                rest = &r[n..];
            }
        }
        rest = rest.strip_prefix(close)?;
        self.p.pos = self.p.s.len() - rest.len();
        Some(builder::link(parse_inlines(label, false), url, ""))
    }
}
