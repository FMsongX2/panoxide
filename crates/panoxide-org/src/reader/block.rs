//! Block elements: paragraphs, lists, drawers, `#+begin_...` blocks.

use super::inline::Pre;
use super::source::{indent, is_blank, strip_prefix_ci, trim, Source};
use super::{headline, latex};
use super::{Drawers, Reader, Tex};
use panoxide_core::ast::*;
use panoxide_core::util::is_alnum;
use panoxide_core::Error;
use std::borrow::Cow;

/// `#+caption:`, `#+name:` and `#+attr_html:` lines before a block.
#[derive(Default)]
pub(super) struct Attributes {
    pub name: Option<String>,
    pub label: Option<String>,
    pub caption: Option<Vec<Inline>>,
    pub html: Vec<(String, String)>,
}

impl Attributes {
    pub fn id(&self) -> String {
        self.label
            .clone()
            .or_else(|| self.name.clone())
            .unwrap_or_default()
    }

    pub fn caption(&self) -> Vec<Block> {
        self.caption
            .iter()
            .filter(|c| !c.is_empty())
            .map(|c| Block::Plain(c.clone()))
            .collect()
    }
}

/// Where a run of blocks appears.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Context {
    /// Every paragraph is a paragraph.
    Normal,
    /// The text ends without a line break: the last paragraph is plain text.
    Open,
}

pub(super) type Parsed = Option<(Vec<Block>, usize)>;

fn attr(id: String, classes: Vec<String>) -> Attr {
    Attr(id, classes, vec![])
}

