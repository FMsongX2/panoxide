//! Reads Vimwiki markup.

use super::common::builder::{self, attr, code, plain, row, Inlines};
use super::common::chars::is_alnum;
use super::common::parser::P as Cursor;
use super::common::{numbers, source, with_deep_stack};
use panoxide_core::ast::*;
use panoxide_core::builder::simple_cell;
use panoxide_core::uri::{escape_uri, is_absolute_uri, scan_email, scan_uri};
use panoxide_core::util::stringify;
use panoxide_core::{Env, Input, ReaderOptions, Result};
use std::collections::HashSet;

/// Reads `vimwiki`.
pub fn read_vimwiki(input: &Input, opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let text = source(input, opts);
    with_deep_stack(|| {
        let mut r = Reader { doc: Doc::new(&text), meta: Meta::new() };
        let blocks = r.blocks();
        Ok(Pandoc::new(r.meta, blocks))
    })
}

fn first_line(s: &str) -> &str {
    s.split('\n').next().unwrap_or_default()
}

/// A line that is not part of the text around it.
enum Note<'a> {
    Title(&'a str),
    Date(&'a str),
    Ignored,
}

fn note(s: &str) -> Option<Note<'_>> {
    let l = first_line(s).trim();
    let r = l.strip_prefix('%')?;
    let value = |name| r.strip_prefix(name).filter(|v| v.starts_with(' ')).map(str::trim).filter(|v| !v.is_empty());
    if let Some(v) = value("title") {
        return Some(Note::Title(v));
    }
    if let Some(v) = value("date") {
        return Some(Note::Date(v));
    }
    let ignored = r.starts_with('%') || r == "nohtml" || r == "template" || value("template").is_some();
    ignored.then_some(Note::Ignored)
}

/// Level, whether it is centered, and content of a heading.
fn heading(s: &str) -> Option<(usize, bool, &str)> {
    let l = first_line(s).trim_end();
    let marks = l.trim_start();
    let level = marks.len() - marks.trim_start_matches('=').len();
    let r = marks[level..].strip_prefix(' ')?;
    let content = r.strip_suffix(&marks[..level])?.strip_suffix(' ')?;
    ((1..=6).contains(&level) && !content.ends_with(' ')).then_some((level, marks.len() < l.len(), content))
}

fn is_rule(s: &str) -> bool {
    let l = first_line(s);
    l.len() >= 4 && l.bytes().all(|b| b == b'-')
}

fn is_quote(s: &str) -> bool {
    s.starts_with("    ") && !first_line(s).trim().is_empty()
}

struct Marker {
    indent: usize,
    ordered: bool,
    len: usize,
}

fn list_marker(s: &str) -> Option<Marker> {
    let l = first_line(s);
    let r = l.trim_start_matches(' ');
    let indent = l.len() - r.len();
    let end = r.find(' ')?;
    let mark = &r[..end];
    let ordered = !matches!(mark, "*" | "-");
    let number = mark
        .strip_suffix(')')
        .or_else(|| mark.strip_suffix('.').filter(|m| m.starts_with(|c: char| c.is_ascii_digit())));
    let ok = !ordered || mark == "#" || number.is_some_and(is_list_number);
    ok.then(|| Marker { indent, ordered, len: l.len() - r[end..].trim_start_matches(' ').len() })
}

fn is_list_number(s: &str) -> bool {
    !s.is_empty()
        && (s.bytes().all(|b| b.is_ascii_digit())
            || (s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic())
            || numbers::roman(s).is_some())
}

