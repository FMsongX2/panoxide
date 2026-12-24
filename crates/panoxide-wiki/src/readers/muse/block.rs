//! Block structure.

use super::inline::{anchor_name, get, literal_format, tag, InlineParser, Lines, Until};
use super::{is_amuse, note_marker};
use crate::readers::common::builder::{self, attr, plain, row, Inlines};
use crate::readers::common::headings::HeadingIds;
use crate::readers::common::{notes, numbers, parse_error};
use panoxide_core::ast::*;
use panoxide_core::builder::simple_cell;
use panoxide_core::walk::Visitor;
use panoxide_core::{ReaderOptions, Result};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The surroundings of a block.
pub struct Context<'c> {
    /// Column where the content starts.
    column: usize,
    kind: Kind<'c>,
    parent: Option<&'c Context<'c>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind<'c> {
    Root,
    /// A list item or a note.
    Item,
    /// A definition, which ends at another one of the same term.
    Definition,
    /// Up to a line with this closing tag.
    Tag(&'c str),
}

pub struct Reader<'a> {
    text: &'a str,
    opts: &'a ReaderOptions,
    pub amuse: bool,
    /// Markers of the notes that can be referred to.
    pub known: Rc<HashSet<&'a str>>,
    pub notes: HashMap<&'a str, Vec<Block>>,
    /// Positions after opening markup that is not closed.
    pub unclosed: RefCell<HashSet<(usize, bool)>>,
    ids: HeadingIds,
}

pub fn first_line(s: &str) -> &str {
    s.split('\n').next().unwrap_or_default()
}

pub fn is_blank(s: &str) -> bool {
    first_line(s).trim().is_empty()
}

fn indent(s: &str) -> usize {
    s.len() - s.trim_start_matches(' ').len()
}

#[derive(Clone, Copy, PartialEq)]
enum Marker {
    Bullet,
    Ordered(ListNumberStyle),
}

/// The kind of a list item, its number and the length of the marker.
fn list_marker(s: &str, like: Option<Marker>) -> Option<(Marker, i64, usize)> {
    let l = first_line(s);
    let end = l.find(' ').unwrap_or(l.len());
    if &l[..end] == "-" && like.is_none_or(|l| l == Marker::Bullet) {
        return Some((Marker::Bullet, 0, 1));
    }
    let mark = l[..end].strip_suffix('.')?;
    let letter = |upper: bool| {
        let b = mark.as_bytes();
        let ok = b.len() == 1 && if upper { b[0].is_ascii_uppercase() } else { b[0].is_ascii_lowercase() };
        ok.then(|| (b[0].to_ascii_lowercase() - b'a') as i64 + 1)
    };
    let roman = |upper: bool| {
        let ok = mark.bytes().all(|b| if upper { b.is_ascii_uppercase() } else { b.is_ascii_lowercase() });
        numbers::roman(mark).filter(|_| ok)
    };
    use ListNumberStyle::*;
    [Decimal, LowerRoman, UpperRoman, LowerAlpha, UpperAlpha].into_iter().find_map(|style| {
        if like.is_some_and(|l| l != Marker::Ordered(style)) {
            return None;
        }
        let number = match style {
            Decimal => Some(mark).filter(|m| m.bytes().all(|b| b.is_ascii_digit()))?.parse().ok(),
            LowerRoman | UpperRoman => roman(style == UpperRoman),
            _ => letter(style == UpperAlpha),
        }?;
        Some((Marker::Ordered(style), number, end))
    })
}

fn heading_level(s: &str) -> Option<usize> {
    let n = s.bytes().take_while(|b| *b == b'*').count();
    (n > 0 && s[n..].starts_with(' ')).then_some(n)
}

/// Identifier, level and length of the marker of a heading. The identifier is
/// an anchor on the line before.
fn heading(s: &str) -> Option<(&str, usize, usize)> {
    let id = anchor_name(s).filter(|n| s[*n..].starts_with('\n'));
    let start = id.map_or(0, |n| n + 1);
    let level = heading_level(&s[start..])?;
    Some((id.map_or("", |n| &s[1..n]), level, start + level))
}

fn is_rule(s: &str) -> bool {
    let l = first_line(s).trim_end();
    l.len() >= 4 && l.bytes().all(|b| b == b'-')
}

