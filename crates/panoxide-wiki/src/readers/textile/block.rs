//! Block structure.

use super::attributes::{self, alignment_length};
use super::inline::{html_tag, is_blank, InlineParser, Last, Until};
use crate::readers::common::builder::{self, plain, row, Inlines};
use crate::readers::common::headings::HeadingIds;
use crate::readers::common::html::{self, TagKind};
use crate::readers::common::notes;
use crate::readers::common::smart::Quote;
use panoxide_core::ast::*;
use panoxide_core::builder::simple_cell;
use panoxide_core::{ext, ReaderOptions, Result};
use std::cell::{Cell as Shared, RefCell};
use std::collections::HashSet;

pub fn first_line(s: &str) -> &str {
    s.split('\n').next().unwrap_or_default()
}

/// The end of the line at `pos`, including its line break.
fn next_line(s: &str, pos: usize) -> usize {
    s[pos..].find('\n').map_or(s.len(), |n| pos + n + 1)
}

/// An opener by address, mark, quotes around it and whether it is in brackets.
type Opener = (usize, &'static str, Quote, bool);

/// An address with what is looked for, the quotes around it and what is
/// before it.
type Position = (usize, Until, Quote, Last);

pub struct Reader<'a> {
    pub opts: &'a ReaderOptions,
    ids: HeadingIds,
    /// Markers of the notes that can be referred to.
    pub known: &'a HashSet<&'a str>,
    /// Openers known not to be closed.
    pub unclosed: RefCell<HashSet<Opener>>,
    /// Positions after which the closing text is known to be missing.
    pub dead: RefCell<HashSet<Position>>,
    /// Range of addresses where a list cannot start.
    no_list: Shared<(usize, usize)>,
}

/// Character, depth, number and length of the marker of a list item.
#[derive(Clone, Copy)]
struct Marker {
    kind: u8,
    depth: usize,
    number: Option<i64>,
    len: usize,
}

fn list_marker(s: &str) -> Option<Marker> {
    let kind = *s.as_bytes().first().filter(|b| matches!(b, b'*' | b'#'))?;
    let depth = s.bytes().take_while(|b| *b == kind).count();
    let mut len = depth;
    let mut number = None;
    if kind == b'#' {
        let digits = s[depth..].bytes().take_while(u8::is_ascii_digit).count();
        number = s[depth..depth + digits].parse().ok();
        len += digits;
    }
    s[len..].starts_with(' ').then_some(Marker { kind, depth, number, len: len + 1 })
}

fn is_rule(s: &str) -> bool {
    let l = first_line(s).trim_end_matches(' ');
    let Some(c) = l.chars().next().filter(|c| matches!(c, '*' | '-')) else { return false };
    l.chars().filter(|x| *x == c).count() >= 3 && l.chars().all(|x| x == c || x == ' ')
}

/// The mark, attributes and content position of a block such as `p(class). `
fn signature(s: &str) -> Option<(&str, Attr, usize)> {
    let marks = ["pre", "bq", "bc", "h1", "h2", "h3", "h4", "h5", "h6", "p", "###"];
    let mark = marks.iter().find(|m| s.starts_with(**m))?;
    let (a, n) = attributes::parse(&s[mark.len()..]);
    let len = mark.len() + n;
    s[len..].starts_with('.').then_some((&s[..mark.len()], a, len + 1))
}

/// Whether a block starts at `s` that ends a `bc..` block.
fn ends_extended(s: &str) -> bool {
    if signature(s).is_some_and(|(.., n)| s[n..].starts_with([' ', '.', '\n'])) {
        return true;
    }
    if s.starts_with("notextile.") || s.starts_with("table.") {
        return true;
    }
    s.strip_prefix("fn").is_some_and(|r| {
        let n = r.bytes().take_while(u8::is_ascii_digit).count();
        n > 0 && r[n..].starts_with('.')
    })
}

impl<'a> Reader<'a> {
    pub fn new(opts: &'a ReaderOptions, known: &'a HashSet<&'a str>) -> Self {
        Reader {
            opts,
            ids: HeadingIds::default(),
            known,
            unclosed: RefCell::default(),
            dead: RefCell::default(),
            no_list: Shared::new((0, 0)),
        }
    }