impl Reader<'_> {
    /// Parses the lines `i..end` up to the first headline. Returns the index
    /// of the line where it stopped.
    pub(super) fn blocks(
        &mut self,
        src: &Source,
        mut i: usize,
        end: usize,
        ctx: Context,
    ) -> (Vec<Block>, usize) {
        let mut out = Vec::new();
        loop {
            i = src.skip_blank(i, end);
            if i >= end || self.error.is_some() || headline::is_headline(src.lines[i]) {
                return (out, i);
            }
            if src.open_line == Some(i) {
                self.check_open_line(src.lines[i].trim_start());
                out.extend(self.paragraph(src, i, end, ctx).0);
                return (out, end);
            }
            let (blocks, next) = self.block(src, i, end, ctx);
            out.extend(blocks);
            i = next;
        }
    }

    /// Parses a separate text such as a list item or a footnote.
    pub(super) fn blocks_of(&mut self, text: &str, ctx: Context) -> Vec<Block> {
        let src = Source::new(text);
        self.nested(|r| {
            let outer = std::mem::replace(&mut r.inline.pre, Pre::Anything);
            let chunk = r.chunk.replace(0);
            let blocks = r.blocks(&src, 0, src.lines.len(), ctx).0;
            r.inline.pre = outer;
            r.chunk = chunk;
            blocks
        })
    }

    /// The contents of a drawer.
    fn drawer_contents(&mut self, src: &Source, from: usize, to: usize) -> Vec<Block> {
        self.nested(|r| {
            let chunk = r.chunk.replace(from);
            let outer = std::mem::replace(&mut r.inline.pre, Pre::Anything);
            let blocks = r.blocks(src, from, to, Context::Normal).0;
            r.inline.pre = outer;
            r.chunk = chunk;
            blocks
        })
    }

    /// The blocks between the first and last line of a block element.
    fn contents(&mut self, lines: &[&str]) -> Vec<Block> {
        self.blocks_of(&literal_text(lines, false), Context::Normal)
    }

    /// Handles elements that cannot be in a line without an end.
    fn check_open_line(&mut self, start: &str) {
        if start.starts_with("#+") {
            self.broken_include = true;
        } else if start.starts_with('|') {
            self.fail(Error::not_implemented("Org files that end within a table"));
        }
    }

    fn block(&mut self, src: &Source, i: usize, end: usize, ctx: Context) -> (Vec<Block>, usize) {
        let line = src.lines[i];
        let start = line.trim_start();
        let found = match start.as_bytes()[0] {
            b'#' if is_comment(start) => Some((Vec::new(), i + 1)),
            b'#' if start.starts_with("#+") => self.special_line(src, i, end),
            b':' => self
                .drawer(src, i, end)
                .or_else(|| example_lines(src, i, end)),
            b'-' if is_rule(start) => Some((vec![Block::HorizontalRule], i + 1)),
            b'\\' => self.latex_environment(src, i, end),
            b'|' => {
                let (table, next) = self.table(src, i, end, &Attributes::default());
                Some((table.into_iter().collect(), next))
            }
            b'+' if line.starts_with("+-") => self.grid_table(src, i, end, &Attributes::default()),
            b'[' => self.note_definition(src, i, end),
            _ => None,
        };
        found
            .or_else(|| self.list(src, i, end, ctx))
            .unwrap_or_else(|| self.paragraph(src, i, end, ctx))
    }

    /// Whether line `i` starts a block that ends a paragraph before it.
    fn starts_block(&self, src: &Source, i: usize) -> bool {
        let line = src.lines[i];
        let start = line.trim_start();
        let Some(first) = start.bytes().next() else {
            return true;
        };
        if src.open_line == Some(i) {
            return headline::is_headline(line);
        }
        let found = match first {
            b'#' => is_comment(start) || start.starts_with("#+"),
            b':' => drawer_name(start).is_some() || is_example(start),
            b'-' => is_rule(start),
            b'|' => true,
            b'+' => start.starts_with("+-"),
            b'[' => self.note_label(line).is_some(),
            b'\\' => {
                latex::environment_name(start).is_some_and(|name| !latex::is_math_environment(name))
            }
            _ => false,
        };
        found || headline::is_headline(line) || self.is_list_start(line)
    }

    /// Text up to a blank line or the start of another block.
    pub(super) fn paragraph(
        &mut self,
        src: &Source,
        i: usize,
        end: usize,
        ctx: Context,
    ) -> (Vec<Block>, usize) {
        let from = src.offset(i);
        let mut last = i + 1;
        if i > self.chunk.unwrap_or(0) {
            self.inline.pre = Pre::At(src.text.as_ptr() as usize + from);
        }
        // Formulas may extend beyond the end of the paragraph.
        let pre = self.inline.pre;
        let (content, next) = loop {
            self.inline.pre = pre;
            while last < end {
                let after_break = src.lines[last - 1].trim_end().ends_with("\\\\");
                if src.is_blank(last) {
                    // The line break already ended the line before.
                    if !after_break || last + 1 >= end || self.starts_block(src, last + 1) {
                        break;
                    }
                } else if !after_break && self.starts_block(src, last) {
                    break;
                }
                last += 1;
            }
            let after = src.offset(last);
            let stop = from
                + src.text[from..after]
                    .trim_end_matches([' ', '\t', '\n'])
                    .len();
            let (content, reached) = self.inlines_in(src.text, from, stop, src.offset(end));
            if reached <= after {
                break (content, last);
            }
            last = src.line_at(reached, last) + 1;
        };
        let plain = match ctx {
            _ if next >= end => {
                ctx == Context::Open || matches!(content.last(), Some(Inline::LineBreak))
            }
            _ => self.in_list && self.is_list_start(src.lines[next]),
        };
        (
            vec![if plain {
                Block::Plain(content)
            } else {
                Block::Para(content)
            }],
            next,
        )
    }

    fn latex_environment(&mut self, src: &Source, i: usize, end: usize) -> Parsed {
        let (name, last) = latex::environment(src, i, end)?;
        if latex::is_math_environment(name) {
            return None;
        }
        let blocks = match self.settings.tex {
            Tex::Yes => vec![Block::RawBlock(
                "latex".into(),
                format!("{}\n", src.slice(i, last + 1).trim()),
            )],
            Tex::No => Vec::new(),
            Tex::Verbatim => return None,
        };
        Some((blocks, last + 1))
    }

    /// `:name:` ... `:end:`
    fn drawer(&mut self, src: &Source, i: usize, end: usize) -> Parsed {
        let name = drawer_name(src.lines[i].trim_start())?;
        let is_end = |l: &str| l.trim().eq_ignore_ascii_case(":end:").then_some(());
        let last = src.find_end(i + 1, end, ":end:".into(), is_end)?.0;
        let shown = match &self.settings.drawers {
            _ if name.eq_ignore_ascii_case("properties") => false,
            Drawers::Except(names) => !names.contains(&name.to_uppercase()),
            Drawers::Only(names) => names.contains(&name.to_uppercase()),
        };
        let blocks = self.drawer_contents(src, i + 1, last);
        let classes = vec![name.to_uppercase(), "drawer".into()];
        let out = if shown {
            vec![Block::Div(attr(String::new(), classes), blocks)]
        } else {
            Vec::new()
        };
        Some((out, last + 1))
    }

    /// The label of a footnote definition and the text after it.
    pub(super) fn note_label<'t>(&self, line: &'t str) -> Option<(&'t str, &'t str)> {
        let (label, rest) = line.strip_prefix('[')?.split_once(']')?;
        let valid = match label.strip_prefix("fn:") {
            Some(name) => !name.is_empty() && !name.contains([' ', '\t']),
            None => !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit()),
        };
        (valid && !rest.starts_with('[')).then_some((label, rest))
    }

    fn note_definition(&mut self, src: &Source, i: usize, end: usize) -> Parsed {
        let (label, rest) = self.note_label(src.lines[i])?;
        let mut last = i + 1;
        while last < end {
            let line = src.lines[last];
            let two_blank = src.is_blank(last) && src.is_blank(last + 1);
            if two_blank || headline::is_headline(line) || self.note_label(line).is_some() {
                break;
            }
            if let Some((block, _)) = block_end(src, last, end) {
                last = block + 1;
                // In contrast to text, a blank line after a block ends the note.
                if src.is_blank(last) {
                    break;
                }
                continue;
            }
            last += 1;
        }
        let text = &src.text[src.offset(i) + src.lines[i].len() - rest.len()..src.offset(last)];
        let text = text.trim_start_matches([' ', '\t']);
        let blocks = self.blocks_of(text, Context::Normal);
        self.notes.insert(label.to_string(), blocks);
        Some((Vec::new(), last))
    }

    /// Lines starting with `#+`: keywords, blocks and what applies to the
    /// element after them.
    fn special_line(&mut self, src: &Source, i: usize, end: usize) -> Parsed {
        let (attributes, at) = self.attributes(src, i, end);
        if at < end {
            if let Some(found) = self.with_attributes(src, at, end, &attributes) {
                return Some(found);
            }
        }
        if at > i {
            let raw = src.lines[i..at].iter().map(|l| raw_line(l)).collect();
            return Some((raw, at));
        }
        if let Some(rest) = strip_prefix_ci(src.lines[i].trim_start(), "#+begin:") {
            if let Some(found) = self.dynamic_block(src, i, end, rest) {
                return Some(found);
            }
        }
        self.keyword(src, i, end)
    }

    /// Reads the affiliated keywords starting at line `i`.
    fn attributes(&mut self, src: &Source, mut i: usize, end: usize) -> (Attributes, usize) {
        let mut out = Attributes::default();
        while i < end {
            let Some((key, value)) = src.lines[i]
                .trim_start()
                .strip_prefix("#+")
                .and_then(|l| l.split_once(':'))
            else {
                break;
            };
            let value = trim(value);
            match key.to_ascii_lowercase().as_str() {
                "caption" => {
                    let caption = self.inlines_of(value);
                    match &mut out.caption {
                        Some(old) => {
                            old.push(Inline::Space);
                            old.extend(caption);
                        }
                        None => out.caption = Some(caption),
                    }
                }
                "name" => out.name = Some(value.into()),
                "label" => out.label = Some(value.into()),
                "attr_html" => out.html.extend(html_attributes(value)),
                "results" => {}
                "attr_latex" => {}
                _ => break,
            }
            i += 1;
        }
        (out, i)
    }

    /// The element at line `i` if it is one that can have attributes.
    fn with_attributes(&mut self, src: &Source, i: usize, end: usize, a: &Attributes) -> Parsed {
        let start = src.lines[i].trim_start();
        if let Some(rest) = strip_prefix_ci(start, "#+begin_") {
            let (mut blocks, next) = self.begin_block(src, i, end, rest, a)?;
            // Text after the end marker counts as a line of its own.
            let (last, rest) = block_end(src, i, end)?;
            if is_blank(rest) {
                return Some((blocks, next));
            }
            let from = rest.trim_start().as_ptr() as usize - src.text.as_ptr() as usize;
            let src = Source::new(&src.text[from..src.offset(end)]);
            let (more, lines) =
                self.nested(|r| r.blocks(&src, 0, src.lines.len(), Context::Normal));
            blocks.extend(more);
            return Some((blocks, last + lines));
        }
        if start.starts_with('|') {
            let (table, next) = self.table(src, i, end, a);
            return Some((table.into_iter().collect(), next));
        }
        if src.lines[i].starts_with("+-") {
            return self.grid_table(src, i, end, a);
        }
        self.figure(src, i, end, a)
    }

    /// A paragraph that consists of one image.
    fn figure(&mut self, src: &Source, i: usize, end: usize, a: &Attributes) -> Parsed {
        let line = src.lines[i].trim();
        let target = line.strip_prefix("[[")?.strip_suffix("]]")?;
        if target.contains(['[', ']'])
            || i + 1 < end && !src.is_blank(i + 1) && !self.starts_block(src, i + 1)
        {
            return None;
        }
        let url = self.image_url(target)?;
        let id = a.id();
        let mut attr = Attr(id.clone(), vec![], a.html.clone());
        if a.caption.is_none() {
            let title = id;
            let image = Inline::Image(attr, vec![], Target(url, title));
            return Some((vec![Block::Para(vec![image])], i + 1));
        }
        let image = Inline::Image(Attr::empty(), vec![], Target(url, String::new()));
        attr.0 = id;
        let figure = Block::Figure(
            attr,
            Caption(None, a.caption()),
            vec![Block::Plain(vec![image])],
        );
        Some((vec![figure], i + 1))
    }

    /// `#+begin_name arguments` ... `#+end_name`; `rest` follows `#+begin_`.
    fn begin_block(
        &mut self,
        src: &Source,
        i: usize,
        end: usize,
        rest: &str,
        a: &Attributes,
    ) -> Parsed {
        let name = rest.split_whitespace().next()?;
        if !rest.starts_with(name) {
            return None;
        }
        let arguments = &rest[name.len()..];
        let last = block_end(src, i, end)?.0;
        let lines = &src.lines[i + 1..last];
        let next = last + 1;
        let contents = |r: &mut Self| r.contents(lines);
        let lower = name.to_ascii_lowercase();
        let block = match lower.as_str() {
            "src" => return Some(self.source_block(src, i, last, end, arguments, a)),
            "comment" => return Some((Vec::new(), next)),
            "example" => {
                let switches = parse_switches(arguments.trim_start())?;
                if !switches.rest.is_empty() {
                    return None;
                }
                let mut attr = attr(a.id(), Vec::new());
                switches.apply(&mut attr);
                Block::CodeBlock(attr, literal_text(lines, switches.keep_indent))
            }
            "export" => {
                let format = arguments.split_whitespace().next()?;
                Block::RawBlock(format.to_ascii_lowercase(), literal_text(lines, false))
            }
            "html" | "latex" | "ascii" => Block::RawBlock(lower, literal_text(lines, false)),
            "verse" => {
                let text = literal_text(lines, false);
                Block::LineBlock(text.lines().map(|l| self.verse_line(l)).collect())
            }
            "quote" => Block::BlockQuote(contents(self)),
            _ if name == "abstract" => {
                let blocks = contents(self);
                self.meta
                    .insert("abstract".into(), MetaValue::MetaBlocks(blocks));
                return Some((Vec::new(), next));
            }
            "note" | "warning" | "tip" | "caution" | "important" => {
                let mut title = lower.clone();
                title[..1].make_ascii_uppercase();
                let title = Block::Para(vec![Inline::Str(title)]);
                let mut blocks = vec![Block::Div(
                    attr(String::new(), vec!["title".into()]),
                    vec![title],
                )];
                blocks.extend(contents(self));
                Block::Div(Attr(a.id(), vec![lower], vec![]), blocks)
            }
            _ => {
                let mut attr = Attr::empty();
                for (key, value) in &a.html {
                    match key.as_str() {
                        "id" => attr.0 = value.clone(),
                        "class" if !attr.1.is_empty() => {}
                        "class" => attr.1.extend(value.split_whitespace().map(String::from)),
                        _ => attr.2.push((key.clone(), value.clone())),
                    }
                }
                attr.1.push(name.into());
                attr.2.extend(parameters(arguments.trim()));
                Block::Div(attr, contents(self))
            }
        };
        Some((vec![block], next))
    }

    /// `#+begin: name arguments` ... `#+end:`
    fn dynamic_block(&mut self, src: &Source, i: usize, end: usize, rest: &str) -> Parsed {
        let name = rest.split_whitespace().next()?;
        let is_end = |l: &str| l.trim().eq_ignore_ascii_case("#+end:").then_some(());
        let last = src.find_end(i + 1, end, "#+end:".into(), is_end)?.0;
        let kvs = parameters(rest.trim_start()[name.len()..].trim());
        let blocks = self.contents(&src.lines[i + 1..last]);
        Some((
            vec![Block::Div(
                Attr(String::new(), vec![name.into()], kvs),
                blocks,
            )],
            last + 1,
        ))
    }

    fn verse_line(&mut self, line: &str) -> Vec<Inline> {
        let n = indent(line);
        // The end of the line may be marked by `\\\\`.
        let text = line.trim();
        let mut content = match text.ends_with("\\\\") {
            true => self.inlines_of(&format!("{text}\n")),
            false => self.inlines_of(text),
        };
        if n > 0 && !content.is_empty() {
            let spaces = "\u{a0}".repeat(n);
            match content.first_mut() {
                Some(Inline::Str(s)) => s.insert_str(0, &spaces),
                _ => content.insert(0, Inline::Str(spaces)),
            }
        }
        content
    }

    /// A source block and, depending on its `exports` argument, its results.
    fn source_block(
        &mut self,
        src: &Source,
        i: usize,
        last: usize,
        end: usize,
        arguments: &str,
        a: &Attributes,
    ) -> (Vec<Block>, usize) {
        let header = SourceHeader::parse(arguments).unwrap_or_default();
        let lines = &src.lines[i + 1..last];
        let code = literal_text(lines, header.keep_indent);
        let mut attr = header.attr;
        attr.0 = a.id();
        let export = attr.2.iter().find(|(k, _)| k == "exports");
        let (with_code, with_results) = match export.map(|(_, v)| v.as_str()) {
            None | Some("code") => (true, false),
            Some("both") => (true, true),
            Some("results") => (false, true),
            Some(_) => (false, false),
        };
        let mut out = Vec::new();
        if with_code {
            let block = Block::CodeBlock(attr, code);
            out.push(match &a.caption {
                Some(_) => {
                    let class = |c: &str| Attr(String::new(), vec![c.into()], vec![]);
                    let caption = Block::Div(class("caption"), a.caption());
                    Block::Div(class("captioned-content"), vec![caption, block])
                }
                None => block,
            });
        }
        let mut next = last + 1;
        if let Some((results, after)) = self.results(src, next, end) {
            if with_results {
                out.extend(results);
            }
            next = after;
        }
        (out, next)
    }

    /// `#+results:` and the element after it.
    fn results(&mut self, src: &Source, i: usize, end: usize) -> Parsed {
        let start = src.skip_blank(i, end);
        let mut at = start;
        // Captions and names may come before the keyword.
        let is_results = |l: &str| strip_prefix_ci(l, "#+results:").is_some_and(is_blank);
        while at < end && !is_results(src.lines[at]) {
            let key = src.lines[at]
                .trim_start()
                .strip_prefix("#+")
                .and_then(|l| l.split_once(':'))?
                .0;
            let key = key.to_ascii_lowercase();
            if !matches!(key.as_str(), "caption" | "name" | "label") && !key.starts_with("attr_") {
                return None;
            }
            at += 1;
        }
        if at >= end {
            return None;
        }
        let (mut attributes, _) = self.attributes(src, start, at);
        let first = at + 1;
        let (more, at) = self.attributes(src, first, end);
        attributes.name = more.name.or(attributes.name);
        attributes.label = more.label.or(attributes.label);
        attributes.caption = more.caption.or(attributes.caption);
        attributes.html.extend(more.html);
        let has_more = at > first;
        if at >= end || src.is_blank(at) {
            return Some((Vec::new(), first));
        }
        if let Some(found) = self.with_attributes(src, at, end, &attributes) {
            return Some(found);
        }
        if has_more {
            // Lines that apply to nothing are blocks of their own.
            return Some((vec![raw_line(src.lines[first])], first + 1));
        }
        if headline::is_headline(src.lines[at]) {
            return None;
        }
        Some(self.block(src, at, end, Context::Normal))
    }

    pub(super) fn is_list_start(&self, line: &str) -> bool {
        self.marker(line).is_some()
    }

    fn list(&mut self, src: &Source, i: usize, end: usize, ctx: Context) -> Parsed {
        let first = self.marker(src.lines[i])?;
        if !first.ordered {
            if let Some(found) = self.definition_list(src, i, end, &first, ctx) {
                return Some(found);
            }
        }
        let mut items = Vec::new();
        let mut start = 1;
        let (mut at, mut next) = (i, i);
        while let Some(m) = src.lines[..end].get(at).and_then(|l| self.marker(l)) {
            if m.indent != first.indent || m.ordered != first.ordered || src.open_line == Some(at) {
                break;
            }
            let (text, after) = self.item_text(src, at, end, &m);
            let mut text = &*text;
            if let Some((n, rest)) = counter(text) {
                text = rest;
                if items.is_empty() {
                    start = n;
                }
            }
            items.push(self.list_item(text));
            next = after;
            at = after;
        }
        if items.is_empty() {
            return None;
        }
        compact(&mut items);
        let list = if first.ordered {
            let (style, delim) = match self.fancy_lists {
                true => (first.style, first.delim),
                false => (ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim),
            };
            Block::OrderedList(ListAttributes(start, style, delim), items)
        } else {
            Block::BulletList(items)
        };
        Some((vec![list], next))
    }

    /// The text of the item at line `i` after its marker, and the index of the
    /// line after it. Lines lose the indentation that makes them part of the
    /// item, except in blocks, which belong to it however they are indented.
    fn item_text<'t>(
        &self,
        src: &Source<'t>,
        i: usize,
        end: usize,
        m: &Marker,
    ) -> (Cow<'t, str>, usize) {
        let first = &src.lines[i][m.len..];
        let belongs = |l: usize| {
            l < end
                && !src.is_blank(l)
                && indent(src.lines[l]) > m.indent
                && src.open_line != Some(l)
        };
        // At most one blank line comes after the first line, any number later.
        let mut last = i + 1;
        if last < end && src.is_blank(last) {
            last += 1;
        }
        if last == i + 1 && !belongs(last) {
            let line = &src.text[src.offset(i) + m.len..src.offset(last)];
            return (line.into(), last);
        }
        let mut text = String::from(first);
        text.push('\n');
        if last > i + 1 {
            text.push('\n');
        }
        while belongs(last) {
            if let Some((block, _)) = block_end(src, last, end) {
                text.push_str(src.slice(last, block + 1));
                last = block + 1;
            } else {
                text.push_str(&src.lines[last][m.indent + 1..]);
                text.push('\n');
                last += 1;
            }
            while last < end && src.is_blank(last) {
                text.push('\n');
                last += 1;
            }
        }
        (text.into(), last)
    }

    fn list_item(&mut self, text: &str) -> Vec<Block> {
        let mut text = text;
        let mut checkbox = None;
        if self.task_lists {
            for (mark, symbol) in [
                ("[ ]", "\u{2610}"),
                ("[X]", "\u{2612}"),
                ("[-]", "\u{2610}"),
            ] {
                if let Some(rest) = text.trim_start().strip_prefix(mark) {
                    text = rest;
                    checkbox = Some(symbol);
                    break;
                }
            }
        }
        if checkbox.is_none() && headline::is_headline(text.trim_start_matches([' ', '\t'])) {
            return Vec::new();
        }
        let outer_list = std::mem::replace(&mut self.in_list, true);
        let mut blocks = if checkbox.is_none() && is_blank(first_line(text)) {
            self.blocks_of(text, Context::Open)
        } else {
            // Text next to the marker always starts a paragraph.
            let src = Source::new(text.trim_start_matches([' ', '\t']));
            self.nested(|r| {
                let outer = std::mem::replace(&mut r.inline.pre, Pre::Anything);
                let chunk = r.chunk.replace(0);
                let end = src.lines.len();
                let mut out = Vec::new();
                if end > 0 {
                    let next;
                    (out, next) = r.paragraph(&src, 0, end, Context::Open);
                    out.extend(r.blocks(&src, next, end, Context::Open).0);
                }
                r.inline.pre = outer;
                r.chunk = chunk;
                out
            })
        };
        self.in_list = outer_list;
        if let Some(symbol) = checkbox {
            let mark = [Inline::Str(symbol.into()), Inline::Space];
            match blocks.first_mut() {
                Some(Block::Para(i) | Block::Plain(i)) => drop(i.splice(..0, mark)),
                _ => blocks.insert(0, Block::Plain(mark.into())),
            }
        }
        blocks
    }

    fn definition_list(
        &mut self,
        src: &Source,
        i: usize,
        end: usize,
        first: &Marker,
        ctx: Context,
    ) -> Parsed {
        let mut items = Vec::new();
        let (mut at, mut next) = (i, i);
        while let Some(m) = src.lines[..end].get(at).and_then(|l| self.marker(l)) {
            if m.indent != first.indent || m.ordered || src.open_line == Some(at) {
                break;
            }
            let (text, after) = self.item_text(src, at, end, &m);
            let text = &*text;
            let Some((term, _)) = definition_term(first_line(text)) else {
                break;
            };
            let body = &text[term.len()..];
            let body = body[body.find("::").map_or(0, |n| n + 2)..].trim_start_matches([' ', '\t']);
            let term = self.nested_inlines(term.trim());
            // The text only ends with a line if there is a blank one after it.
            let ctx = if after < end { Context::Open } else { ctx };
            let blocks = self.blocks_of(body, ctx);
            items.push((term, vec![blocks]));
            next = after;
            at = after;
        }
        // The last item stays plain text if it is a single paragraph.
        if let Some([rest @ .., last]) = items.last_mut().map(|i| i.1[0].as_mut_slice()) {
            if !rest.iter().any(|b| matches!(b, Block::Para(_))) {
                make_plain(last);
            }
        }
        (!items.is_empty()).then(|| (vec![Block::DefinitionList(items)], next))
    }

    fn marker(&self, line: &str) -> Option<Marker> {
        let n = indent(line);
        let rest = &line[n..];
        let c = *rest.as_bytes().first()?;
        let mut marker = Marker {
            indent: n,
            len: n + 1,
            ordered: false,
            style: ListNumberStyle::Decimal,
            delim: ListNumberDelim::Period,
        };
        if matches!(c, b'-' | b'+') || c == b'*' && n > 0 {
            return ends_marker(&rest[1..]).then_some(marker);
        }
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let len = if digits > 0 {
            digits
        } else if self.fancy_lists && c.is_ascii_alphabetic() {
            let lower = c.is_ascii_lowercase();
            marker.style = if lower {
                ListNumberStyle::LowerAlpha
            } else {
                ListNumberStyle::UpperAlpha
            };
            1
        } else {
            return None;
        };
        marker.delim = match rest.as_bytes().get(len)? {
            b'.' => ListNumberDelim::Period,
            b')' => ListNumberDelim::OneParen,
            _ => return None,
        };
        marker.ordered = true;
        marker.len = n + len + 1;
        ends_marker(&rest[len + 1..]).then_some(marker)
    }
}

