//! Block structure.

use super::inline::{InlineParser, Until};
use super::{first_line, is_blank, next_line, template};
use crate::readers::common::builder::Inlines;
use crate::readers::common::html::{self, Tag, TagKind};
use crate::readers::common::parse_error;
use crate::readers::common::smart::Quote;
use panoxide_core::ast::*;
use panoxide_core::identifiers::{UsedIdentifiers, MAX_NUMBER};
use panoxide_core::util::heading_identifier;
use panoxide_core::{ext, Error, ReaderOptions, Result};
use std::cell::{Cell as Shared, RefCell};
use std::collections::HashSet;

/// An opener by address, mark and the quotes around it.
type Opener = (usize, &'static str, Quote);

/// An address with what is looked for, the quotes around it and whether only
/// one line is read.
type Position = (usize, Until, Quote, bool);

pub struct Reader<'a> {
    pub opts: &'a ReaderOptions,
    /// Links to categories, which go to the end of the document.
    pub categories: RefCell<Vec<Inline>>,
    /// Behavior switches such as `__NOTOC__`.
    pub switches: RefCell<Vec<&'static str>>,
    /// Number of external links without a label.
    pub links: Shared<usize>,
    /// Openers known not to be closed.
    pub unclosed: RefCell<HashSet<Opener>>,
    /// Positions after which the closing text is known to be missing.
    pub dead: RefCell<HashSet<Position>>,
    /// The whole text, for the positions of errors.
    pub root: &'a str,
    /// Whether the text ends in a table with an error.
    pub bad_table: Shared<bool>,
    /// Whether the text starts in the middle of a line.
    mid_line: Shared<bool>,
    ids: UsedIdentifiers,
}

fn is_list_char(c: u8) -> bool {
    matches!(c, b'*' | b'#' | b':' | b';')
}

/// The kind of a known element. Other tags are text.
pub fn kind(name: &str) -> Option<TagKind> {
    Some(match name {
        "abbr" | "b" | "bdi" | "bdo" | "big" | "br" | "cite" | "code" | "data" | "del" | "dfn" | "em" | "font"
        | "i" | "ins" | "kbd" | "link" | "mark" | "q" | "rb" | "rt" | "rtc" | "ruby" | "s" | "samp" | "small"
        | "span" | "strike" | "strong" | "sub" | "sup" | "tt" | "u" | "var" | "wbr" => TagKind::Inline,
        "blockquote" | "caption" | "center" | "col" | "colgroup" | "dd" | "div" | "dl" | "dt" | "gallery" | "h1"
        | "h2" | "h3" | "h4" | "h5" | "h6" | "haskell" | "hr" | "li" | "meta" | "ol" | "p" | "pre" | "references"
        | "rp" | "source" | "syntaxhighlight" | "table" | "td" | "th" | "time" | "tr" | "ul" => TagKind::Block,
        _ => return None,
    })
}

/// Whether the element contains code.
fn is_code(name: &str) -> bool {
    matches!(name, "pre" | "syntaxhighlight" | "source" | "haskell")
}

fn is_rule(s: &str) -> bool {
    let l = first_line(s);
    l.len() >= 4 && l.bytes().all(|b| b == b'-')
}

/// Length of the closing tag of `name` at the start of `s`.
fn closing(s: &str, name: &str) -> Option<usize> {
    if !s.starts_with("</") {
        return None;
    }
    html::tag(s).filter(|(t, _)| t.closing && t.name == name).map(|(_, n)| n)
}

/// Whether blocks inside the element `name` end at the start of `s`.
fn ends_element(s: &str, name: &str) -> bool {
    if name == "li" {
        return html::tag(s).is_some_and(|(t, _)| match t.name.as_str() {
            "li" => true,
            "ul" | "ol" => t.closing,
            _ => false,
        });
    }
    closing(s, name).is_some()
}