/// Attributes of preformatted text and images: a class followed by
/// `key="value"` pairs. Words in another form are ignored.
fn attributes(s: &str) -> Attr {
    let mut a = Attr::empty();
    let mut pairs = Vec::new();
    for (i, word) in s.split(' ').enumerate() {
        match word.split_once('=') {
            Some((key, v)) if !key.is_empty() => {
                let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).filter(|v| !v.contains('"'));
                pairs.extend(v.map(|v| (key, v)));
            }
            None if i == 0 && !s.is_empty() => a.1.push(word.to_string()),
            _ => {}
        }
    }
    let mut has_class = false;
    for (key, v) in pairs {
        match key {
            "id" if a.0.is_empty() => a.0 = v.to_string(),
            "class" if !has_class => {
                a.1.push(v.to_string());
                has_class = true;
            }
            "id" | "class" => {}
            _ => a.2.push((key.to_string(), v.to_string())),
        }
    }
    a
}

/// The document and the starts of the last lines that end literal blocks.
#[derive(Clone, Copy)]
struct Doc<'a> {
    text: &'a str,
    last_code_end: usize,
    last_math_end: usize,
}

impl<'a> Doc<'a> {
    fn new(text: &'a str) -> Self {
        let mut doc = Doc { text, last_code_end: 0, last_math_end: 0 };
        let mut pos = 0;
        for l in text.split_inclusive('\n') {
            match l.trim() {
                "}}}" => doc.last_code_end = pos,
                "}}$" => doc.last_math_end = pos,
                _ => {}
            }
            pos += l.len();
        }
        doc
    }

    /// Skips lines that are not part of the text. Unlike empty lines, those
    /// with spaces do not separate paragraphs.
    fn skip_notes(&self, pos: &mut usize, mut each: impl FnMut(Note<'a>)) {
        loop {
            let l = first_line(&self.text[*pos..]);
            match note(l) {
                Some(n) => each(n),
                None if !l.is_empty() && l.trim().is_empty() => {}
                None => return,
            }
            *pos = (*pos + l.len() + 1).min(self.text.len());
        }
    }

    /// The text up to the line `end` and the position after that line.
    fn literal(&self, from: usize, end: &str) -> Option<(&'a str, usize)> {
        let mut pos = from + first_line(&self.text[from..]).len() + 1;
        for l in self.text.get(pos..)?.split_inclusive('\n') {
            if l.trim() == end {
                return Some((&self.text[from..pos], pos + l.len()));
            }
            pos += l.len();
        }
        None
    }

    fn preformatted(&self, pos: usize) -> Option<(Block, usize)> {
        let l = first_line(&self.text[pos..]);
        let r = l.trim_start_matches(' ').strip_prefix("{{{")?;
        if self.last_code_end <= pos {
            return None;
        }
        let (content, end) = self.literal(pos + l.len(), "}}}")?;
        let content = &content[1..];
        let content = content.strip_suffix('\n').unwrap_or(content);
        Some((Block::CodeBlock(attributes(r.trim_end()), content.to_string()), end))
    }

    fn math(&self, pos: usize) -> Option<(Block, usize)> {
        let l = first_line(&self.text[pos..]);
        let mut r = l.trim_start_matches(' ').strip_prefix("{{$")?;
        if self.last_math_end <= pos {
            return None;
        }
        let mut env = "";
        if let Some((e, n)) = r.strip_prefix('%').and_then(|e| e.rfind('%').map(|n| (e, n))) {
            env = &e[..n];
            r = &e[n + 1..];
        }
        let (content, end) = self.literal(pos + l.len() - r.len(), "}}$")?;
        let content = content.trim_start();
        let content = content.strip_suffix('\n').unwrap_or(content);
        if content.is_empty() {
            return None;
        }
        let name = match env {
            "align" | "align*" => "aligned",
            "gather" | "gather*" | "multline" | "multline*" => "gathered",
            other => other,
        };
        let content = match name {
            "" => content.to_string(),
            _ => format!("\\begin{{{name}}}\n{content}\n\\end{{{name}}}"),
        };
        Some((Block::Para(vec![Inline::Math(MathType::DisplayMath, content)]), end))
    }

    /// Whether a block other than a paragraph or a quote starts at `pos`.
    fn starts_block(&self, pos: usize) -> bool {
        let s = &self.text[pos..];
        heading(s).is_some()
            || is_rule(s)
            || list_marker(s).is_some()
            || table_row(s).is_some()
            || definition(s).is_some()
            || self.preformatted(pos).is_some()
            || self.math(pos).is_some()
    }
}

/// The cells of a table row.
fn table_row(s: &str) -> Option<Vec<Vec<Block>>> {
    let line = first_line(s);
    let l = line.trim();
    if l == "|" {
        // Only a row if the table goes on.
        return s.get(line.len() + 1..)?.trim_start_matches(' ').starts_with('|').then(Vec::new);
    }
    if !l.starts_with('|') || !l.ends_with('|') || l.len() < 3 {
        return None;
    }
    let mut ip = InlineParser::line(l);
    ip.p.pos = 1;
    let mut cells = Vec::new();
    while !ip.p.at_end() {
        if ip.p.looking_at("|") {
            return None;
        }
        ip.p.skip_spaces();
        let ils = ip.inlines(Until::Cell).trimmed();
        if !ip.p.eat("|") {
            return None;
        }
        cells.push(plain(ils));
    }
    Some(cells)
}

fn is_separator(s: &str) -> bool {
    let l = first_line(s).trim();
    let cells = l.strip_prefix('|').and_then(|l| l.strip_suffix('|'));
    cells.is_some_and(|l| l.split('|').all(|c| !c.is_empty() && c.bytes().all(|b| b == b'-')))
}

/// Splits a line of a definition list into the term and the definition.
fn definition(s: &str) -> Option<(&str, Option<&str>)> {
    let l = first_line(s).trim_start_matches(' ');
    if !l.contains("::") {
        return None;
    }
    let mut ip = InlineParser::line(l);
    ip.inlines(Until::End);
    let at = ip.separator?;
    let def = &l[at + 2..];
    if def.contains(":: ") || def.ends_with("::") {
        return None;
    }
    Some((l[..at].trim(), (!def.is_empty() || at == 0).then_some(def)))
}

fn parse_line(s: &str) -> Inlines {
    InlineParser::line(s).inlines(Until::End).trimmed()
}

struct Reader<'a> {
    doc: Doc<'a>,
    meta: Meta,
}