/// The last line of the `#+begin_name` block starting at line `i`, and the text
/// after its end marker.
fn block_end<'t>(src: &Source<'t>, i: usize, end: usize) -> Option<(usize, &'t str)> {
    let name = strip_prefix_ci(src.lines[i].trim_start(), "#+begin_")?
        .split_whitespace()
        .next()?;
    let after_end = |l: &'t str| {
        strip_prefix_ci(l.trim_start(), "#+end_").and_then(|r| strip_prefix_ci(r, name))
    };
    src.find_end(i + 1, end, name.to_ascii_lowercase(), after_end)
}

struct Marker {
    indent: usize,
    /// Length of indentation and marker.
    len: usize,
    ordered: bool,
    style: ListNumberStyle,
    delim: ListNumberDelim,
}

fn ends_marker(rest: &str) -> bool {
    rest.is_empty() || indent(rest) > 0
}

fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or("")
}

/// `term :: text` in the first line of an item.
fn definition_term(line: &str) -> Option<(&str, &str)> {
    let at = line.match_indices("::").map(|m| m.0).find(|&n| {
        line[..n].ends_with(' ')
            && !is_blank(&line[..n])
            && (line.len() == n + 2 || line[n + 2..].starts_with(' '))
    })?;
    Some((&line[..at], &line[at + 2..]))
}