/// Length of the markup at the start of `s` that can contain line breaks
/// within a single line of a list.
fn unbroken(s: &str) -> Option<usize> {
    if s.starts_with("{{") {
        return template(s);
    }
    let (_, n) = html::tag(s).filter(|(t, _)| !t.closing && !t.self_closing && t.name == "math")?;
    Some(n + raw_element(&s[n..], "math")?.1)
}

/// The text of an element that is not parsed, and the position after it.
pub fn raw_element<'s>(s: &'s str, name: &str) -> Option<(&'s str, usize)> {
    let (i, n) = s.match_indices("</").find_map(|(i, _)| closing(&s[i..], name).map(|n| (i, n)))?;
    Some((&s[..i], i + n))
}

fn code_text(s: &str) -> String {
    s.strip_prefix('\n').unwrap_or(s).trim_end_matches('\n').to_string()
}

impl<'a> Reader<'a> {
    pub fn new(opts: &'a ReaderOptions, root: &'a str) -> Self {
        Reader {
            opts,
            categories: RefCell::default(),
            switches: RefCell::default(),
            links: Shared::new(0),
            unclosed: RefCell::default(),
            dead: RefCell::default(),
            root,
            bad_table: Shared::new(false),
            mid_line: Shared::new(false),
            ids: UsedIdentifiers::new(),
        }
    }

    pub fn document(&mut self, s: &str) -> Result<Vec<Block>> {
        let mut pos = 0;
        let blocks = self.blocks(s, &mut pos, None)?;
        if pos < s.len() {
            return Err(self.stuck(s, pos));
        }
        Ok(blocks)
    }