fn is_comment(s: &str) -> bool {
    s.strip_prefix(';').is_some_and(|r| r.starts_with([' ', '\n']) || r.is_empty())
}

fn is_definition(s: &str) -> bool {
    s.strip_prefix("::").is_some_and(|r| r.starts_with([' ', '\n']))
}

/// Text after the `>` of a verse line.
fn line_block_text(s: &str) -> Option<&str> {
    let r = s.strip_prefix('>')?;
    r.strip_prefix(' ').or_else(|| (r.is_empty() || r.starts_with('\n')).then_some(r))
}

/// Removes the indentation all lines have in common.
fn dedent(s: &str) -> String {
    let first = first_line(s);
    let on_tag_line = !first.trim().is_empty();
    let s = if on_tag_line { s.trim_start_matches(' ') } else { s.strip_prefix('\n').unwrap_or(s) };
    let min =
        if on_tag_line { 0 } else { s.split('\n').filter(|l| !l.trim().is_empty()).map(indent).min().unwrap_or(0) };
    let lines: Vec<&str> = s.split('\n').map(|l| &l[min.min(indent(l))..]).collect();
    let out = lines.join("\n");
    out.strip_suffix('\n').map(str::to_string).unwrap_or(out)
}

impl<'a> Reader<'a> {
    pub fn new(text: &'a str, opts: &'a ReaderOptions, known: Rc<HashSet<&'a str>>) -> Self {
        Reader {
            text,
            opts,
            amuse: is_amuse(opts),
            known,
            notes: HashMap::new(),
            unclosed: RefCell::default(),
            ids: HeadingIds::default(),
        }
    }

    fn next_line(&self, pos: usize) -> usize {
        self.text[pos..].find('\n').map_or(self.text.len(), |n| pos + n + 1)
    }

    fn column(&self, pos: usize) -> usize {
        self.text[..pos].len() - self.text[..pos].rfind('\n').map_or(0, |i| i + 1)
    }

    pub fn document(&mut self) -> Result<Pandoc> {
        let mut meta = Meta::new();
        let mut pos = 0;
        while let Some(r) = self.text[pos..].strip_prefix('#') {
            let n = r.find(|c: char| !(c.is_ascii_alphabetic() || c == '-')).unwrap_or(r.len());
            if n == 0 {
                break;
            }
            let after = r[n..].chars().next().unwrap_or('\n');
            if after != ' ' {
                return Err(parse_error(self.text, pos + 1 + n, &format!("{after:?}")));
            }
            let key = if &r[..n] == "cover" { "cover-image" } else { &r[..n] };
            let lines = if self.amuse { Lines::Directive } else { Lines::Single };
            pos += 1 + n + indent(&r[n..]);
            let value = self.inlines(&mut pos, lines)?;
            meta.insert(key.to_string(), MetaValue::MetaInlines(value.0));
            pos = self.next_line(pos);
            while pos < self.text.len() && is_blank(&self.text[pos..]) {
                pos = self.next_line(pos);
            }
        }
        let root = Context { column: 0, kind: Kind::Root, parent: None };
        let blocks = self.blocks(&mut pos, &root)?;
        Ok(Pandoc::new(meta, blocks))
    }

    fn inlines(&self, pos: &mut usize, lines: Lines) -> Result<Inlines> {
        let mut ip = InlineParser::new(self, self.text, *pos, lines);
        let ils = ip.inlines(Until::End);
        *pos = ip.pos;
        ip.result(ils.trimmed())
    }