    pub fn blocks(&mut self, s: &str) -> Result<Vec<Block>> {
        // Positions in texts that have been dropped can come up again.
        self.unclosed.borrow_mut().clear();
        self.dead.borrow_mut().clear();
        self.no_list.set((0, 0));
        let mut out = Vec::new();
        let mut pos = 0;
        while pos < s.len() {
            if is_blank(&s[pos..]) {
                pos = next_line(s, pos);
                continue;
            }
            let start = pos;
            self.block(s, &mut pos, &mut out)?;
            if pos == start {
                // Always go on, even if nothing could be read.
                pos += s[pos..].chars().next().map_or(1, char::len_utf8);
            }
        }
        Ok(out)
    }

    /// Where the paragraph around `pos` ends at the latest.
    pub fn paragraph_end(&self, s: &str, pos: usize) -> usize {
        s[pos..].find("\n\n").map_or(s.len(), |n| pos + n)
    }

    /// Whether the line at `pos` does not belong to the paragraph before it.
    pub fn ends_paragraph(&self, s: &str, pos: usize) -> bool {
        let rest = &s[pos..];
        is_blank(rest)
            || list_marker(rest).is_some()
            || html_tag(rest).is_some_and(|(kind, _)| kind != TagKind::Inline)
            || self.term(s, pos).is_some()
    }

    fn block(&mut self, s: &str, pos: &mut usize, out: &mut Vec<Block>) -> Result<()> {
        let rest = &s[*pos..];
        if let Some((b, n)) = preformatted(rest) {
            *pos += n;
            out.push(b);
            return Ok(());
        }
        if rest.starts_with('<') {
            let raw = match html::comment(rest) {
                Some(n) => Some(n),
                None if rest.starts_with("<?") => rest.find("?>").map(|n| n + 2),
                None => html_tag(rest).filter(|(k, _)| *k != TagKind::Inline).map(|(_, n)| n),
            };
            if let Some(n) = raw {
                *pos += n;
                *pos += s[*pos..].len() - s[*pos..].trim_start_matches(' ').len();
                out.push(Block::RawBlock("html".into(), rest[..n].to_string()));
                return Ok(());
            }
        }
        if self.opts.has(ext::RAW_TEX) && rest.starts_with('\\') {
            if let Some(n) = panoxide_latex_reader::raw_latex_block(rest) {
                *pos += n;
                out.push(Block::RawBlock("latex".into(), rest[..n].trim_end().to_string()));
                return Ok(());
            }
        }
        if is_rule(rest) {
            *pos = next_line(s, *pos);
            out.push(Block::HorizontalRule);
            return Ok(());
        }
        if let Some((mark, a, n)) = signature(rest) {
            if self.signed_block(s, pos, mark, a, n, out)? {
                return Ok(());
            }
        }
        if let Some(m) = list_marker(rest).filter(|m| m.depth == 1) {
            let address = rest.as_ptr() as usize;
            let (from, to) = self.no_list.get();
            if !(from..to).contains(&address) {
                match self.list(s, *pos, m)? {
                    Ok((b, end)) => {
                        *pos = end;
                        out.push(b);
                        return Ok(());
                    }
                    Err(end) => self.no_list.set((address, s.as_ptr() as usize + end)),
                }
            }
        }
        if let Some((b, end)) = self.definitions(s, *pos)? {
            *pos = end;
            out.push(b);
            return Ok(());
        }
        if let Some((t, end)) = self.table(s, *pos)? {
            *pos = end;
            out.push(t);
            return Ok(());
        }
        let content = self.paragraph(s, pos)?;
        if !content.is_empty() {
            out.push(Block::Para(content.0));
        }
        Ok(())
    }

    /// Inlines up to the end of the paragraph.
    fn paragraph(&self, s: &str, pos: &mut usize) -> Result<Inlines> {
        let mut ip = InlineParser::new(self, s, *pos);
        let content = ip.inlines(Until::End).trimmed();
        *pos = ip.pos;
        if s[*pos..].starts_with('\n') {
            *pos += 1;
        }
        ip.result(content)
    }