/// `[@5]` or `[@c]` at the start of an item.
fn counter(text: &str) -> Option<(i64, &str)> {
    let (value, rest) = text.trim_start().strip_prefix("[@")?.split_once(']')?;
    let n = match value.as_bytes() {
        [c] if c.is_ascii_alphabetic() => (c.to_ascii_lowercase() - b'a') as i64 + 1,
        _ if value.bytes().all(|b| b.is_ascii_digit()) => value.parse().ok()?,
        _ => return None,
    };
    Some((n, rest))
}

/// Decides between paragraphs and plain text for the text of list items.
fn compact(items: &mut [Vec<Block>]) {
    let paras = items
        .iter()
        .flatten()
        .filter(|b| matches!(b, Block::Para(_)))
        .count();
    match items.last_mut().and_then(|i| i.last_mut()) {
        Some(last @ Block::Para(_)) if paras == 1 => make_plain(last),
        _ if paras > 0 => {
            for b in items.iter_mut().flatten() {
                if let Block::Plain(i) = b {
                    *b = Block::Para(std::mem::take(i));
                }
            }
        }
        _ => {}
    }
}

fn make_plain(b: &mut Block) {
    if let Block::Para(i) = b {
        *b = Block::Plain(std::mem::take(i));
    }
}

pub(super) fn is_comment(start: &str) -> bool {
    start
        .strip_prefix('#')
        .is_some_and(|r| r.is_empty() || r.starts_with([' ', '\t']))
}