    /// Blocks from `pos`, which is at the start of a line or of the text of a
    /// list item, up to the end of the surrounding block. `pos` is then at the
    /// line after the last block.
    fn blocks(&mut self, pos: &mut usize, context: &Context) -> Result<Vec<Block>> {
        let mut out = Vec::new();
        let is_item = matches!(context.kind, Kind::Item | Kind::Definition);
        let mut inside = is_item;
        // Whether the line continues a paragraph if nothing else starts there.
        let mut after_text = false;
        loop {
            let start = *pos;
            while *pos < self.text.len() && is_blank(&self.text[*pos..]) {
                *pos = self.next_line(*pos);
                inside = false;
                after_text = false;
            }
            let rest = &self.text[*pos..];
            let n = indent(rest);
            let ended = rest.is_empty()
                || match context.kind {
                    Kind::Root => false,
                    Kind::Tag(close) => self.closes(*pos, close, context.column),
                    _ if inside => false,
                    _ => {
                        n < context.column
                            || (context.kind == Kind::Definition && is_definition(&rest[n..]))
                            || (after_text && !self.starts_block(*pos, context))
                            || self.closes_outer(*pos, context)
                    }
                };
            if ended {
                if is_item {
                    *pos = start;
                }
                return Ok(out);
            }
            if !inside && is_comment(rest) {
                *pos = self.next_line(*pos);
                after_text = false;
                continue;
            }
            self.block(pos, context, &mut out)?;
            inside = false;
            after_text = matches!(out.last(), Some(Block::Para(_)));
        }
    }

    /// Whether the line at `pos` closes an element around `context`.
    fn closes_outer(&self, pos: usize, context: &Context) -> bool {
        let mut c = context.parent;
        while let Some(p) = c {
            if matches!(p.kind, Kind::Tag(close) if indent(&self.text[pos..]) == p.column && self.closes(pos, close, 0))
            {
                return true;
            }
            c = p.parent;
        }
        false
    }

    fn closes(&self, pos: usize, close: &str, column: usize) -> bool {
        let l = first_line(&self.text[pos..]);
        l.trim() == close && indent(l) >= column
    }

    /// Whether the line at `pos` does not belong to the paragraph before it.
    pub fn ends_paragraph(&self, pos: usize, context: &Context) -> bool {
        let rest = &self.text[pos..];
        if is_comment(rest) || self.closes_outer(pos, context) {
            return true;
        }
        if matches!(context.kind, Kind::Tag(close) if self.closes(pos, close, context.column)) {
            return true;
        }
        let n = indent(rest);
        let mut c = Some(context);
        while let Some(p) = c {
            if n >= p.column && self.starts_block(pos, p) {
                return true;
            }
            c = p.parent;
        }
        false
    }

    /// Whether something other than a paragraph starts on the line at `pos`.
    fn starts_block(&self, pos: usize, context: &Context) -> bool {
        let at = pos + indent(&self.text[pos..]);
        let s = &self.text[at..];
        let column = self.column(at);
        let root = context.kind == Kind::Root && column == 0;
        (root && (heading(s).is_some() || (self.amuse && self.note(s).is_some())))
            || (column == context.column && (is_rule(s) || self.preformatted(at).is_some()))
            || line_block_text(s).is_some()
            || (column > 0 && list_marker(s, None).is_some())
            || self.literal_element(at).is_some()
            || self.container(at, context).is_some()
            || self.verse(at).is_some()
            || self.term(at).is_some()
            || self.table_line(at, context).is_some()
            || self.grid_table(at).is_some()
    }