impl<'a> Reader<'a> {
    /// Keeps the first title and the first date.
    fn note(&mut self, n: Note) {
        let (key, text) = match n {
            Note::Title(t) => ("title", t),
            Note::Date(t) => ("date", t),
            Note::Ignored => return,
        };
        if !self.meta.contains_key(key) {
            self.meta.insert(key.to_string(), MetaValue::MetaInlines(parse_line(text).0));
        }
    }

    fn skip_notes(&mut self, pos: &mut usize) {
        let doc = self.doc;
        doc.skip_notes(pos, |n| self.note(n));
    }

    fn blocks(&mut self) -> Vec<Block> {
        let mut out = Vec::new();
        let mut pos = 0;
        while pos < self.doc.text.len() {
            self.skip_notes(&mut pos);
            let rest = &self.doc.text[pos..];
            if first_line(rest).trim().is_empty() {
                pos = (pos + first_line(rest).len() + 1).min(self.doc.text.len());
            } else {
                self.block(&mut pos, &mut out);
            }
        }
        out
    }

    fn block(&mut self, pos: &mut usize, out: &mut Vec<Block>) {
        let rest = &self.doc.text[*pos..];
        if let Some((level, centered, content)) = heading(rest) {
            *pos += first_line(rest).len() + 1;
            let ils = parse_line(content);
            let id = match stringify(&ils.0) {
                s if s.is_empty() => "section".to_string(),
                s => s,
            };
            let classes = if centered { vec!["justcenter".to_string()] } else { Vec::new() };
            out.push(Block::Header(level as i64, Attr(id, classes, Vec::new()), ils.0));
        } else if is_rule(rest) {
            *pos += first_line(rest).len() + 1;
            out.push(Block::HorizontalRule);
        } else if let Some(m) = list_marker(rest) {
            out.push(self.list(pos, m));
        } else if !self.literal_or_table(pos, out) {
            let quote = is_quote(rest);
            if !quote && definition(rest).is_some() {
                out.push(self.definitions(pos));
                return;
            }
            let ils = self.paragraph(pos, if quote { Context::Quote } else { Context::Paragraph });
            if !ils.is_empty() {
                out.push(if quote { Block::BlockQuote(vec![Block::Plain(ils.0)]) } else { Block::Para(ils.0) });
            }
        }
        *pos = (*pos).min(self.doc.text.len());
    }