fn is_rule(start: &str) -> bool {
    let line = start.trim_end();
    line.len() >= 5 && line.bytes().all(|b| b == b'-')
}

fn is_example(start: &str) -> bool {
    start
        .strip_prefix(':')
        .is_some_and(|r| r.is_empty() || r.starts_with([' ', '\t']))
}

/// The name in a line that contains only `:name:`.
fn drawer_name(start: &str) -> Option<&str> {
    let name = start.trim_end().strip_prefix(':')?.strip_suffix(':')?;
    let valid = !name.is_empty() && name.chars().all(|c| is_alnum(c) || matches!(c, '-' | '_'));
    valid.then_some(name)
}

/// Consecutive lines starting with `: `.
fn example_lines(src: &Source, i: usize, end: usize) -> Parsed {
    let lines = src.lines[i..end]
        .iter()
        .map(|l| l.trim_start())
        .take_while(|l| is_example(l));
    let mut n = 0;
    let mut code = String::new();
    for line in lines {
        n += 1;
        code.push_str(line[1..].strip_prefix(' ').unwrap_or(&line[1..]));
        code.push('\n');
    }
    (n > 0).then(|| (vec![Block::CodeBlock(Attr::empty(), code)], i + n))
}

pub(super) fn raw_line(line: &str) -> Block {
    Block::RawBlock("org".into(), line.trim_start().into())
}