    /// The marker of a note whose text starts at `s`.
    fn note(&self, s: &'a str) -> Option<&'a str> {
        let n = note_marker(s)?;
        s[n..].starts_with([' ', '\n']).then_some(&s[..n])
    }

    fn block(&mut self, pos: &mut usize, context: &Context, out: &mut Vec<Block>) -> Result<()> {
        let at = *pos + indent(&self.text[*pos..]);
        let s = &self.text[at..];
        let column = self.column(at);
        if context.kind == Kind::Root && column == 0 {
            if let Some((id, level, len)) = heading(s) {
                *pos = at + len;
                let lines = if self.amuse { Lines::Paragraph(context) } else { Lines::Single };
                *pos += indent(&self.text[*pos..]);
                let content = self.inlines(pos, lines)?;
                *pos = self.next_line(*pos);
                out.push(self.heading(level as i64, id, content));
                return Ok(());
            }
            if let Some(marker) = self.note(s) {
                *pos = at + marker.len();
                let content = if self.amuse {
                    let item = Context { column: marker.len() + 1, kind: Kind::Item, parent: Some(context) };
                    self.blocks(pos, &item)?
                } else {
                    self.note_paragraphs(pos)?
                };
                self.notes.entry(marker).or_insert(content);
                return Ok(());
            }
        }
        if column == context.column {
            if is_rule(s) {
                *pos = self.next_line(at);
                out.push(Block::HorizontalRule);
                return Ok(());
            }
            if let Some((b, end)) = self.preformatted(at) {
                *pos = end;
                out.push(b);
                return Ok(());
            }
        }
        if column > 0 {
            if let Some((marker, number, len)) = list_marker(s, None) {
                out.push(self.list(pos, at, (marker, number, len), context)?);
                return Ok(());
            }
        }
        if let Some((b, end)) = self.literal_element(at) {
            *pos = end;
            out.extend(b);
            return Ok(());
        }
        if let Some((name, close, start)) = self.container(at, context) {
            let inner = Context { column: context.column, kind: Kind::Tag(close), parent: Some(context) };
            let saved = (self.ids.clone(), out.len());
            *pos = start;
            let blocks = self.blocks(pos, &inner)?;
            if *pos < self.text.len() {
                *pos = self.next_line(*pos);
                match name {
                    "quote" => out.push(Block::BlockQuote(blocks)),
                    "biblio" | "play" => out.push(Block::Div(attr("", &[name], &[]), blocks)),
                    _ => out.extend(blocks),
                }
                return Ok(());
            }
            self.ids = saved.0;
        }
        if let Some((lines, end)) = self.verse(at) {
            let mut content = Vec::new();
            let mut reached = 0;
            for start in lines {
                // Inline elements can extend over several lines.
                if start >= reached {
                    reached = start;
                    content.push(self.verse_line(&mut reached)?.0);
                }
            }
            *pos = end;
            out.push(Block::LineBlock(content));
            return Ok(());
        }
        if line_block_text(s).is_some() {
            let mut lines = Vec::new();
            let mut p = *pos;
            loop {
                let l = &self.text[p..];
                let n = indent(l);
                let Some(text) = line_block_text(&l[n..]) else { break };
                if !lines.is_empty() && n != column {
                    break;
                }
                p = self.text.len() - text.len();
                lines.push(self.verse_line(&mut p)?.0);
                p = self.next_line(p);
            }
            *pos = p;
            out.push(Block::LineBlock(lines));
            return Ok(());
        }
        if self.term(at).is_some() {
            out.push(self.definitions(pos, at, context)?);
            return Ok(());
        }
        if let Some((b, end)) = self.grid_table(at) {
            *pos = end;
            out.push(self.grid_rows(b)?);
            return Ok(());
        }
        if self.table_line(at, context).is_some() {
            out.push(self.table(pos, at, context));
            return Ok(());
        }
        let quote = context.kind == Kind::Root && (2..6).contains(&(at - *pos)) && self.column(*pos) == 0;
        *pos = at;
        let content = self.inlines(pos, Lines::Paragraph(context))?;
        *pos = self.next_line(*pos);
        if !content.is_empty() {
            let para = Block::Para(content.0);
            out.push(if quote { Block::BlockQuote(vec![para]) } else { para });
        }
        Ok(())
    }

    fn heading(&mut self, level: i64, id: &str, content: Inlines) -> Block {
        // The markers of notes are part of the identifier.
        let mut text = content.0.clone();
        MarkersAsText.inlines(&mut text);
        match self.ids.heading(self.opts, level, attr(id, &[], &[]), text) {
            Block::Header(level, a, _) => Block::Header(level, a, content.0),
            b => b,
        }
    }

    /// The paragraphs of a note, up to the next note.
    fn note_paragraphs(&mut self, pos: &mut usize) -> Result<Vec<Block>> {
        let mut out = Vec::new();
        let context = Context { column: 0, kind: Kind::Item, parent: None };
        loop {
            while *pos < self.text.len() && is_blank(&self.text[*pos..]) {
                *pos = self.next_line(*pos);
            }
            let rest = &self.text[*pos..];
            if rest.is_empty() || (self.column(*pos) == 0 && self.note(rest).is_some()) {
                return Ok(out);
            }
            *pos += indent(rest);
            let content = self.inlines(pos, Lines::Paragraph(&context))?;
            *pos = self.next_line(*pos);
            out.push(Block::Para(content.0));
        }
    }

    /// Preformatted text between triple braces.
    fn preformatted(&self, at: usize) -> Option<(Block, usize)> {
        let r = self.text[at..].strip_prefix("{{{")?;
        let n = r.find("}}}")?;
        let mut end = at + n + 6;
        end += indent(&self.text[end..]);
        if self.text[end..].starts_with('\n') {
            end += 1;
        }
        Some((Block::CodeBlock(Attr::empty(), dedent(&r[..n])), end))
    }

    /// Elements that contain unparsed text.
    fn literal_element(&self, at: usize) -> Option<(Option<Block>, usize)> {
        let s = &self.text[at..];
        let (name, attrs, n) = tag(s)?;
        let close = match name {
            "example" => "</example>",
            "literal" if is_blank(&s[n..]) => "</literal>",
            "comment" => "</comment>",
            _ => return None,
        };
        let len = s[n..].find(close)?;
        let content = &s[n..n + len];
        let end = at + n + len + close.len();
        if !is_blank(&self.text[end..]) {
            return None;
        }
        let b = match name {
            "example" => {
                let id = get(&attrs, "id").unwrap_or_default().to_string();
                let classes = get(&attrs, "class").unwrap_or_default().split_whitespace().map(str::to_string);
                let kvs = attrs.iter().filter(|(k, _)| *k != "id" && *k != "class");
                let kvs = kvs.map(|(k, v)| (k.to_string(), v.to_string())).collect();
                Some(Block::CodeBlock(Attr(id, classes.collect(), kvs), dedent(content)))
            }
            "literal" => {
                let content = format!("\n{}", content.trim_start_matches([' ', '\n']));
                let skipped = self.text[at + n..at + n + len].len() + 1 - content.len();
                let first = self.text[..at + n + skipped].rfind('\n').map_or(0, |i| i + 1);
                let content = dedent(&format!("\n{}", &self.text[first..at + n + len]));
                Some(Block::RawBlock(literal_format(&attrs).into(), content))
            }
            _ => None,
        };
        Some((b, self.next_line(end)))
    }

    /// Elements that contain other blocks: the name, the closing tag and the
    /// position after the line of the opening tag.
    fn container(&self, at: usize, context: &Context) -> Option<(&'static str, &'static str, usize)> {
        let (name, _, n) = tag(&self.text[at..])?;
        let (name, close) = match name {
            "quote" => ("quote", "</quote>"),
            "center" => ("center", "</center>"),
            "right" => ("right", "</right>"),
            "biblio" if self.amuse => ("biblio", "</biblio>"),
            "play" if self.amuse => ("play", "</play>"),
            _ => return None,
        };
        if !is_blank(&self.text[at + n..]) {
            return None;
        }
        let start = self.next_line(at + n);
        // Find the line with the matching closing tag.
        let mut depth = 0;
        for l in self.text[start..].split('\n') {
            let t = l.trim();
            if t == close && indent(l) >= context.column {
                if depth == 0 {
                    return Some((name, close, start));
                }
                depth -= 1;
            } else if t.starts_with('<') && tag(t).is_some_and(|(n, _, len)| n == name && len == t.len()) {
                depth += 1;
            }
        }
        None
    }

    /// The starts of the lines of a `<verse>` and the position after it.
    fn verse(&self, at: usize) -> Option<(Vec<usize>, usize)> {
        let (name, _, n) = tag(&self.text[at..])?;
        if name != "verse" || !is_blank(&self.text[at + n..]) {
            return None;
        }
        let column = self.column(at);
        let mut pos = self.next_line(at + n);
        let mut lines = Vec::new();
        while pos < self.text.len() {
            let l = first_line(&self.text[pos..]);
            let blank = l.trim().is_empty();
            if !blank && indent(l) < column {
                return None;
            }
            if l.trim() == "</verse>" {
                return Some((lines, self.next_line(pos)));
            }
            lines.push(pos + column.min(indent(l)));
            pos = self.next_line(pos);
        }
        None
    }

    /// One line of verse, in which indentation is kept.
    fn verse_line(&self, pos: &mut usize) -> Result<Inlines> {
        let n = indent(&self.text[*pos..]);
        let blank = is_blank(&self.text[*pos..]);
        *pos += n;
        let content = self.inlines(pos, Lines::Single)?;
        if n == 0 || blank {
            return Ok(content);
        }
        let mut out = Inlines::str("\u{a0}".repeat(n));
        out.append(content);
        Ok(out)
    }

    fn list(
        &mut self,
        pos: &mut usize,
        mut at: usize,
        first: (Marker, i64, usize),
        context: &Context,
    ) -> Result<Block> {
        let column = self.column(at);
        let (marker, number, mut len) = first;
        let mut items = Vec::new();
        loop {
            *pos = at + len;
            let item = Context { column: column + len + 1, kind: Kind::Item, parent: Some(context) };
            items.push(self.blocks(pos, &item)?);
            let next = self.next_item(*pos, column);
            match next.and_then(|at| list_marker(&self.text[at..], Some(marker)).map(|(.., n)| (at, n))) {
                Some(next) => (at, len) = next,
                None => break,
            }
        }
        Ok(match marker {
            Marker::Bullet => Block::BulletList(items),
            Marker::Ordered(style) => Block::OrderedList(ListAttributes(number, style, ListNumberDelim::Period), items),
        })
    }

    /// Where the next item of a list may start: there can be one blank line
    /// in between and the indentation has to be the same.
    fn next_item(&self, mut pos: usize, column: usize) -> Option<usize> {
        if is_blank(&self.text[pos..]) {
            pos = self.next_line(pos);
        }
        let rest = &self.text[pos..];
        (!is_blank(rest) && indent(rest) == column).then_some(pos + column)
    }

    /// The term of a definition list and the position after the colons.
    fn term(&self, at: usize) -> Option<(Inlines, usize)> {
        let column = self.column(at);
        if (column == 0 && self.amuse) || !self.text[at..].contains("::") {
            return None;
        }
        let mut ip = InlineParser::new(self, self.text, at, Lines::Single);
        let term = ip.inlines(Until::Colons);
        ip.rest().starts_with("::").then(|| (term.trimmed(), ip.pos + 2))
    }

    fn definitions(&mut self, pos: &mut usize, at: usize, context: &Context) -> Result<Block> {
        let column = self.column(at);
        let mut items = Vec::new();
        let mut next = Some(at);
        while let Some((term, start)) = next.and_then(|at| self.term(at)) {
            *pos = start;
            let item = Context { column: column + 1, kind: Kind::Definition, parent: Some(context) };
            let mut definitions = Vec::new();
            loop {
                definitions.push(self.blocks(pos, &item)?);
                let blank = is_blank(&self.text[*pos..]);
                let line = if blank { self.next_line(*pos) } else { *pos };
                let n = indent(&self.text[line..]);
                if n <= column || !is_definition(&self.text[line + n..]) {
                    break;
                }
                *pos = line + n + 2;
            }
            items.push((term.0, definitions));
            next = self.next_item(*pos, column);
        }
        Ok(Block::DefinitionList(items))
    }

    /// Parses a table row or a caption at `at`. Rows are separated by two bars
    /// in the head, three in the foot and otherwise one.
    fn table_line(&self, at: usize, context: &Context) -> Option<(TableLine, usize)> {
        let s = &self.text[at..];
        if let Some(r) = s.strip_prefix("|+") {
            let n = r.find("+|").filter(|n| !r[..*n].contains("\n\n") && r[n + 2..].starts_with('\n'))?;
            let end = at + 2 + n;
            let mut ip = InlineParser::new(self, &self.text[..end], at + 2, Lines::Directive);
            ip.pos += indent(ip.rest());
            let caption = ip.inlines(Until::End).trimmed();
            return Some((TableLine::Caption(caption), self.next_line(end)));
        }
        let line = first_line(s);
        // Bars need a space before them.
        let from = at + usize::from(self.column(at) <= context.column);
        if !line.contains('|') || (self.column(at) == 0 && anchor_name(s).is_some()) {
            return None;
        }
        [2, 3, 1].into_iter().find_map(|bars| {
            if !line.contains(&"|"[..1].repeat(bars)) {
                return None;
            }
            let mut ip = InlineParser::new(self, self.text, at, Lines::Single);
            let mut cells = Vec::new();
            loop {
                let cell = ip.inlines(Until::Bars(bars, from)).trimmed();
                cells.push(cell);
                if !ip.rest().starts_with('|') {
                    break;
                }
                ip.pos += bars;
            }
            let end = self.next_line(ip.pos);
            (cells.len() > 1).then_some((TableLine::Row(bars, cells), end))
        })
    }

    fn table(&self, pos: &mut usize, at: usize, context: &Context) -> Block {
        let mut caption = None;
        let mut rows: [Vec<Vec<Inlines>>; 3] = Default::default();
        let mut next = at;
        while let Some((line, end)) = self.table_line(next, context) {
            match line {
                TableLine::Caption(c) => {
                    caption.get_or_insert(c);
                }
                TableLine::Row(bars, cells) => rows[[2, 0, 1][bars - 1]].push(cells),
            }
            *pos = end;
            let rest = &self.text[end..];
            if is_blank(rest) || indent(rest) < context.column {
                break;
            }
            next = end + indent(rest);
        }
        let width = rows.iter().flatten().map(Vec::len).max().unwrap_or(0);
        let [mut heads, feet, bodies] = rows;
        let to_row = |mut cells: Vec<Inlines>| {
            cells.resize(width, Inlines::new());
            row(cells.into_iter().map(|c| simple_cell(plain(c))).collect())
        };
        let head = (!heads.is_empty()).then(|| heads.remove(0));
        let head = head.map(to_row).into_iter().collect();
        let body = heads.into_iter().chain(bodies).chain(feet).map(to_row).collect();
        let mut table = builder::simple_table(builder::default_specs(width), head, body);
        if let (Block::Table(_, c, ..), Some(text)) = (&mut table, caption) {
            c.1 = plain(text);
        }
        table
    }

    /// The texts of the cells of a grid table without spans.
    fn grid_table(&self, at: usize) -> Option<(Vec<Vec<String>>, usize)> {
        let s = &self.text[at..];
        let ruler = first_line(s).trim_end();
        let inner = ruler.strip_prefix('+')?.strip_suffix('+')?;
        if !inner.split('+').all(|c| !c.is_empty() && c.bytes().all(|b| b == b'-')) {
            return None;
        }
        let bounds: Vec<usize> = ruler.match_indices('+').map(|(i, _)| i).collect();
        let mut pos = self.next_line(at);
        let mut rows = Vec::new();
        let mut cells = vec![String::new(); bounds.len() - 1];
        let mut any = false;
        while pos < self.text.len() {
            let line = first_line(&self.text[pos..]).trim();
            if line == ruler && any {
                rows.push(std::mem::replace(&mut cells, vec![String::new(); bounds.len() - 1]));
                any = false;
            } else if line.starts_with('|') {
                let chars: Vec<char> = line.chars().collect();
                if chars.len() != ruler.len() || bounds.iter().any(|b| chars[*b] != '|') {
                    return None;
                }
                for (cell, w) in cells.iter_mut().zip(bounds.windows(2)) {
                    let text: String = chars[w[0] + 1..w[1]].iter().collect();
                    cell.push_str(text.trim_end());
                    cell.push('\n');
                }
                any = true;
            } else {
                break;
            }
            pos = self.next_line(pos);
        }
        (!rows.is_empty() && !any).then_some((rows, pos))
    }

    fn grid_rows(&mut self, rows: Vec<Vec<String>>) -> Result<Block> {
        let width = rows[0].len();
        let mut body = Vec::new();
        for cells in rows {
            let mut out = Vec::new();
            for text in cells {
                let min = text.lines().filter(|l| !l.is_empty()).map(indent).min().unwrap_or(0);
                let text: String = text.lines().flat_map(|l| [&l[min.min(l.len())..], "\n"]).collect();
                let mut r = Reader {
                    text: &text,
                    ids: std::mem::take(&mut self.ids),
                    ..Reader::new(&text, self.opts, self.known.clone())
                };
                let context = Context { column: 0, kind: Kind::Item, parent: None };
                let blocks = r.blocks(&mut 0, &context);
                self.ids = std::mem::take(&mut r.ids);
                out.push(simple_cell(blocks?));
            }
            body.push(row(out));
        }
        Ok(builder::simple_table(builder::default_specs(width), Vec::new(), body))
    }
}

enum TableLine {
    Caption(Inlines),
    /// The number of bars between the cells, and the cells.
    Row(usize, Vec<Inlines>),
}

/// Replaces the markers of notes by their text.
struct MarkersAsText;

impl Visitor for MarkersAsText {
    fn inline(&mut self, i: &mut Inline) {
        if let Some(m) = notes::marker(i) {
            *i = Inline::Str(m.clone());
        }
    }
}