    fn literal_or_table(&mut self, pos: &mut usize, out: &mut Vec<Block>) -> bool {
        if let Some((b, end)) = self.doc.preformatted(*pos).or_else(|| self.doc.math(*pos)) {
            *pos = end;
            out.push(b);
            return true;
        }
        let Some(first) = table_row(&self.doc.text[*pos..]) else { return false };
        let centered = self.doc.text[*pos..].starts_with(' ');
        let next =
            |pos: &mut usize| *pos = (*pos + first_line(&self.doc.text[*pos..]).len() + 1).min(self.doc.text.len());
        next(pos);
        let has_head = is_separator(&self.doc.text[*pos..]);
        while is_separator(&self.doc.text[*pos..]) && has_head {
            next(pos);
        }
        let has_columns = !first.is_empty();
        let mut rows = vec![first];
        while let Some(r) = table_row(&self.doc.text[*pos..]) {
            rows.push(r);
            next(pos);
        }
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut rows = rows.into_iter().map(|mut r| {
            r.resize(width, Vec::new());
            row(r.into_iter().map(simple_cell).collect())
        });
        let head = has_head.then(|| rows.next()).flatten();
        let head = head.or_else(|| has_columns.then(|| row(vec![simple_cell(Vec::new()); width])));
        let t = builder::simple_table(builder::default_specs(width), Vec::from_iter(head), rows.collect());
        out.push(if centered { Block::Div(attr("", &["center"], &[]), vec![t]) } else { t });
        true
    }

    /// Text up to the end of the paragraph.
    fn paragraph(&mut self, pos: &mut usize, context: Context) -> Inlines {
        let mut ip = InlineParser::new(self.doc.text, Some((self.doc, context)));
        ip.p.pos = *pos;
        ip.p.skip_spaces();
        let ils = ip.inlines(Until::End).trimmed();
        *pos = ip.p.pos + 1;
        for n in std::mem::take(&mut ip.notes) {
            self.note(n);
        }
        ils
    }

    fn definitions(&mut self, pos: &mut usize) -> Block {
        let mut items: Vec<(Vec<Inline>, Vec<Vec<Block>>)> = Vec::new();
        while let Some((term, def)) = Some(&self.doc.text[*pos..]).filter(|s| !is_quote(s)).and_then(definition) {
            *pos = (*pos + first_line(&self.doc.text[*pos..]).len() + 1).min(self.doc.text.len());
            if !term.is_empty() || items.is_empty() {
                items.push((parse_line(term).0, Vec::new()));
            }
            if let (Some(def), Some(last)) = (def, items.last_mut()) {
                last.1.push(plain(parse_line(def)));
            }
        }
        Block::DefinitionList(items)
    }