    /// Runs `f` on a part of the text, in which other closing texts occur.
    fn separately<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let unclosed = self.unclosed.take();
        let dead = self.dead.take();
        let out = f(self);
        self.unclosed.replace(unclosed);
        self.dead.replace(dead);
        out
    }

    /// Reads blocks in a part of the text that starts in the middle of a line.
    pub fn nested(&mut self, s: &str, blocks: &mut Vec<Block>) -> Result<()> {
        self.separately(|r| {
            let mid_line = r.mid_line.replace(true);
            let out = r.read_blocks(s, &mut 0, None, blocks);
            r.mid_line.set(mid_line);
            out
        })
    }

    /// The error where blocks end too early.
    fn stuck(&self, s: &str, pos: usize) -> Error {
        match html::tag(&s[pos..]) {
            Some((tag, n)) if tag.closing => {
                let (name, text) = (&tag.name, &s[pos..pos + n]);
                self.error(s, pos + n, &format!("(TagClose {name:?},{text:?})"))
            }
            _ => self.error(s, pos.max(s.trim_end().len()).max(pos), "end of input\nexpecting white space"),
        }
    }

    /// The error for something unexpected at `at` in `s`, a part of the text.
    pub fn error(&self, s: &str, at: usize, unexpected: &str) -> Error {
        let offset = (s.as_ptr() as usize).wrapping_sub(self.root.as_ptr() as usize);
        if offset <= self.root.len() && offset + at <= self.root.len() {
            return parse_error(self.root, offset + at, unexpected);
        }
        parse_error(s, at, unexpected)
    }

    /// Blocks up to the end of the text or of the element `within`.
    pub fn blocks(&mut self, s: &str, pos: &mut usize, within: Option<&str>) -> Result<Vec<Block>> {
        let mut out = Vec::new();
        self.read_blocks(s, pos, within, &mut out)?;
        Ok(out)
    }

    fn read_blocks(&mut self, s: &str, pos: &mut usize, within: Option<&str>, out: &mut Vec<Block>) -> Result<()> {
        while *pos < s.len() {
            let rest = &s[*pos..];
            if within.is_some_and(|name| ends_element(rest.trim_start_matches(' '), name)) {
                *pos += rest.len() - rest.trim_start_matches(' ').len();
                break;
            }
            // Nothing can start with these tags.
            if ["ref", "nowiki", "hask"].iter().any(|name| closing(rest, name).is_some()) {
                break;
            }
            if is_blank(rest) {
                *pos = next_line(s, *pos);
                continue;
            }
            let indent = rest.len() - rest.trim_start_matches(' ').len();
            if let Some(n) = html::comment(&rest[indent..]).filter(|n| indent == 0 || is_blank(&rest[indent + n..])) {
                *pos += indent + n;
                *pos += s[*pos..].len() - s[*pos..].trim_start_matches(' ').len();
                continue;
            }
            let start = *pos;
            self.block(s, pos, within, out)?;
            if *pos == start {
                break;
            }
        }
        Ok(())
    }

    /// Whether the line at `pos` does not belong to the paragraph before it.
    pub fn ends_paragraph(&self, s: &str, pos: usize) -> bool {
        let rest = &s[pos..];
        if let Some(n) = html::comment(rest) {
            // Lines with a comment only are skipped.
            if is_blank(&rest[n..]) {
                let next = next_line(s, pos + n);
                return next >= s.len() || self.ends_paragraph(s, next);
            }
        }
        is_blank(rest)
            || rest.starts_with(' ')
            || rest.as_bytes().first().is_some_and(|b| is_list_char(*b))
            || rest.starts_with("{|")
            || is_rule(rest)
            || (rest.starts_with('=') && self.heading(s, pos).is_some())
    }

    /// Level, content and end of a heading.
    fn heading(&self, s: &str, pos: usize) -> Option<(usize, Inlines, usize)> {
        let rest = &s[pos..];
        let n = rest.bytes().take_while(|b| *b == b'=').count();
        if !(1..=6).contains(&n) {
            return None;
        }
        let mark = ["=", "==", "===", "====", "=====", "======"][n - 1];
        let mut ip = InlineParser::new(self, s, pos + n);
        let content = ip.inlines(Until::Heading(mark)).trimmed();
        (ip.rest().starts_with(mark) && ip.pos > pos + n).then_some((n, content, ip.pos + n))
    }

    fn block(&mut self, s: &str, pos: &mut usize, within: Option<&str>, out: &mut Vec<Block>) -> Result<()> {
        let rest = &s[*pos..];
        let at_line_start = if *pos == 0 { !self.mid_line.get() } else { s[..*pos].ends_with('\n') };
        if rest.starts_with("{{") && !rest.starts_with("{{{") {
            if let Some(n) = template(rest) {
                *pos += n;
                out.push(Block::RawBlock("mediawiki".into(), rest[..n].to_string()));
                return Ok(());
            }
        }
        if at_line_start {
            if let Some((level, content, end)) = self.heading(s, *pos) {
                *pos = end;
                out.push(self.header(level as i64, content));
                return Ok(());
            }
        }
        if is_rule(rest) {
            *pos = next_line(s, *pos);
            out.push(Block::HorizontalRule);
            return Ok(());
        }
        if let Some(b) = self.display_math(s, pos)? {
            out.push(b);
            return Ok(());
        }
        if at_line_start || rest.starts_with(':') {
            if let Some(b) = self.list(s, pos, "", false)? {
                out.push(b);
                return Ok(());
            }
        }
        let text = rest.trim_start_matches(' ');
        if at_line_start && text.starts_with("{|") {
            *pos += rest.len() - text.len();
            out.push(self.table(s, pos)?);
            return Ok(());
        }
        if text.starts_with('<') {
            let start = *pos;
            *pos += rest.len() - text.len();
            if self.element(s, pos, out)? {
                return Ok(());
            }
            *pos = start;
        }
        if at_line_start && rest.starts_with(' ') {
            let content = self.preformatted(s, pos)?;
            if !content.is_empty() {
                out.push(Block::Para(content));
            }
            return Ok(());
        }
        let mut ip = InlineParser::new(self, s, *pos);
        ip.within = within;
        let content = ip.inlines(Until::End).trimmed();
        *pos = ip.pos;
        ip.result(())?;
        if s[*pos..].starts_with('\n') {
            *pos += 1;
        }
        if !content.is_empty() {
            out.push(paragraph(content.0));
        }
        Ok(())
    }

    fn header(&mut self, level: i64, content: Inlines) -> Block {
        let id = match heading_identifier(&content.0, self.opts.extensions) {
            Some(base) if self.opts.has(ext::GFM_AUTO_IDENTIFIERS) => self.ids.unique(&base),
            Some(base) => self.ids.unique_with(&base.replace('-', "_"), '_', MAX_NUMBER),
            None => String::new(),
        };
        Block::Header(level, Attr(id, Vec::new(), Vec::new()), content.0)
    }

    /// `:<math>..</math>` is display math at the start of a paragraph.
    fn display_math(&mut self, s: &str, pos: &mut usize) -> Result<Option<Block>> {
        let Some(r) = s[*pos..].strip_prefix(":<math") else { return Ok(None) };
        let r = &s[s.len() - r.len() - "<math".len()..];
        let Some((_, n)) = html::tag(r).filter(|(t, _)| t.name == "math") else { return Ok(None) };
        let Some((text, end)) = raw_element(&r[n..], "math") else { return Ok(None) };
        let mut content = Inlines::from(Inline::Math(MathType::DisplayMath, text.trim().to_string()));
        let mut ip = InlineParser::new(self, s, s.len() - r.len() + n + end);
        content.append(ip.inlines(Until::End));
        *pos = ip.pos;
        ip.result(())?;
        if s[*pos..].starts_with('\n') {
            *pos += 1;
        }
        Ok(Some(Block::Para(content.trimmed().0)))
    }

    /// Elements that are blocks. `false` if there is none at `pos`.
    fn element(&mut self, s: &str, pos: &mut usize, out: &mut Vec<Block>) -> Result<bool> {
        let rest = &s[*pos..];
        let Some((tag, n)) = html::tag(rest) else { return Ok(false) };
        if kind(&tag.name) != Some(TagKind::Block) {
            return Ok(false);
        }
        if tag.self_closing && !tag.closing {
            let empty = match tag.name.as_str() {
                name if is_code(name) => Some(Block::CodeBlock(code_attributes(&tag), String::new())),
                "blockquote" => Some(Block::BlockQuote(Vec::new())),
                "ul" => Some(Block::BulletList(Vec::new())),
                "ol" => Some(ordered_list(1, Vec::new())),
                _ => None,
            };
            if let Some(b) = empty {
                *pos += n;
                *pos += s[*pos..].len() - s[*pos..].trim_start_matches(' ').len();
                out.push(b);
                return Ok(true);
            }
        }
        if !tag.closing && !tag.self_closing {
            match tag.name.as_str() {
                name if is_code(name) => {
                    let Some((text, end)) = raw_element(&rest[n..], &tag.name) else {
                        return Err(self.error(s, s.len(), "end of input"));
                    };
                    *pos += n + end;
                    out.push(Block::CodeBlock(code_attributes(&tag), code_text(text)));
                    return Ok(true);
                }
                "gallery" => {
                    *pos += n;
                    let blocks = self.blocks(s, pos, Some("gallery"))?;
                    let Some(end) = closing(&s[*pos..], "gallery") else {
                        return Err(self.stuck(s, *pos));
                    };
                    *pos += end;
                    *pos += s[*pos..].len() - s[*pos..].trim_start_matches(' ').len();
                    out.extend(blocks);
                    return Ok(true);
                }
                "blockquote" => {
                    *pos += n;
                    let blocks = self.blocks(s, pos, Some("blockquote"))?;
                    let Some(end) = closing(&s[*pos..], "blockquote") else {
                        return Err(self.stuck(s, *pos));
                    };
                    *pos += end;
                    out.push(Block::BlockQuote(blocks));
                    return Ok(true);
                }
                "ul" | "ol" => {
                    self.html_list(s, pos, &tag, n, out)?;
                    return Ok(true);
                }
                _ => {}
            }
        }
        match tag.name.as_str() {
            "p" => *pos += n,
            _ => {
                *pos += n;
                out.push(Block::RawBlock("html".into(), rest[..n].to_string()));
            }
        }
        Ok(true)
    }

    fn html_list(&mut self, s: &str, pos: &mut usize, tag: &Tag, n: usize, out: &mut Vec<Block>) -> Result<()> {
        *pos += n;
        let mut items = Vec::new();
        loop {
            *pos += s[*pos..].len() - s[*pos..].trim_start().len();
            let rest = &s[*pos..];
            if let Some((t, n)) = html::tag(rest).filter(|(t, _)| t.name == "li") {
                *pos += n;
                if t.closing {
                    continue;
                }
                let mut blocks = self.blocks(s, pos, Some("li"))?;
                compact(&mut blocks);
                items.push(blocks);
            } else if let Some(Block::OrderedList(_, more) | Block::BulletList(more)) = self.list(s, pos, "", false)? {
                items.extend(more);
            } else {
                if let Some(n) = closing(rest, &tag.name) {
                    *pos += n;
                }
                break;
            }
        }
        out.push(if tag.name == "ul" {
            Block::BulletList(items)
        } else {
            let start = tag.attrs.iter().find(|(k, _)| k == "start").and_then(|(_, v)| v.parse().ok()).unwrap_or(1);
            ordered_list(start, items)
        });
        Ok(())
    }

    /// Lines that start with a space.
    fn preformatted(&self, s: &str, pos: &mut usize) -> Result<Vec<Inline>> {
        let mut out = Inlines::new();
        loop {
            *pos += 1;
            let line = &s[*pos..];
            let spaces = line.len() - line.trim_start_matches(' ').len();
            let mut ils = Inlines::new();
            if spaces > 0 {
                ils.push_str(&"\u{a0}".repeat(spaces));
            }
            let mut ip = InlineParser::new(self, s, *pos + spaces);
            ip.spaces = true;
            ils.append(ip.inlines(Until::Line));
            *pos = ip.pos;
            ip.result(())?;
            out.append(code_inlines(ils.trimmed().0));
            if s[*pos..].starts_with('\n') {
                *pos += 1;
            }
            let next = &s[*pos..];
            let goes_on = next.starts_with(' ')
                && !next.trim_start_matches(' ').starts_with("{|")
                && !next.trim_start_matches(' ').starts_with("<pre");
            if !goes_on {
                return Ok(out.0);
            }
            out.push(Inline::LineBreak);
        }
    }

    /// The list whose items start with `prefix` and one more list character.
    fn list(&mut self, s: &str, pos: &mut usize, prefix: &str, deepest: bool) -> Result<Option<Block>> {
        let Some(r) = s[*pos..].strip_prefix(prefix) else { return Ok(None) };
        let Some(kind) = r.bytes().next().filter(|b| is_list_char(*b)) else { return Ok(None) };
        let marker = format!("{prefix}{}", kind as char);
        if kind == b';' && is_blank(&r[1..]) {
            return Ok(None);
        }
        if !self.is_item(s, *pos, &marker) {
            return Ok(None);
        }
        if matches!(kind, b':' | b';') {
            return self.definitions(s, pos, prefix, deepest).map(Some);
        }
        let mut items = Vec::new();
        while self.is_item(s, *pos, &marker) {
            items.push(self.item(s, pos, &marker, deepest)?);
        }
        Ok(Some(if kind == b'*' { Block::BulletList(items) } else { ordered_list(1, items) }))
    }

    /// Whether an item with this marker starts at `pos`.
    fn is_item(&self, s: &str, pos: usize, marker: &str) -> bool {
        let Some(r) = s[pos..].strip_prefix(marker) else { return false };
        // Levels can be left out if the character stays the same.
        let kind = marker.as_bytes()[marker.len() - 1];
        let more = r.trim_start_matches(kind as char);
        if let Some((tag, n)) = html::tag(r.trim_start_matches(' ')).filter(|(t, _)| !t.closing && is_code(&t.name)) {
            // Code can take several lines, but not within a list.
            if raw_element(&r.trim_start_matches(' ')[n..], &tag.name).is_some_and(|(text, _)| text.contains('\n')) {
                return false;
            }
        }
        kind == b';' || !more.as_bytes().first().is_some_and(|b| is_list_char(*b))
    }

    /// An item. If it only has a list and is the `deepest` one, its text
    /// follows the other markers.
    fn item(&mut self, s: &str, pos: &mut usize, marker: &str, deepest: bool) -> Result<Vec<Block>> {
        let mut blocks = Vec::new();
        let kind = marker.as_bytes()[marker.len() - 1] as char;
        let has_text = deepest || !s[*pos + marker.len()..].starts_with(kind);
        if has_text {
            *pos = s.len() - s[*pos + marker.len()..].trim_start_matches(kind).len();
            blocks = self.item_text(s, pos)?;
        }
        while let Some(r) = s[*pos..].strip_prefix(marker) {
            if !r.as_bytes().first().is_some_and(|b| is_list_char(*b)) {
                break;
            }
            if r.starts_with(":<math") {
                let mut at = *pos + marker.len();
                if let Some(b) = self.display_math(s, &mut at)? {
                    *pos = at;
                    blocks.push(b);
                    continue;
                }
            }
            match self.list(s, pos, marker, !has_text && blocks.is_empty())? {
                Some(b) => push_list(&mut blocks, b),
                None => break,
            }
        }
        Ok(blocks)
    }

    /// The rest of a line of a list. Templates and some elements can take
    /// several lines.
    fn item_text(&mut self, s: &str, pos: &mut usize) -> Result<Vec<Block>> {
        let start = *pos;
        let mut end = start;
        while end < s.len() && !s[end..].starts_with('\n') {
            let rest = &s[end..];
            end += match rest.as_bytes()[0] {
                b'{' | b'<' => unbroken(rest).unwrap_or(1),
                _ => rest.find(['{', '<', '\n']).unwrap_or(rest.len()),
            };
        }
        *pos = (end + 1).min(s.len());
        let text = s[start..end].trim();
        self.item_blocks(text)
    }

    fn item_blocks(&mut self, text: &str) -> Result<Vec<Block>> {
        let mut blocks = Vec::new();
        // What cannot be read is dropped.
        let _ = self.nested(text, &mut blocks);
        compact(&mut blocks);
        Ok(blocks)
    }

    fn definitions(&mut self, s: &str, pos: &mut usize, prefix: &str, deepest: bool) -> Result<Block> {
        let term_marker = format!("{prefix};");
        let marker = format!("{prefix}:");
        let mut items: Vec<(Vec<Inline>, Vec<Vec<Block>>)> = Vec::new();
        loop {
            let mut term = Inlines::new();
            let mut definitions = Vec::new();
            let start = *pos;
            while s[*pos..].starts_with(&term_marker) && definitions.is_empty() {
                *pos += term_marker.len();
                if !term.is_empty() {
                    term.push(Inline::LineBreak);
                }
                let mut ip = InlineParser::new(self, s, *pos);
                term.append(ip.inlines(Until::Colon).trimmed());
                *pos = ip.pos;
                ip.result(())?;
                if s[*pos..].starts_with(':') {
                    *pos += 1;
                    definitions.push(self.item_text(s, pos)?);
                } else {
                    *pos = next_line(s, *pos);
                }
            }
            while self.is_item(s, *pos, &marker) {
                definitions.push(self.item(s, pos, &marker, deepest)?);
            }
            if *pos == start {
                return Ok(Block::DefinitionList(items));
            }
            items.push((term.0, definitions));
        }
    }
}