    fn signed_block(
        &mut self,
        s: &str,
        pos: &mut usize,
        mark: &str,
        a: Attr,
        n: usize,
        out: &mut Vec<Block>,
    ) -> Result<bool> {
        let after = &s[*pos + n..];
        let spaced = after.starts_with(' ');
        let raw_until = |from: usize, extended: bool| {
            let mut end = from;
            while end < s.len() {
                let line = &s[end..];
                if (!extended && is_blank(line)) || (extended && end > from && ends_extended(line)) {
                    break;
                }
                end = next_line(s, end);
            }
            end
        };
        match mark {
            "###" => {
                *pos = raw_until(*pos, false);
                return Ok(true);
            }
            "bc" | "pre" => {
                if !a.is_empty() {
                    return Ok(false);
                }
                let extended = after.starts_with(". ") || after.starts_with(".\n");
                if !spaced && !extended {
                    return Ok(false);
                }
                let from = *pos + n + if extended { usize::from(after.starts_with(". ")) + 1 } else { 1 };
                let mut end = raw_until(from, extended);
                if !extended && s[from..].starts_with('\n') {
                    end = from + 1;
                }
                let text = if extended {
                    s[from..end].trim_end_matches('\n')
                } else {
                    s[from..end].strip_suffix('\n').unwrap_or(&s[from..end])
                };
                out.push(Block::CodeBlock(Attr::empty(), text.to_string()));
                *pos = end;
            }
            "bq" => {
                if !spaced {
                    return Ok(false);
                }
                let mut at = *pos + n + 1;
                let line_break = s[at..].starts_with('\n') && at + 1 < s.len() && !self.ends_paragraph(s, at + 1);
                if !line_break && is_blank(&s[at..]) {
                    return Ok(false);
                }
                let content = self.after_break(s, &mut at)?;
                if content.is_empty() {
                    return Ok(false);
                }
                *pos = at;
                out.push(Block::BlockQuote(vec![Block::Para(content.0)]));
            }
            "p" => {
                *pos += n;
                *pos += s[*pos..].len() - s[*pos..].trim_start_matches(' ').len();
                if s[*pos..].starts_with('\n') {
                    *pos += 1;
                }
                let content = if is_blank(&s[*pos..]) { Inlines::new() } else { self.paragraph(s, pos)? };
                let para = Block::Para(content.0);
                out.push(if a.is_empty() { para } else { Block::Div(a, vec![para]) });
            }
            _ => {
                if !spaced {
                    return Ok(false);
                }
                *pos += n + 1;
                let content = self.after_break(s, pos)?;
                // The markers of notes are not part of the identifier.
                let level = (mark.as_bytes()[1] - b'0') as i64;
                let text = content.0.iter().filter(|i| notes::marker(i).is_none()).cloned().collect();
                if let Block::Header(level, a, _) = self.ids.heading(self.opts, level, a, text) {
                    out.push(Block::Header(level, a, content.0));
                }
            }
        }
        Ok(true)
    }

    /// A paragraph that can start with a line break.
    fn after_break(&self, s: &str, pos: &mut usize) -> Result<Inlines> {
        *pos += s[*pos..].len() - s[*pos..].trim_start_matches(' ').len();
        self.paragraph(s, pos)
    }

    /// A list at `pos`, or the position where it turns out not to be one.
    fn list(&mut self, s: &str, pos: usize, first: Marker) -> Result<std::result::Result<(Block, usize), usize>> {
        let (list, end) = match self.nested_list(s, pos, first)? {
            Ok(found) => found,
            Err(at) => return Ok(Err(at)),
        };
        let rest = &s[end..];
        let ok = is_blank(rest);
        Ok(if ok { Ok((list, end)) } else { Err(end) })
    }

    fn nested_list(
        &mut self,
        s: &str,
        mut pos: usize,
        first: Marker,
    ) -> Result<std::result::Result<(Block, usize), usize>> {
        let mut items = Vec::new();
        let mut m = first;
        loop {
            let mut ip = InlineParser::new(self, s, pos + m.len);
            let content = ip.inlines(Until::End);
            pos = ip.pos;
            let mut item = plain(ip.result(content)?);
            if !s[pos..].starts_with('\n') && pos < s.len() {
                return Ok(Err(pos));
            }
            pos = (pos + 1).min(s.len());
            while let Some((b, n)) = preformatted(&s[pos..]) {
                item.push(b);
                pos += n;
                if !is_blank(&s[pos..]) {
                    return Ok(Err(pos));
                }
                pos = next_line(s, pos);
            }
            if let Some((b, end)) = self.definitions(s, pos)? {
                item.push(b);
                pos = end;
            }
            let next = list_marker(&s[pos..]);
            if let Some(sub) = next.filter(|n| n.depth == first.depth + 1) {
                match self.nested_list(s, pos, sub)? {
                    Ok((b, end)) => {
                        item.push(b);
                        pos = end;
                    }
                    Err(at) => return Ok(Err(at)),
                }
            } else if !item.is_empty()
                && matches!(item.last(), Some(Block::CodeBlock(..)))
                && !is_blank(&s[pos..])
                && next.is_none()
            {
                // Text can go on after a code block.
                let mut ip = InlineParser::new(self, s, pos);
                let mut content = Inlines::from(Inline::LineBreak);
                content.append(ip.inlines(Until::End));
                pos = (ip.pos + 1).min(s.len());
                item.extend(plain(ip.result(content)?));
            }
            items.push(item);
            match list_marker(&s[pos..]).filter(|n| n.kind == first.kind && n.depth == first.depth) {
                Some(next) => m = next,
                None => break,
            }
        }
        let list = if first.kind == b'*' {
            Block::BulletList(items)
        } else {
            let start = first.number.unwrap_or(1);
            Block::OrderedList(
                ListAttributes(start, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim),
                items,
            )
        };
        Ok(Ok((list, pos)))
    }