    /// A list and the ones nested in it. Items indented less than `first` but
    /// more than the items around the list belong to an outer list.
    fn list(&mut self, pos: &mut usize, first: Marker) -> Block {
        let ordered = first.ordered;
        let mut items = Vec::new();
        let mut m = first;
        loop {
            *pos += m.len;
            let mut content = self.item(pos);
            let mut next = list_marker(&self.doc.text[*pos..]);
            if let Some(sub) = next.take_if(|n| n.indent > m.indent) {
                content.push(self.list(pos, sub));
                next = list_marker(&self.doc.text[*pos..]);
            }
            items.push(content);
            match next {
                Some(n) if n.indent >= m.indent => m = n,
                _ => break,
            }
        }
        if ordered {
            Block::OrderedList(ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim), items)
        } else {
            Block::BulletList(items)
        }
    }

    fn item(&mut self, pos: &mut usize) -> Vec<Block> {
        let mut out = Vec::new();
        let mut todo = None;
        let mark = self.doc.text[*pos..].strip_prefix('[').and_then(|r| {
            let c = r.chars().next()?;
            r[c.len_utf8()..].starts_with("] ").then_some(c)
        });
        if let Some(n) = mark.and_then(|c| " .oOX".find(c)) {
            todo = Some(Inline::Span(attr("", &[&format!("done{n}")], &[]), Vec::new()));
            *pos += 4;
        }
        loop {
            let space = todo.is_some() && self.doc.text[*pos..].starts_with(' ');
            let ils = self.paragraph(pos, Context::Item);
            *pos = (*pos).min(self.doc.text.len());
            let mut content = Inlines::from_iter(todo.take());
            if space && !ils.is_empty() {
                content.push(Inline::Space);
            }
            content.append(ils);
            out.extend(plain(content));
            self.skip_notes(pos);
            while list_marker(&self.doc.text[*pos..]).is_none() && self.literal_or_table(pos, &mut out) {
                self.skip_notes(pos);
            }
            if !self.doc.continues_item(*pos) {
                return out;
            }
        }
    }
}

impl Doc<'_> {
    /// Whether the line at `pos` is text of the list item before it.
    fn continues_item(&self, pos: usize) -> bool {
        let s = &self.text[pos..];
        s.starts_with(' ') && !first_line(s).trim().is_empty() && !self.starts_block(pos)
    }
}

/// What a paragraph belongs to, which decides on the lines that continue it.
#[derive(Clone, Copy, PartialEq)]
enum Context {
    Paragraph,
    Quote,
    Item,
}