/// Lines of a literal block without their common indentation and the commas
/// that protect lines looking like markup.
fn literal_text(lines: &[&str], keep_indent: bool) -> String {
    let n = match keep_indent {
        true => 0,
        false => lines
            .iter()
            .filter(|l| !is_blank(l))
            .map(|l| indent(l))
            .min()
            .unwrap_or(0),
    };
    let mut out = String::new();
    for line in lines.iter() {
        if !is_blank(line) {
            let line = &line[n..];
            let (spaces, text) = line.split_at(indent(line));
            let marked = text.trim_start_matches(',');
            let protected = marked.starts_with('*') || marked.starts_with("#+");
            out.push_str(spaces);
            out.push_str(match text.strip_prefix(',') {
                Some(unprotected) if protected => unprotected,
                _ => text,
            });
        }
        out.push('\n');
    }
    out
}

/// `:key value` pairs, where a value extends to the next key.
pub(super) fn html_attributes(s: &str) -> Vec<(String, String)> {
    key_values(s).unwrap_or_default()
}

fn key_len(s: &str) -> usize {
    s.find(|c| !(is_alnum(c) || matches!(c, '-' | '_')))
        .unwrap_or(s.len())
}

/// Splits `:key value :key value`. `None` if the text has another form.
pub(super) fn key_values(s: &str) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        rest = rest.strip_prefix(':')?;
        let n = key_len(rest);
        if n == 0 {
            return None;
        }
        let key = &rest[..n];
        let after = &rest[n..];
        // The value ends before whitespace followed by another key.
        let starts_key = |at: usize| {
            after[at..].starts_with(':')
                && key_len(&after[at + 1..]) > 0
                && after[..at].ends_with([' ', '\t'])
        };
        let end = after
            .char_indices()
            .map(|c| c.0)
            .find(|&at| starts_key(at))
            .unwrap_or(after.len());
        out.push((key.to_string(), after[..end].trim().to_string()));
        rest = &after[end..];
    }
    Some(out)
}