    /// `- term :=` and the position after it.
    fn term(&self, s: &str, pos: usize) -> Option<(Inlines, usize)> {
        let rest = s[pos..].strip_prefix("- ")?;
        if !rest[..rest.find("\n\n").unwrap_or(rest.len())].contains(":=") {
            return None;
        }
        let mut ip = InlineParser::new(self, s, pos + 2);
        // Whether another item starts on a later line does not matter here.
        let term = ip.inlines(Until::Term).trimmed();
        (!term.is_empty() && ip.rest().starts_with(":=")).then_some((term, ip.pos + 2))
    }

    fn definitions(&mut self, s: &str, mut pos: usize) -> Result<Option<(Block, usize)>> {
        let mut items = Vec::new();
        while let Some((term, start)) = self.term(s, pos) {
            let after = &s[start..];
            let after = after.trim_start_matches(' ');
            let start = s.len() - after.len();
            let long = after.strip_prefix('\n').and_then(|r| {
                let mut from = 0;
                loop {
                    let n = from + r[from..].find("=:")?;
                    if is_blank(&r[n + 2..]) {
                        return Some((&r[..n], start + 1 + n + 2));
                    }
                    from = n + 2;
                }
            });
            if let Some((text, end)) = long {
                items.push((term.0, vec![self.nested_blocks(text)?]));
                pos = next_line(s, end);
            } else {
                let mut ip = InlineParser::new(self, s, start);
                let content = ip.inlines(Until::End);
                pos = ip.pos;
                let content = ip.result(content.trimmed())?;
                if pos < s.len() && !s[pos..].starts_with('\n') {
                    return Ok(None);
                }
                pos = (pos + 1).min(s.len());
                items.push((term.0, vec![plain(content)]));
            }
        }
        let ok = !items.is_empty() && is_blank(&s[pos..]);
        Ok(ok.then_some((Block::DefinitionList(items), pos)))
    }

    /// Parses blocks in a part of the text.
    fn nested_blocks(&mut self, text: &str) -> Result<Vec<Block>> {
        let unclosed = self.unclosed.take();
        let dead = self.dead.take();
        let no_list = self.no_list.get();
        let out = self.blocks(text);
        self.unclosed.replace(unclosed);
        self.dead.replace(dead);
        self.no_list.set(no_list);
        out
    }

