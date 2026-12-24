//! Reads TWiki markup.

use super::common::builder::{self, attr, plain, row, Inlines};
use super::common::chars::{is_alnum, is_alpha};
use super::common::headings::HeadingIds;
use super::common::html;
use super::common::parser::P as Cursor;
use super::common::{in_file, parse_error, source, with_deep_stack};
use panoxide_core::ast::*;
use panoxide_core::builder::simple_cell;
use panoxide_core::uri::{decode_entities, decode_entity, escape_uri, scan_email, scan_uri};
use panoxide_core::{Env, Input, ReaderOptions, Result};
use std::collections::HashSet;

/// Reads `twiki`.
pub fn read_twiki(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = source(input, opts);
    let result = with_deep_stack(|| {
        let mut r = Reader { opts, ids: HeadingIds::default() };
        Ok(Pandoc::new(Meta::new(), r.blocks(&text, true)?))
    });
    in_file(result, env)
}

struct Reader<'a> {
    opts: &'a ReaderOptions,
    ids: HeadingIds,
}

/// Block elements written as tags.
const BLOCK_TAGS: [&str; 5] = ["verbatim", "pre", "literal", "blockquote", "noautolink"];

fn block_tag(s: &str) -> Option<(html::Tag, usize)> {
    html::tag(s).filter(|(t, _)| !t.closing && BLOCK_TAGS.contains(&t.name.as_str()))
}

/// Level, whether it is excluded from the table of contents, and length of a
/// heading marker.
fn heading_marker(s: &str) -> Option<(i64, bool, usize)> {
    let r = s.strip_prefix("---")?;
    let level = r.bytes().take_while(|b| *b == b'+').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let hidden = r[level..].starts_with("!!");
    Some((level as i64, hidden, 3 + level + if hidden { 2 } else { 0 }))
}

fn is_rule(s: &str) -> bool {
    s.starts_with("---\n")
}

/// The indentation and marker of a list item indented by more than `outer`.
fn list_marker(s: &str, outer: usize) -> Option<&str> {
    let indent = s.len() - s.trim_start_matches(' ').len();
    if !indent.is_multiple_of(3) || indent <= outer {
        return None;
    }
    let marker = &s[indent..];
    let found = ["* ", "$ ", "1. ", "a. ", "A. ", "i. ", "I. "].into_iter().find(|m| marker.starts_with(m))?;
    Some(&s[..indent + found.len()])
}

/// Whether a well-formed list indented by more than `outer` starts at `s`.
fn starts_list(s: &str, outer: usize) -> bool {
    let Some(marker) = list_marker(s, outer) else { return false };
    let mut p = Cursor::new(s, ());
    while p.eat(marker) {
        if marker.ends_with("$ ") && definition_term(&mut p, true).is_none() {
            return false;
        }
        if item_text(&mut p, marker).is_none_or(|text| text.trim().is_empty()) {
            return false;
        }
    }
    true
}

/// Parses the term after a `$` marker and its colon.
fn definition_term(p: &mut Cursor<()>, autolink: bool) -> Option<Inlines> {
    p.skip_spaces();
    let mut ip = InlineParser::new(p.s, p.pos, autolink);
    let term = ip.inlines(Until::Colon);
    p.pos = ip.p.pos;
    (!term.is_empty() && p.eat(": ")).then_some(term)
}

/// The raw text of a list item: its line and the indented ones after it that
/// do not start with `marker`. `None` if a line is indented too little or the
/// last of several lines is blank.
fn item_text<'a>(p: &mut Cursor<'a, ()>, marker: &str) -> Option<&'a str> {
    let start = p.pos;
    p.line();
    while p.peek() == Some(' ') && !p.looking_at(marker) {
        if !p.looking_at("   ") {
            return None;
        }
        p.line();
    }
    let text = &p.s[start..p.pos];
    let last = text.strip_suffix('\n')?.rsplit_once('\n').map(|(_, l)| l);
    last.is_none_or(|l| !l.trim().is_empty()).then_some(text)
}