/// A paragraph, or a figure if there is only an image.
fn paragraph(mut content: Vec<Inline>) -> Block {
    if let [Inline::Image(..)] = content.as_slice() {
        if let Some(Inline::Image(a, alt, target)) = content.pop() {
            let image = Inline::Image(a, Vec::new(), target);
            return Block::Figure(
                Attr::empty(),
                Caption(None, vec![Block::Plain(alt)]),
                vec![Block::Plain(vec![image])],
            );
        }
    }
    Block::Para(content)
}

/// Adds a list. Definitions go on with the ones just before them.
fn push_list(blocks: &mut Vec<Block>, list: Block) {
    let list = match (blocks.last_mut(), list) {
        (Some(Block::DefinitionList(items)), Block::DefinitionList(more)) => {
            for (term, definitions) in more {
                match items.last_mut() {
                    Some(last) if term.is_empty() => last.1.extend(definitions),
                    _ => items.push((term, definitions)),
                }
            }
            return;
        }
        (_, list) => list,
    };
    blocks.push(list);
}

fn ordered_list(start: i64, items: Vec<Vec<Block>>) -> Block {
    Block::OrderedList(ListAttributes(start, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim), items)
}

/// Makes the first block plain if it is a paragraph.
fn compact(blocks: &mut [Block]) {
    if let Some(b @ Block::Para(_)) = blocks.first_mut() {
        if let Block::Para(ils) = std::mem::replace(b, Block::HorizontalRule) {
            *b = Block::Plain(ils);
        }
    }
}