/// Parameters of a special block as attributes, or all of them as one.
fn parameters(s: &str) -> Vec<(String, String)> {
    let colon_form = || {
        let mut out = key_values(s)?;
        for (_, value) in &mut out {
            if value.is_empty() || value.starts_with(':') {
                return None;
            }
            if let Some(quoted) = value.strip_prefix('"') {
                *value = quoted
                    .strip_suffix('"')
                    .filter(|v| !v.contains('"'))?
                    .to_string();
            }
        }
        Some(out)
    };
    let equals_form = || {
        s.split_whitespace()
            .map(|word| {
                let (key, value) = word.split_once('=')?;
                let valid = !key.is_empty() && key_len(key) == key.len() && !value.is_empty();
                (valid && !value.contains(['"', '='])).then(|| (key.to_string(), value.to_string()))
            })
            .collect::<Option<Vec<_>>>()
    };
    if s.is_empty() {
        return Vec::new();
    }
    colon_form()
        .or_else(equals_form)
        .unwrap_or_else(|| vec![("parameters".into(), s.into())])
}

/// `-n 10 +n -i -l "format"`
struct Switches<'t> {
    /// First number, if lines are numbered, and whether numbering continues.
    numbers: Option<(&'t str, bool)>,
    keep_indent: bool,
    rest: &'t str,
}