#[derive(Clone, Copy, PartialEq)]
enum Until {
    End,
    Cell,
    /// The end of the alternative text of an image without attributes.
    Alt,
    /// The end of the alternative text of an image with attributes.
    Pipe,
    Closing(&'static str),
}

struct InlineParser<'a> {
    p: Cursor<'a, ()>,
    context: Option<(Doc<'a>, Context)>,
    /// Openers known not to be closed.
    failed: HashSet<(usize, &'static str)>,
    notes: Vec<Note<'a>>,
    /// Position of the last `::` outside other markup.
    separator: Option<usize>,
    depth: usize,
}

impl<'a> InlineParser<'a> {
    fn new(s: &'a str, context: Option<(Doc<'a>, Context)>) -> Self {
        let p = Cursor::new(s, ());
        InlineParser { p, context, failed: HashSet::new(), notes: Vec::new(), separator: None, depth: 0 }
    }

    /// A parser for a single line.
    fn line(s: &'a str) -> Self {
        Self::new(s, None)
    }

    fn inlines(&mut self, until: Until) -> Inlines {
        self.depth += 1;
        let mut out = Inlines::new();
        while let Some(c) = self.p.peek() {
            match (until, c) {
                (Until::Cell | Until::Pipe, '|') => break,
                (Until::Alt, '|' | '}') if c == '|' || self.p.looking_at("}}") => break,
                (Until::Closing(s), _) if self.closes(s) => break,
                (Until::Closing("~~"), '~') if !out.is_empty() && !self.p.looking_at("~~") => break,
                (Until::Closing("]]") | Until::End, '\n') => match self.next_line() {
                    Some(pos) => {
                        self.p.pos = pos;
                        self.p.skip_spaces();
                        out.push(Inline::SoftBreak);
                    }
                    None => break,
                },
                (_, '\n') => break,
                (_, ' ') => {
                    self.p.skip_spaces();
                    if !self.p.looking_at("\n") {
                        out.push(Inline::Space);
                    }
                }
                (_, ':') if self.depth == 1 && self.at_separator() => {
                    self.separator = Some(self.p.pos);
                    self.p.pos += 2;
                    out.push_str("::");
                }
                _ => self.inline(c, &mut out),
            }
        }
        self.depth -= 1;
        out
    }

    /// The position where the paragraph goes on after the current line.
    fn next_line(&mut self) -> Option<usize> {
        let (doc, context) = self.context?;
        let mut pos = self.p.pos + 1;
        let mut notes = Vec::new();
        doc.skip_notes(&mut pos, |n| notes.push(n));
        let s = &doc.text[pos..];
        let continues = match context {
            Context::Item => doc.continues_item(pos),
            _ if first_line(s).trim().is_empty() || doc.starts_block(pos) => false,
            Context::Quote => is_quote(s),
            Context::Paragraph => !is_quote(s),
        };
        if !continues {
            return None;
        }
        self.notes.append(&mut notes);
        Some(pos)
    }

    fn at_separator(&self) -> bool {
        self.p.rest().strip_prefix("::").is_some_and(|r| r.is_empty() || r.starts_with([' ', '\t']))
    }

    fn closes(&self, delim: &str) -> bool {
        self.p.looking_at(delim) && (!matches!(delim, "*" | "_") || !self.p.rest()[1..].starts_with(is_alnum))
    }

    fn inline(&mut self, c: char, out: &mut Inlines) {
        let start = self.p.pos;
        let rest = self.p.rest();
        if let Some((n, text)) = scan_uri(rest) {
            self.p.pos += n;
            out.push(builder::link(Inlines::str(text), escape_uri(&rest[..n]), ""));
            return;
        }
        if let Some((n, text)) = scan_email(rest) {
            self.p.pos += n;
            let url = format!("mailto:{text}");
            out.push(builder::link(Inlines::str(text), url, ""));
            return;
        }
        let found = match c {
            '*' => self.enclosed("*").map(|ils| {
                let id = stringify(&ils.0).trim().to_string();
                out.push(Inline::Span(Attr(id, Vec::new(), Vec::new()), Vec::new()));
                Inline::Strong(ils.0)
            }),
            '_' => self.enclosed("_").map(|i| Inline::Emph(i.0)),
            '~' => self.enclosed("~~").map(|i| Inline::Strikeout(i.0)),
            '^' => self.enclosed("^").map(|i| Inline::Superscript(i.0)),
            ',' => self.enclosed(",,").map(|i| Inline::Subscript(i.0)),
            '`' => self.verbatim('`').map(code),
            '$' => self.verbatim('$').map(|s| Inline::Math(MathType::InlineMath, s.to_string())),
            '[' => self.link(),
            '{' => self.image(),
            ':' => {
                if self.tags(out) {
                    return;
                }
                None
            }
            'T' if self.p.eat("TODO:") => {
                Some(Inline::Span(attr("", &["todo"], &[]), vec![Inline::Str("TODO:".into())]))
            }
            _ => {
                self.p.next();
                if !is_special(c) {
                    self.p.take_while(|c| !is_special(c));
                }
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

    fn enclosed(&mut self, delim: &'static str) -> Option<Inlines> {
        let start = self.p.pos;
        if self.failed.contains(&(start, delim)) || !self.p.eat(delim) {
            return None;
        }
        let words = matches!(delim, "*" | "_");
        if !self.closes(delim) && !(words && self.p.looking_at(" ")) {
            let content = self.inlines(Until::Closing(delim));
            if self.closes(delim) && !(words && content.0.last() == Some(&Inline::Space)) {
                self.p.eat(delim);
                return Some(content);
            }
        }
        self.p.pos = start;
        self.failed.insert((start, delim));
        None
    }

    fn verbatim(&mut self, delim: char) -> Option<&'a str> {
        let r = &self.p.rest()[1..];
        let n = r.find([delim, '\n']).filter(|n| *n > 0)?;
        if !r[n..].starts_with(delim) {
            return None;
        }
        self.p.pos += n + 2;
        Some(&r[..n])
    }

    /// `:tag1:tag2:`
    fn tags(&mut self, out: &mut Inlines) -> bool {
        let r = &self.p.rest()[1..];
        let r = &r[..r.find([' ', '\t', '\n']).unwrap_or(r.len())];
        let Some(tags) = r.strip_suffix(':') else { return false };
        if tags.split(':').any(str::is_empty) {
            return false;
        }
        for (i, tag) in tags.split(':').enumerate() {
            if i > 0 {
                out.push(Inline::Space);
            }
            out.push(Inline::Span(attr(&format!("-{tag}"), &[], &[]), vec![Inline::Str(String::new())]));
            out.push(Inline::Span(attr(tag, &["tag"], &[]), vec![Inline::Str(tag.to_string())]));
        }
        self.p.pos += r.len() + 1;
        true
    }

    /// `[[target]]` or `[[target|label]]`
    fn link(&mut self) -> Option<Inline> {
        let r = self.p.rest().strip_prefix("[[")?;
        let n = r.find(']').filter(|n| r[*n..].starts_with("]]"))?;
        let start = self.p.pos;
        if self.failed.contains(&(start, "[[")) {
            return None;
        }
        let (target, label) = match r[..n].split_once('|') {
            None => {
                self.p.pos += n + 4;
                (&r[..n], Inlines::str(&r[..n]))
            }
            Some((target, _)) => {
                self.p.pos += target.len() + 3;
                let label = self.inlines(Until::Closing("]]"));
                if !self.p.eat("]]") {
                    self.p.pos = start;
                    self.failed.insert((start, "[["));
                    return None;
                }
                (target, label)
            }
        };
        let url = local_target(target).unwrap_or_else(|| match target.strip_prefix("diary:") {
            Some(day) => format!("diary/{day}"),
            None => target.to_string(),
        });
        let external = is_absolute_uri(target) && !target.starts_with("local:") && !target.starts_with("diary:");
        let classes = if external { Vec::new() } else { vec!["wikilink".to_string()] };
        Some(Inline::Link(Attr(String::new(), classes, Vec::new()), label.0, Target(url, String::new())))
    }

    /// `{{source|alternative text|attributes}}`
    fn image(&mut self) -> Option<Inline> {
        let start = self.p.pos;
        let r = self.p.rest().strip_prefix("{{")?;
        let raw = &r[..r.find("}}").filter(|n| !r[..*n].contains('\n'))?];
        if self.failed.contains(&(start, "{{")) {
            return None;
        }
        let url = raw.split('|').next()?;
        let mut alt = Inlines::str("");
        let mut a = Attr::empty();
        self.p.pos += 2 + url.len();
        let mut ok = true;
        if raw.len() > url.len() {
            self.p.pos += 1;
            let with_attributes = raw[url.len() + 1..].contains('|');
            alt = self.inlines(if with_attributes { Until::Pipe } else { Until::Alt });
            if with_attributes {
                ok = self.p.eat("|");
                let r = self.p.rest();
                let n = r.find("}}").unwrap_or(r.len());
                a = attributes(r[..n].split('|').next()?);
                self.p.pos += n;
            }
        }
        if !ok || !self.p.eat("}}") {
            self.p.pos = start;
            self.failed.insert((start, "{{"));
            return None;
        }
        let url = local_target(url).unwrap_or_else(|| url.to_string());
        Some(Inline::Image(a, alt.0, Target(url, String::new())))
    }
}

fn local_target(target: &str) -> Option<String> {
    target.strip_prefix("local:").map(|p| format!("file:{p}"))
}

fn is_special(c: char) -> bool {
    " \t\n*_=-#[]{}`$|:%^,~".contains(c)
}