fn code_attributes(tag: &Tag) -> Attr {
    let mut a = Attr::empty();
    match tag.name.as_str() {
        "pre" => {}
        "haskell" => a.1.push("haskell".into()),
        _ => {
            let get = |key: &str| tag.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
            a.1.extend(get("lang"));
            if get("line").is_some() {
                a.1.push("numberLines".into());
            }
            a.2.extend(get("start").map(|v| ("startFrom".to_string(), v)));
        }
    }
    a
}

/// Turns the text in inlines into code.
pub fn code_inlines(ils: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::new();
    for i in ils {
        let text = match i {
            Inline::Str(s) => s,
            Inline::Space => " ".to_string(),
            Inline::SoftBreak => " ".to_string(),
            Inline::Emph(x) => {
                out.push(Inline::Emph(code_inlines(x)));
                continue;
            }
            Inline::Strong(x) => {
                out.push(Inline::Strong(code_inlines(x)));
                continue;
            }
            Inline::Strikeout(x) => {
                out.push(Inline::Strikeout(code_inlines(x)));
                continue;
            }
            Inline::Superscript(x) => {
                out.push(Inline::Superscript(code_inlines(x)));
                continue;
            }
            Inline::Subscript(x) => {
                out.push(Inline::Subscript(code_inlines(x)));
                continue;
            }
            Inline::Underline(x) => {
                out.push(Inline::Underline(code_inlines(x)));
                continue;
            }
            Inline::Span(a, x) => {
                out.push(Inline::Span(a, code_inlines(x)));
                continue;
            }
            Inline::Quoted(q, x) => {
                out.push(Inline::Quoted(q, code_inlines(x)));
                continue;
            }
            Inline::Link(a, x, t) => {
                out.push(Inline::Link(a, code_inlines(x), t));
                continue;
            }
            Inline::Image(a, x, t) => {
                out.push(Inline::Image(a, code_inlines(x), t));
                continue;
            }
            other => {
                out.push(other);
                continue;
            }
        };
        match out.last_mut() {
            Some(Inline::Code(a, last)) if a.is_empty() => last.push_str(&text),
            _ => out.push(Inline::Code(Attr::empty(), text)),
        }
    }
    out
}