impl Reader<'_> {
    fn blocks(&mut self, text: &str, autolink: bool) -> Result<Vec<Block>> {
        let mut p = Cursor::new(text, ());
        let mut out = Vec::new();
        loop {
            p.blank_lines();
            if p.rest().trim().is_empty() {
                return Ok(out);
            }
            self.block(&mut p, autolink, &mut out)?;
        }
    }

    fn block(&mut self, p: &mut Cursor<()>, autolink: bool, out: &mut Vec<Block>) -> Result<()> {
        let rest = p.rest();
        if let Some((tag, n)) = block_tag(rest) {
            let (content, len) = html::element_content(&rest[n..], &tag.name);
            p.pos += n + len;
            // Without the final newline some blocks at the end stay text.
            let content = content.trim_matches('\n');
            match tag.name.as_str() {
                "literal" => out.push(Block::RawBlock("html".into(), content.to_string())),
                "blockquote" => {
                    let bs = self.blocks(content, autolink)?;
                    out.push(Block::BlockQuote(bs));
                }
                "noautolink" => {
                    let bs = self.blocks(content, false)?;
                    out.extend(bs);
                }
                _ => out.push(Block::CodeBlock(tag.attr(), content.to_string())),
            }
            return Ok(());
        }
        if let Some((level, hidden, n)) = heading_marker(rest).filter(|_| rest.contains('\n')) {
            p.pos += n;
            p.skip_spaces();
            let ils = self.inlines(p, Until::Line, autolink)?.trimmed();
            p.eat("\n");
            let a = if hidden { attr("", &["unnumbered"], &[]) } else { Attr::empty() };
            out.push(self.ids.heading(self.opts, level, a, ils.0));
            return Ok(());
        }
        if is_rule(rest) {
            p.line();
            out.push(Block::HorizontalRule);
            return Ok(());
        }
        if let Some(marker) = list_marker(rest, 0).filter(|_| starts_list(rest, 0)) {
            let l = self.list(p, marker, autolink)?;
            out.push(l);
            return Ok(());
        }
        if rest.starts_with('|') {
            let start = p.pos;
            if let Some(t) = self.table(p, autolink)? {
                out.push(t);
                return Ok(());
            }
            p.pos = start;
        }
        let ils = self.inlines(p, Until::Paragraph, autolink)?.trimmed();
        if !ils.is_empty() {
            out.push(Block::Para(ils.0));
        }
        Ok(())
    }

    fn inlines(&self, p: &mut Cursor<()>, until: Until, autolink: bool) -> Result<Inlines> {
        let mut ip = InlineParser::new(p.s, p.pos, autolink);
        let out = ip.inlines(until);
        p.pos = ip.p.pos;
        ip.finish(out)
    }

    /// Items with the same indentation and marker.
    fn list(&mut self, p: &mut Cursor<()>, marker: &str, autolink: bool) -> Result<Block> {
        let indent = marker.len() - marker.trim_start_matches(' ').len();
        let mut items = Vec::new();
        let mut definitions = Vec::new();
        while p.eat(marker) {
            if marker.ends_with("$ ") {
                let term = definition_term(p, autolink).unwrap_or_default();
                let text = item_text(p, marker).unwrap_or_default();
                definitions.push((term.0, vec![self.item(text, indent, autolink)?]));
            } else {
                let text = item_text(p, marker).unwrap_or_default();
                items.push(self.item(text, indent, autolink)?);
            }
        }
        if marker.ends_with("$ ") {
            return Ok(Block::DefinitionList(definitions));
        }
        let style = match &marker[indent..] {
            "* " => return Ok(Block::BulletList(items)),
            "a. " => ListNumberStyle::LowerAlpha,
            "A. " => ListNumberStyle::UpperAlpha,
            "i. " => ListNumberStyle::LowerRoman,
            "I. " => ListNumberStyle::UpperRoman,
            _ => ListNumberStyle::DefaultStyle,
        };
        Ok(Block::OrderedList(ListAttributes(1, style, ListNumberDelim::DefaultDelim), items))
    }

    /// The text of an item and the lists nested in it.
    fn item(&mut self, text: &str, indent: usize, autolink: bool) -> Result<Vec<Block>> {
        let mut p = Cursor::new(text, ());
        let ils = self.inlines(&mut p, Until::Item(indent), autolink)?;
        let mut out = plain(ils);
        p.skip_spaces();
        p.eat("\n");
        while let Some(marker) = list_marker(p.rest(), indent) {
            out.push(self.list(&mut p, marker, autolink)?);
        }
        Ok(out)
    }

    fn table(&mut self, p: &mut Cursor<()>, autolink: bool) -> Result<Option<Block>> {
        let mut head = Vec::new();
        let mut specs = Vec::new();
        while let Some((align, cell)) = self.head_cell(p, autolink)? {
            specs.push(ColSpec(align, ColWidth::ColWidthDefault));
            head.push(simple_cell(plain(cell)));
        }
        if !head.is_empty() && !p.eat("|\n") {
            return Ok(None);
        }
        let mut rows = Vec::new();
        while p.looking_at("|") {
            let mut cells = Vec::new();
            while p.eat("|") {
                if !cells.is_empty() && p.eat("\n") {
                    break;
                }
                p.skip_spaces();
                let ils = self.inlines(p, Until::Cell, autolink)?;
                p.skip_spaces();
                if !p.looking_at("|") {
                    return Ok(None);
                }
                cells.push(simple_cell(plain(ils)));
            }
            if cells.is_empty() {
                return Ok(None);
            }
            rows.push(row(cells));
        }
        if rows.is_empty() {
            return Ok(None);
        }
        if specs.is_empty() {
            specs = builder::default_specs(rows[0].1.len());
        }
        Ok(Some(builder::simple_table(specs, vec![row(head)], rows)))
    }

    /// A cell of the form `| *x* `. The spaces give the alignment.
    fn head_cell(&mut self, p: &mut Cursor<()>, autolink: bool) -> Result<Option<(Alignment, Inlines)>> {
        let start = p.pos;
        if p.eat("|") {
            let left = p.skip_spaces();
            if p.eat("*") {
                let ils = self.inlines(p, Until::HeadCell, autolink)?;
                if p.eat("*") {
                    let right = p.skip_spaces();
                    let align = if left >= 2 && left == right {
                        Alignment::AlignCenter
                    } else if left > right {
                        Alignment::AlignRight
                    } else {
                        Alignment::AlignLeft
                    };
                    return Ok(Some((align, ils)));
                }
            }
        }
        p.pos = start;
        Ok(None)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Until {
    End,
    Line,
    Paragraph,
    Colon,
    /// Up to a list nested in an item with this indentation.
    Item(usize),
    Cell,
    HeadCell,
    Closing(&'static str),
}

struct InlineParser<'a> {
    p: Cursor<'a, ()>,
    autolink: bool,
    /// Openers known not to be closed.
    failed: HashSet<(usize, &'static str)>,
    /// Position of a paragraph break within an inline element.
    error: Option<usize>,
}

impl<'a> InlineParser<'a> {
    fn new(s: &'a str, pos: usize, autolink: bool) -> Self {
        InlineParser { p: Cursor { s, pos, st: () }, autolink, failed: HashSet::new(), error: None }
    }

    fn finish(&self, out: Inlines) -> Result<Inlines> {
        match self.error {
            Some(at) => Err(parse_error(self.p.s, at, "'\\n'")),
            None => Ok(out),
        }
    }

    fn inlines(&mut self, until: Until) -> Inlines {
        let mut out = Inlines::new();
        while let Some(c) = self.p.peek() {
            match (until, c) {
                (Until::Line, '\n') => break,
                (Until::Colon, ':') => break,
                (Until::Cell, '|' | ' ') if self.p.rest().trim_start_matches(' ').starts_with('|') => break,
                (Until::HeadCell, '*') if self.p.rest()[1..].trim_start_matches(' ').starts_with('|') => break,
                (Until::Closing(s), _) if !out.is_empty() && self.closes(s) => break,
                (Until::Paragraph, '\n' | ' ') if self.paragraph_ends() => break,
                (Until::Item(n), '\n' | ' ') if self.item_ends(n) => break,
                (_, ' ' | '\t' | '\n') => {
                    if !self.whitespace(&mut out) {
                        break;
                    }
                }
                _ => self.inline(c, until, &mut out),
            }
        }
        out
    }

    /// Spaces together with a newline that is not followed by another one.
    fn whitespace(&mut self, out: &mut Inlines) -> bool {
        let spaces = self.p.skip_spaces();
        if self.p.looking_at("\n") {
            let after = &self.p.rest()[1..];
            if after.starts_with('\n') {
                if spaces == 0 {
                    return false;
                }
            } else {
                self.p.eat("\n");
                if after.is_empty() {
                    return true;
                }
            }
        }
        out.push(Inline::Space);
        true
    }

    /// Whether a list follows the current line, which has some text.
    fn item_ends(&self, indent: usize) -> bool {
        let line = self.p.s[..self.p.pos].trim_end_matches(' ');
        let next = self.p.rest().trim_start_matches(' ').strip_prefix('\n');
        !line.ends_with('\n') && next.is_some_and(|s| starts_list(s, indent))
    }

    fn paragraph_ends(&self) -> bool {
        let rest = self.p.rest().trim_start_matches([' ', '\t']);
        let Some(s) = rest.strip_prefix('\n') else { return false };
        s.split('\n').next().unwrap_or_default().trim().is_empty()
            || (heading_marker(s).is_some() && s.contains('\n'))
            || is_rule(s)
            || block_tag(s).is_some()
            || starts_list(s, 0)
            || (s.starts_with('|') && {
                let mut r = Reader { opts: &ReaderOptions::default(), ids: HeadingIds::default() };
                let mut p = Cursor::new(s, ());
                matches!(r.table(&mut p, self.autolink), Ok(Some(_)))
            })
    }

    fn closes(&self, delim: &str) -> bool {
        self.p.looking_at(delim)
            && self.p.rest()[delim.len()..].chars().next().is_none_or(|c| c.is_whitespace() || "!),.:?|".contains(c))
    }

    fn inline(&mut self, c: char, until: Until, out: &mut Inlines) {
        let start = self.p.pos;
        let after_word = self.p.prev().is_some_and(is_alnum);
        let found = match c {
            '%' if self.p.eat("%BR%") => Some(Inline::LineBreak),
            '%' => self.variable(),
            '*' => self.enclosed("*").map(Inline::Strong),
            '_' => self
                .enclosed("__")
                .map(|v| Inline::Emph(vec![Inline::Strong(v)]))
                .or_else(|| self.enclosed("_").map(Inline::Emph)),
            '=' => self
                .code("==")
                .map(|c| Inline::Strong(vec![c]))
                .or_else(|| self.code("=")),
            '<' => {
                if let Some(n) = html::comment(self.p.rest()) {
                    self.p.pos += n;
                    return;
                }
                if self.p.eat("<nop>") {
                    let s = self.p.take_while(|c| !c.is_whitespace());
                    if !s.is_empty() {
                        return out.push_str(s);
                    }
                    self.p.pos = start;
                }
                self.element()
            }
            '!' => {
                self.p.pos += 1;
                let s = self.p.take_while(|c| !c.is_whitespace());
                return out.push_str(if s.is_empty() { "!" } else { s });
            }
            '[' => self.link(),
            '&' => match decode_entity(self.p.rest()) {
                Some((s, n)) => {
                    self.p.pos += n;
                    return out.push_str(&s);
                }
                None => None,
            },
            '\\' if until == Until::Cell && self.p.eat("\\\n") => return,
            _ => None,
        };
        if let Some(x) = found {
            return out.push(x);
        }
        if self.autolink && !after_word {
            if let Some(x) = self.automatic_link() {
                return out.push(x);
            }
        }
        if is_alnum(c) {
            out.push_str(self.p.take_while(is_alnum));
        } else {
            self.p.pos = start + c.len_utf8();
            out.push_str(&self.p.s[start..self.p.pos]);
        }
    }

    fn automatic_link(&mut self) -> Option<Inline> {
        let rest = self.p.rest();
        if let Some((n, label)) = scan_uri(rest) {
            self.p.pos += n;
            return Some(builder::link(Inlines::str(label), escape_uri(&rest[..n]), ""));
        }
        if let Some((n, label)) = scan_email(rest) {
            self.p.pos += n;
            return Some(builder::link(Inlines::str(label), escape_uri(&format!("mailto:{}", &rest[..n])), ""));
        }
        // WikiWords: an uppercase letter after lowercase ones.
        let n = rest.find(|c| !is_alnum(c)).unwrap_or(rest.len());
        let word = &rest[..n];
        let tail = word.strip_prefix(char::is_uppercase)?;
        let after = tail.trim_start_matches(|c: char| is_alnum(c) && !c.is_uppercase());
        if after.len() == tail.len() || after.is_empty() {
            return None;
        }
        self.p.pos += n;
        let target = Target(word.to_string(), String::new());
        Some(Inline::Link(attr("", &["wikilink"], &[]), vec![Inline::Str(word.to_string())], target))
    }

    fn enclosed(&mut self, delim: &'static str) -> Option<Vec<Inline>> {
        let start = self.p.pos;
        if self.failed.contains(&(start, delim)) || !self.p.eat(delim) {
            return None;
        }
        if !self.p.peek().is_none_or(char::is_whitespace) && !self.closes(delim) {
            let content = self.inlines(Until::Closing(delim));
            if self.closes(delim) && content.0.last() != Some(&Inline::Space) {
                self.p.eat(delim);
                return Some(content.0);
            }
        }
        self.p.pos = start;
        self.failed.insert((start, delim));
        None
    }

    fn code(&mut self, delim: &str) -> Option<Inline> {
        let start = self.p.pos;
        if self.p.eat(delim) && !self.p.peek().is_none_or(char::is_whitespace) && !self.closes(delim) {
            let from = self.p.pos;
            while self.p.eat_if(|c| c != '\n').is_some() {
                if self.closes(delim) {
                    if self.p.prev().is_some_and(char::is_whitespace) {
                        break;
                    }
                    let text = &self.p.s[from..self.p.pos];
                    self.p.eat(delim);
                    return Some(builder::code(decode_entities(text)));
                }
            }
        }
        self.p.pos = start;
        None
    }

    /// `%NAME%` or `%NAME{parameters}%`
    fn variable(&mut self) -> Option<Inline> {
        let start = self.p.pos;
        let found = self.variable_inner();
        if found.is_none() {
            self.p.pos = start;
        }
        found
    }

    fn variable_inner(&mut self) -> Option<Inline> {
        self.p.eat("%");
        let from = self.p.pos;
        self.p.eat_if(is_alpha)?;
        self.p.take_while(|c| is_alnum(c) || c == '_');
        let name = &self.p.s[from..self.p.pos];
        let mut a = attr("", &["twiki-macro", name], &[]);
        let mut content = Vec::new();
        if self.p.eat("{") {
            let text = self.parameters(&mut a.2)?.join(" ");
            self.p.eat("}");
            content.push(Inline::Str(text));
        }
        if !self.p.eat("%") || (content.is_empty() && self.p.peek().is_some_and(|c| is_alnum(c) || c == '%')) {
            return None;
        }
        Some(Inline::Span(a, content))
    }

    /// Collects `key=value` into `pairs` and returns the other words.
    fn parameters(&mut self, pairs: &mut Vec<(String, String)>) -> Option<Vec<&'a str>> {
        let mut words = Vec::new();
        loop {
            self.p.take_while(char::is_whitespace);
            if self.p.peek()? == '}' {
                return Some(words);
            }
            if let Some(kv) = self.parameter() {
                pairs.push(kv);
            } else {
                words.push(self.quoted().unwrap_or_else(|| self.p.take_while(|c| c != '}')));
            }
        }
    }

    fn quoted(&mut self) -> Option<&'a str> {
        let r = self.p.rest().strip_prefix('"').filter(|r| !r.starts_with(char::is_whitespace))?;
        let n = r.find('"').filter(|n| *n > 0)?;
        self.p.pos += n + 2;
        Some(&r[..n])
    }

    fn parameter(&mut self) -> Option<(String, String)> {
        let start = self.p.pos;
        let key = self.p.take_while(|c| is_alnum(c) || c == '_');
        if key.starts_with(is_alpha) && self.p.eat("=") {
            if let Some(v) = self.quoted() {
                return Some((key.to_string(), v.to_string()));
            }
            let v = self.p.take_while(|c| c != ' ' && c != '}');
            if !v.is_empty() {
                return Some((key.to_string(), v.to_string()));
            }
        }
        self.p.pos = start;
        None
    }

    fn element(&mut self) -> Option<Inline> {
        let rest = self.p.rest();
        let (tag, n) = html::tag(rest)?;
        if tag.closing || !["b", "strong", "i", "em", "code"].contains(&tag.name.as_str()) {
            return None;
        }
        let (content, len) = html::element_content(&rest[n..], &tag.name);
        let from = self.p.pos + n;
        self.p.pos = from + len;
        if tag.name == "code" {
            let text = content.strip_suffix('\n').filter(|_| self.p.at_end()).unwrap_or(content);
            return Some(Inline::Code(tag.attr(), decode_entities(text).into_owned()));
        }
        let from = from + usize::from(content.starts_with('\n'));
        let content = content.strip_prefix('\n').unwrap_or(content);
        let mut sub = InlineParser::new(content, 0, self.autolink);
        let ils = sub.inlines(Until::End);
        if !sub.p.rest().trim_matches('\n').is_empty() {
            self.error.get_or_insert(from + sub.p.pos);
        }
        if let Some(e) = sub.error {
            self.error.get_or_insert(from + e);
        }
        Some(if tag.name.starts_with(['b', 's']) { Inline::Strong(ils.0) } else { Inline::Emph(ils.0) })
    }

    /// `[[target]]` or `[[target][label]]`
    fn link(&mut self) -> Option<Inline> {
        let r = self.p.rest().strip_prefix("[[")?;
        let n = r.find(']').filter(|n| *n > 0)?;
        let target = &r[..n];
        let mut rest = &r[n..];
        let mut label = Inlines::str(target);
        if let Some(l) = rest.strip_prefix("][") {
            let n = l.find(']').filter(|n| *n > 0)?;
            let mut sub = InlineParser::new(&l[..n], 0, false);
            label = sub.inlines(Until::End);
            rest = &l[n..];
        }
        rest = rest.strip_prefix("]]")?;
        self.p.pos = self.p.s.len() - rest.len();
        Some(builder::link(label, target, ""))
    }
}