impl Switches<'_> {
    fn apply(&self, attr: &mut Attr) {
        if let Some((start, continued)) = self.numbers {
            attr.1.push("numberLines".into());
            if continued {
                attr.1.push("continuedSourceBlock".into());
            }
            attr.2.push(("startFrom".into(), start.into()));
        }
    }
}

/// Reads switches separated by whitespace. `-n` takes the space after it.
fn parse_switches(s: &str) -> Option<Switches<'_>> {
    let mut out = Switches {
        numbers: None,
        keep_indent: false,
        rest: s,
    };
    let mut rest = s;
    loop {
        if let Some(r) = rest.strip_prefix("-n").or_else(|| rest.strip_prefix("+n")) {
            let r = r.trim_start_matches([' ', '\t']);
            let digits = r.bytes().take_while(u8::is_ascii_digit).count();
            out.numbers = Some((&r[..digits], rest.starts_with('+')));
            rest = &r[digits..];
        } else if let Some(r) = rest.strip_prefix("-i") {
            out.keep_indent = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("-l") {
            let quoted = r.trim_start_matches([' ', '\t']).strip_prefix('"')?;
            rest = quoted.split_once('"')?.1;
        } else {
            break;
        }
        out.rest = rest;
        let next = rest.trim_start_matches([' ', '\t']);
        if next.len() == rest.len() || !(next.starts_with('-') || next.starts_with("+n")) {
            break;
        }
        rest = next;
    }
    Some(out)
}

/// Language, switches and arguments of a source block.
#[derive(Default)]
struct SourceHeader {
    attr: Attr,
    keep_indent: bool,
}

impl SourceHeader {
    fn parse(s: &str) -> Option<SourceHeader> {
        let s = s.trim_start();
        let n = s.find(char::is_whitespace).unwrap_or(s.len());
        let language = &s[..n];
        if n == 0
            || !language
                .chars()
                .all(|c| is_alnum(c) || matches!(c, '-' | '_'))
        {
            return None;
        }
        let switches = parse_switches(s[n..].trim_start())?;
        let mut attr = Attr::empty();
        source_language(language, &mut attr);
        switches.apply(&mut attr);
        attr.2.extend(source_arguments(switches.rest)?);
        Some(SourceHeader {
            attr,
            keep_indent: switches.keep_indent,
        })
    }
}

/// Header arguments. Those without a value count as `yes`.
pub(super) fn source_arguments(s: &str) -> Option<Vec<(String, String)>> {
    let mut args = key_values(s)?;
    for (_, value) in &mut args {
        if value.is_empty() {
            *value = "yes".into();
        } else if let Some(quoted) = value.strip_prefix('"') {
            let (inner, after) = quoted.split_once('"')?;
            if !after.is_empty() {
                return None;
            }
            *value = inner.to_string();
        }
    }
    Some(args)
}

/// Adds the class for a language, and its Org name if that differs.
pub(super) fn source_language(language: &str, attr: &mut Attr) {
    if let Some(kernel) = language.strip_prefix("jupyter-") {
        attr.1.extend([kernel.to_string(), "code".into()]);
        return;
    }
    let class = match language {
        "C" => "c",
        "C++" => "cpp",
        "emacs-lisp" | "lisp" => "commonlisp",
        "js" => "javascript",
        "R" => "r",
        "sh" => "bash",
        "sqlite" => "sql",
        _ => return attr.1.push(language.into()),
    };
    attr.1.push(class.into());
    attr.2.push(("org-language".into(), language.into()));
}