    fn table(&mut self, s: &str, mut pos: usize) -> Result<Option<(Block, usize)>> {
        let mut caption = Inlines::new();
        if let Some(r) = s[pos..].strip_prefix("table") {
            let (_, n) = attributes::parse(r);
            let Some(r) = r[n..].strip_prefix('.') else { return Ok(None) };
            let text = first_line(r);
            pos = next_line(s, pos);
            if !text.trim().is_empty() {
                let mut ip = InlineParser::new(self, text, 0);
                let ils = ip.inlines(Until::End).trimmed();
                caption = ip.result(ils)?;
            }
        }
        let mut rows = Vec::new();
        loop {
            let line = &s[pos..];
            if let Some(r) = line.strip_prefix(['|']).filter(|r| r.starts_with(['^', '-', '~'])) {
                let (_, n) = attributes::parse(&r[1..]);
                if r[1 + n..].starts_with('.') {
                    pos = next_line(s, pos);
                    continue;
                }
            }
            match table_row(line) {
                Some((cells, n)) => {
                    rows.push(cells);
                    pos += n;
                }
                None => break,
            }
        }
        if rows.is_empty() || !is_blank(&s[pos..]) {
            return Ok(None);
        }
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        let rank = |a: Alignment| match a {
            Alignment::AlignLeft => 0,
            Alignment::AlignRight => 1,
            Alignment::AlignCenter => 2,
            Alignment::AlignDefault => 3,
        };
        let mut aligns = vec![Alignment::AlignDefault; width];
        for cells in &rows {
            for (a, c) in aligns.iter_mut().zip(cells) {
                if rank(c.align) < rank(*a) {
                    *a = c.align;
                }
            }
        }
        let has_head = rows[0].iter().any(|c| c.head);
        let mut out = Vec::new();
        for cells in rows {
            let mut line = Vec::new();
            for c in cells {
                let mut blocks = self.nested_blocks(c.text.trim())?;
                if let [Block::Para(ils)] = blocks.as_mut_slice() {
                    blocks = plain(std::mem::take(ils));
                }
                line.push(simple_cell(blocks));
            }
            line.resize(width, simple_cell(Vec::new()));
            out.push(row(line));
        }
        let mut rows = out.into_iter();
        let head = has_head.then(|| rows.next()).flatten().into_iter().collect();
        let specs = aligns.into_iter().map(|a| ColSpec(a, ColWidth::ColWidthDefault)).collect();
        let mut table = builder::simple_table(specs, head, rows.collect());
        if let Block::Table(_, c, ..) = &mut table {
            c.1 = plain(caption);
        }
        Ok(Some((table, pos)))
    }
}

struct TableCell<'a> {
    head: bool,
    align: Alignment,
    text: &'a str,
}

/// The cells of a table row, which can take several lines, and its length.
fn table_row(s: &str) -> Option<(Vec<TableCell<'_>>, usize)> {
    let mut rest = s;
    if !rest.starts_with('|') {
        let (_, n) = attributes::parse(rest);
        rest = rest[n..].strip_prefix('.').filter(|_| n > 0)?.trim_start_matches(' ');
    }
    rest = rest.strip_prefix('|')?;
    let mut cells = Vec::new();
    loop {
        let n = rest.find('|')?;
        let text = &rest[..n];
        if text.contains("\n\n") || text.trim_start_matches(' ').starts_with('\n') {
            return None;
        }
        cells.push(table_cell(text));
        rest = &rest[n + 1..];
        let after = rest.trim_start_matches(' ');
        if let Some(r) = after.strip_prefix('\n') {
            return Some((cells, s.len() - r.len()));
        }
        if after.is_empty() {
            return Some((cells, s.len()));
        }
    }
}

fn table_cell(text: &str) -> TableCell<'_> {
    let mut rest = text;
    let head = rest.starts_with('_');
    if head {
        rest = &rest[1..];
    }
    let mut align = Alignment::AlignDefault;
    if let Some(r) = rest.strip_prefix(['\\', '/']) {
        let digits = r.bytes().take_while(u8::is_ascii_digit).count();
        rest = &r[digits..];
    } else {
        let n = alignment_length(rest);
        align = match &rest[..n] {
            "=" => Alignment::AlignCenter,
            ">" => Alignment::AlignRight,
            "" => Alignment::AlignDefault,
            _ => Alignment::AlignLeft,
        };
        rest = &rest[n..];
    }
    if !rest.starts_with(['<', '>', '=']) {
        rest = &rest[attributes::parse(rest).1..];
    }
    match rest.strip_prefix('.').filter(|_| rest.len() < text.len()) {
        Some(r) => TableCell { head, align, text: r },
        None => TableCell { head: false, align: Alignment::AlignDefault, text },
    }
}

/// `<pre>` with a closing tag, and its length.
fn preformatted(s: &str) -> Option<(Block, usize)> {
    let (tag, n) = html::tag(s).filter(|(t, _)| t.name == "pre" && !t.closing)?;
    let is_close = |i: usize| s[n + i..].get(..6).is_some_and(|t| t.eq_ignore_ascii_case("</pre>"));
    let end = s[n..].match_indices("</").map(|(i, _)| i).find(|i| is_close(*i))?;
    let text = &s[n..n + end];
    let text = text.strip_prefix('\n').unwrap_or(text);
    let text = text.strip_suffix('\n').unwrap_or(text);
    Some((Block::CodeBlock(tag.attr(), text.to_string()), n + end + "</pre>".len()))
}
