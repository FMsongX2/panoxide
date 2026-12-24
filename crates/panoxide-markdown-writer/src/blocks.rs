//! Block elements.

use crate::attributes::{div_start_tag, markdown_attributes, markua_attributes};
use crate::inlines::{has_line_break, is_html, is_tex};
use crate::writer::{Note, Variant, Writer};
use panoxide_core::ast::{Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle};
use panoxide_core::ext::*;
use panoxide_core::Result;
use panoxide_layout::{blankline, blanklines, cr, hang, literal, nest, nowrap, prefixed, vcat, vsep, Doc};
use panoxide_writer::list_markers;
use std::borrow::Cow;

type Definition = (Vec<Inline>, Vec<Vec<Block>>);

impl Writer<'_> {
    pub fn blocks(&mut self, blocks: &[Block]) -> Result<Doc> {
        let mut out = Doc::Empty;
        for i in 0..blocks.len() {
            out += self.block_at(blocks, i)?;
            out += self.separator(blocks, i);
        }
        Ok(out)
    }

    /// What keeps the block at index `i` apart from the next one if both would be read as one.
    pub fn separator(&self, blocks: &[Block], i: usize) -> Doc {
        match blocks.get(i + 1) {
            Some(next) if self.merges(&blocks[i], next) => {
                let separator = if self.raw_html() { "<!-- -->" } else { "&nbsp;" };
                blankline() + literal(separator) + blankline()
            }
            _ => Doc::Empty,
        }
    }

    /// The block at index `i` with the space after it.
    pub fn block_at(&mut self, blocks: &[Block], i: usize) -> Result<Doc> {
        let (b, next) = (&blocks[i], blocks.get(i + 1));
        let divs = self.divs;
        let doc = self.block(b)?;
        if !matches!(b, Block::Div(..)) {
            // Only divs directly inside of each other need longer fences.
            self.divs = divs;
        }
        Ok(match (b, next) {
            (Block::Plain(_), Some(Block::Div(..))) if !self.plain() => doc + blankline(),
            (Block::Plain(_), _) if self.in_list => doc + cr(),
            (Block::Plain(_), Some(Block::RawBlock(..))) => doc + cr(),
            (Block::Plain(_), _) => doc + blankline(),
            (Block::RawBlock(format, text), next) => match self.raw_text(format) {
                Raw::Fenced | Raw::Dropped => doc,
                _ if self.variant == Variant::Commonmark => doc + blankline(),
                // The text already ends with an empty line.
                _ if text.ends_with('\n') => doc,
                _ if matches!(next, None | Some(Block::RawBlock(..) | Block::Plain(_))) => doc,
                _ => doc + blankline(),
            },
            _ => doc,
        })
    }

    /// Whether two adjacent blocks would be read as one list.
    fn merges(&self, b: &Block, next: &Block) -> bool {
        if matches!(self.variant, Variant::Plain | Variant::Markua) {
            return false;
        }
        match (b, next) {
            (Block::BulletList(_), Block::BulletList(_))
            | (Block::OrderedList(..), Block::OrderedList(..))
            | (Block::DefinitionList(_), Block::DefinitionList(_)) => true,
            (Block::BulletList(_) | Block::OrderedList(..) | Block::DefinitionList(_), Block::CodeBlock(attr, _)) => {
                self.fence(attr).is_none()
            }
            _ => false,
        }
    }

    pub fn block(&mut self, b: &Block) -> Result<Doc> {
        Ok(match b {
            Block::Plain(v) => self.paragraph(v)?,
            Block::Para(v) => self.paragraph(v)? + blankline(),
            Block::LineBlock(lines) => self.line_block(lines)?,
            Block::CodeBlock(attr, code) => self.code_block(attr, code),
            Block::RawBlock(format, text) => self.raw_block(format, text),
            Block::BlockQuote(bs) => {
                let prefix = if self.plain() { "  " } else { "> " };
                with_prefix(prefix, self.blocks(bs)?.chomp()) + blankline()
            }
            Block::OrderedList(attributes, items) => self.ordered_list(attributes, items)?,
            Block::BulletList(items) => {
                let marker = if self.variant == Variant::Markua { "*" } else { "-" };
                let width = if self.has(FOUR_SPACE_RULE) { self.opts.tab_stop } else { 2 };
                self.list(items.iter().map(|i| (marker.into(), width, i.as_slice())), is_tight(items))?
            }
            Block::DefinitionList(items) => self.definition_list(items)?,
            Block::Header(level, attr, title) => self.heading(*level, attr, title)?,
            Block::HorizontalRule => {
                let rule = if self.variant == Variant::Markua { "* * *".into() } else { "-".repeat(self.opts.columns) };
                blankline() + literal(&rule) + blankline()
            }
            Block::Table(..) => self.table(b)?,
            Block::Figure(attr, caption, bs) => self.figure(attr, caption, bs)?,
            Block::Div(attr, bs) => self.div(attr, bs)?,
        })
    }

    fn heading(&mut self, level: i64, attr: &Attr, title: &[Inline]) -> Result<Doc> {
        let gutenberg = self.plain() && self.has(GUTENBERG);
        let before = std::mem::replace(&mut self.in_heading, true);
        let contents = if gutenberg && level == 1 { self.uppercase(title) } else { self.inlines(title) };
        self.in_heading = before;
        let contents = nowrap(contents?);
        let generated = self.generated_identifier(title);
        // Only underlined headings can have several lines.
        let several_lines = self.variant == Variant::Commonmark && has_line_break(title);
        let setext = (self.opts.setext_headers || several_lines) && !self.plain() && matches!(level, 1 | 2);
        if self.has(LITERATE_HASKELL) && !self.plain() && !setext {
            let hint = if level <= 2 { " Consider using --markdown-headings=setext." } else { "" };
            self.env.warn(format!(
                "Rendering heading '{}' as a paragraph.\n  ATX headings cannot be used in literate Haskell, because '#' is not\n  allowed in column 1.{hint}",
                contents.render(None)
            ));
            return Ok(contents + blankline());
        }
        if self.plain() {
            return Ok(match level {
                1 if gutenberg => blanklines(3) + contents + blanklines(2),
                2 if gutenberg => blanklines(2) + contents + blankline(),
                _ => contents + blankline(),
            });
        }
        let attributes =
            if attr.is_empty() || (attr.1.is_empty() && attr.2.is_empty() && generated.as_ref() == Some(&attr.0)) {
                String::new()
            } else if self.has(HEADER_ATTRIBUTES) || self.has(ATTRIBUTES) {
                format!(" {}", markdown_attributes(&self.opts.identifier_prefix, attr))
            } else if self.has(MMD_HEADER_IDENTIFIERS) {
                format!(" [{}]", attr.0)
            } else {
                String::new()
            };
        let markua = if self.variant == Variant::Markua {
            markua_attributes(&self.opts.identifier_prefix, attr, Vec::new())
        } else {
            Doc::Empty
        };
        Ok(if setext {
            let line = if level == 1 { "=" } else { "-" }.repeat(contents.offset());
            contents + literal(&attributes) + markua + cr() + literal(&line) + blankline()
        } else {
            let hashes = "#".repeat(usize::try_from(level).unwrap_or(0));
            let start = if self.variant == Variant::Markua { markua + cr() } else { Doc::Empty };
            start + literal(&format!("{hashes} ")) + contents + literal(&attributes) + blankline()
        })
    }

    fn line_block(&mut self, lines: &[Vec<Inline>]) -> Result<Doc> {
        if self.has(LINE_BLOCKS) && !self.plain() {
            let mut out = Doc::Empty;
            for line in lines {
                let contents = self.inlines(line)?;
                out += hang(2, literal("| "), contents) + cr();
            }
            return Ok(out + blankline());
        }
        let mut out = Doc::Empty;
        for (i, line) in lines.iter().enumerate() {
            if self.plain() {
                out += if line.is_empty() { blankline() } else { self.paragraph(line)? + cr() };
                continue;
            }
            if i > 0 {
                out += self.inline(&Inline::LineBreak)?;
            }
            out += self.paragraph(line)?;
        }
        Ok(out + blankline())
    }

    /// The fence and info string of a code block, or `None` for an indented one.
    fn fence(&self, attr: &Attr) -> Option<(char, String)> {
        if self.plain() {
            return None;
        }
        let backticks = self.has(BACKTICK_CODE_BLOCKS) || self.variant != Variant::Markdown;
        if self.variant != Variant::Markua && (attr.is_empty() || !(backticks || self.has(FENCED_CODE_BLOCKS))) {
            return None;
        }
        let Attr(id, classes, kvs) = attr;
        let info = if self.variant == Variant::Markua {
            String::new()
        } else if self.has(FENCED_CODE_ATTRIBUTES) || self.has(ATTRIBUTES) {
            match classes.as_slice() {
                [class] if id.is_empty() && kvs.is_empty() => format!(" {class}"),
                _ => format!(" {}", markdown_attributes(&self.opts.identifier_prefix, attr)),
            }
        } else {
            classes.iter().find_map(|c| language(c)).map_or(String::new(), |c| format!(" {c}"))
        };
        Some((if backticks { '`' } else { '~' }, info))
    }

    fn code_block(&mut self, attr: &Attr, code: &str) -> Doc {
        let literate = |class| attr.1.iter().any(|c| c == class);
        if self.has(LITERATE_HASKELL) && !self.plain() && literate("haskell") && literate("literate") {
            return with_prefix("> ", literal(code)) + blankline();
        }
        let Some((mark, info)) = self.fence(attr) else {
            let indent = " ".repeat(self.opts.tab_stop);
            let mut out = Doc::Empty;
            for (i, line) in code.split('\n').enumerate() {
                if i > 0 {
                    out += Doc::NewLine;
                }
                if !line.is_empty() {
                    out += literal(&format!("{indent}{line}"));
                }
            }
            return out + blankline();
        };
        let run = code.lines().map(str::trim).filter(|l| l.chars().all(|c| c == mark)).map(str::len).max().unwrap_or(0);
        let fence = String::from(mark).repeat(run.max(2) + 1);
        let start = if self.variant == Variant::Markua {
            blankline() + markua_attributes(&self.opts.identifier_prefix, attr, Vec::new()) + cr()
        } else {
            Doc::Empty
        };
        start + literal(&format!("{fence}{info}")) + cr() + literal(code) + cr() + literal(&fence) + blankline()
    }

    fn raw_text(&self, format: &str) -> Raw {
        if self.is_own_format(format) {
            Raw::Literal
        } else if is_html(format) && self.raw_html() {
            Raw::Html
        } else if is_tex(format) && self.has(RAW_TEX) && !self.plain() {
            Raw::Literal
        } else if self.has(RAW_ATTRIBUTE) {
            Raw::Fenced
        } else {
            Raw::Dropped
        }
    }

    fn raw_block(&mut self, format: &str, text: &str) -> Doc {
        match self.raw_text(format) {
            Raw::Literal => literal(text) + literal("\n"),
            Raw::Html if self.variant == Variant::Commonmark => literal(&without_blank_lines(text)) + literal("\n"),
            Raw::Html if self.has(MARKDOWN_ATTRIBUTE) => literal(&with_markdown_attribute(text)) + literal("\n"),
            Raw::Html => literal(text) + literal("\n"),
            Raw::Fenced => literal(&format!("```{{={format}}}\n{text}")) + cr() + "```\n",
            Raw::Dropped => Doc::Empty,
        }
    }

    /// A block of HTML; blank lines would end it in CommonMark.
    pub fn html_block(&mut self, blocks: Vec<Block>) -> Result<Doc> {
        let html = self.html(blocks)?;
        Ok(literal(&without_blank_lines(&html)) + blankline())
    }

    fn list<'b>(&mut self, items: impl Iterator<Item = (String, usize, &'b [Block])>, tight: bool) -> Result<Doc> {
        let before = std::mem::replace(&mut self.in_list, true);
        let docs: Result<Vec<_>> = items
            .map(|(marker, width, item)| {
                let task = self.has(TASK_LISTS) && matches!(item.first(), Some(Block::Plain(_) | Block::Para(_)));
                self.item(marker, width, &mut |w| {
                    w.task = task;
                    w.blocks(item)
                })
            })
            .collect();
        self.in_list = before;
        let docs = docs?;
        if docs.is_empty() {
            return Ok(Doc::Empty);
        }
        Ok(if tight { vcat(docs) } else { vsep(docs) } + blankline())
    }

    /// A list item, its marker padded to `width` with at least one space.
    fn item(
        &mut self,
        mut marker: String,
        width: usize,
        contents: &mut dyn FnMut(&mut Self) -> Result<Doc>,
    ) -> Result<Doc> {
        let len = marker.chars().count();
        marker.extend(std::iter::repeat_n(' ', width.saturating_sub(len).max(1)));
        let contents = contents(self)?.chomp();
        Ok(hang(marker.chars().count(), literal(&marker), contents))
    }

    fn ordered_list(&mut self, attributes: &ListAttributes, items: &[Vec<Block>]) -> Result<Doc> {
        let ListAttributes(start, style, delim) = *attributes;
        let markdown = self.variant == Variant::Markdown || self.plain();
        let start = if markdown && !self.has(STARTNUM) { 1 } else { start };
        let fancy = self.has(FANCY_LISTS) || self.variant == Variant::Markua;
        let style = if fancy { style } else { ListNumberStyle::Decimal };
        let delim = match delim {
            ListNumberDelim::TwoParens | ListNumberDelim::OneParen
                if self.variant == Variant::Markua || !fancy && !markdown =>
            {
                ListNumberDelim::OneParen
            }
            _ if !fancy => ListNumberDelim::Period,
            delim => delim,
        };
        let markers = list_markers(&ListAttributes(start, style, delim));
        let width = if self.variant == Variant::Markua { 0 } else { self.opts.tab_stop };
        let items_with_markers = markers.zip(items).map(|(marker, item)| {
            // More than one space before a code block would become part of the code.
            let width = if matches!(item.first(), Some(Block::CodeBlock(..))) { 0 } else { width };
            (marker, width, item.as_slice())
        });
        self.list(items_with_markers, is_tight(items))
    }

    fn definition_list(&mut self, items: &[Definition]) -> Result<Doc> {
        let before = std::mem::replace(&mut self.in_list, true);
        let docs: Result<Vec<_>> = items.iter().map(|(term, definitions)| self.definition(term, definitions)).collect();
        self.in_list = before;
        let start = if self.native_definitions() { blankline() } else { Doc::Empty };
        Ok(start + docs?.into_iter().sum::<Doc>())
    }

    fn native_definitions(&self) -> bool {
        self.has(DEFINITION_LISTS) || matches!(self.variant, Variant::Plain | Variant::Markua)
    }

    fn definition(&mut self, term: &[Inline], definitions: &[Vec<Block>]) -> Result<Doc> {
        let mut out = nowrap(self.paragraph(term)?);
        if !self.native_definitions() {
            out += literal("  ") + cr();
            for d in definitions {
                for b in d {
                    out += self.blocks(std::slice::from_ref(b))? + blankline();
                }
            }
            return Ok(out + blankline());
        }
        let tight = matches!(definitions.first().and_then(|d| d.first()), Some(Block::Plain(_)));
        let (marker, width) = match self.variant {
            Variant::Plain => ("", 2),
            _ if self.has(FOUR_SPACE_RULE) => (":", self.opts.tab_stop),
            _ => (":", 2),
        };
        for d in definitions {
            out += if tight { cr() } else { blankline() };
            // Every block is written as if it were the only one.
            out += self
                .item(marker.into(), width, &mut |w| d.iter().map(|b| w.blocks(std::slice::from_ref(b))).collect())?;
        }
        Ok(out + blankline())
    }

    pub fn div(&mut self, attr: &Attr, bs: &[Block]) -> Result<Doc> {
        let is_source = |classes: &[String]| classes.iter().any(|c| c == "sourceCode");
        if let [Block::CodeBlock(inner, code)] = bs {
            // The wrapper that the HTML writer puts around highlighted code.
            if is_source(&attr.1) && is_source(&inner.1) {
                return Ok(self.code_block(inner, code));
            }
        }
        if let (true, Some((kind, bs))) = (self.has(ALERTS), as_alert(attr, bs)) {
            let contents = literal(&format!("[!{kind}]")) + cr() + self.blocks(bs)?;
            // The alert and its title are divs, too.
            self.divs += 2;
            return Ok(with_prefix("> ", contents.chomp()) + blankline());
        }
        let divs = self.divs;
        let contents = self.blocks(bs)?;
        let fenced = self.has(FENCED_DIVS) && !matches!(self.variant, Variant::Plain | Variant::Markua);
        let native = self.has(NATIVE_DIVS)
            || self.has(MARKDOWN_IN_HTML_BLOCKS)
            || (self.raw_html() && (self.variant == Variant::Commonmark || self.has(MARKDOWN_ATTRIBUTE)));
        if fenced {
            let colons = ":".repeat(3 + self.divs - divs);
            self.divs += 1;
            let attributes = match attr.1.as_slice() {
                [class] if attr.0.is_empty() && attr.2.is_empty() && self.variant == Variant::Markdown => class.clone(),
                _ => markdown_attributes(&self.opts.identifier_prefix, attr),
            };
            Ok(literal(&format!("{colons} {attributes}"))
                + cr()
                + contents.chomp()
                + cr()
                + literal(&colons)
                + blankline())
        } else if native {
            let markdown = self.variant == Variant::Markdown && self.has(MARKDOWN_ATTRIBUTE);
            let open = div_start_tag(attr, markdown);
            Ok(open + blankline() + contents + blankline() + literal("</div>") + blankline())
        } else {
            Ok(contents + blankline())
        }
    }

    /// The text of a note, with its marker.
    pub fn note(&mut self, n: usize, note: &Note) -> Result<Doc> {
        let blocks = &note.blocks;
        let before = (self.in_list, self.uppercase, self.in_heading);
        (self.in_list, self.uppercase, self.in_heading) = (false, note.uppercase, note.in_heading);
        let contents = self.body(blocks);
        (self.in_list, self.uppercase, self.in_heading) = before;
        let contents = contents?.chomp();
        let mut marker = self.note_marker(n);
        let pad = " ".repeat(self.opts.tab_stop.saturating_sub(marker.len() + 1).max(1));
        let starts_with_text = matches!(blocks.first(), Some(Block::Plain(_) | Block::Para(_)));
        if !(self.has(FOOTNOTES) || self.variant == Variant::Markua) {
            let separator = if starts_with_text { literal(&pad) } else { cr() };
            return Ok(literal(&marker) + separator + contents);
        }
        marker.push(':');
        let (indent, separator) = (self.opts.tab_stop, if starts_with_text { literal(&pad) } else { cr() });
        Ok(literal(&marker) + separator + nest(indent, contents))
    }
}

/// Puts a prefix before every line, also when the first line does not start
/// at the left margin (as at the start of a list item).
fn with_prefix(prefix: &str, contents: Doc) -> Doc {
    literal(prefix) + prefixed(prefix, contents)
}

enum Raw {
    Literal,
    Html,
    Fenced,
    Dropped,
}

/// The language name given by a class of a code block.
fn language(class: &str) -> Option<&str> {
    class.strip_prefix("language-").or_else(|| panoxide_highlight::is_language(class).then_some(class))
}

/// Kind and contents of an alert such as `> [!NOTE]`.
fn as_alert<'b>(Attr(_, classes, _): &Attr, bs: &'b [Block]) -> Option<(&'static str, &'b [Block])> {
    let kind = match classes.first()?.as_str() {
        "note" => "NOTE",
        "tip" => "TIP",
        "important" => "IMPORTANT",
        "warning" => "WARNING",
        "caution" => "CAUTION",
        _ => return None,
    };
    match bs.split_first() {
        Some((Block::Div(Attr(_, title, _), _), rest)) if title.iter().any(|c| c == "title") => Some((kind, rest)),
        _ => None,
    }
}

/// Whether a list needs no blank lines between its items: every item starts
/// with a `Plain` or is nothing but another such list.
fn is_tight(items: &[Vec<Block>]) -> bool {
    items.iter().all(|i| match i.as_slice() {
        [] | [Block::Plain(_), ..] => true,
        [Block::BulletList(items) | Block::OrderedList(_, items)] => is_tight(items),
        _ => false,
    })
}

/// Fills blank lines, which would end a block of HTML.
fn without_blank_lines(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find('\n') {
        out.push_str(&rest[..=i]);
        rest = &rest[i + 1..];
        let blank = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        if rest[blank..].starts_with('\n') {
            out.push_str(&rest[..blank]);
            out.push_str("&#10;");
            rest = &rest[blank + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// Adds `markdown="1"` to the last tag if it is a start tag, so that what
/// follows is read as markdown.
fn with_markdown_attribute(html: &str) -> Cow<'_, str> {
    let mut last = None;
    let mut at = 0;
    while let Some(i) = html[at..].find('<') {
        let start = at + i;
        let rest = &html[start + 1..];
        at = start + 1;
        if let Some(comment) = rest.strip_prefix("!--") {
            at = comment.find("-->").map_or(html.len(), |end| start + 4 + end);
        } else if rest.starts_with('/') {
            last = None;
        } else if let Some(tag) = start_tag(rest) {
            at += tag.len;
            last = (!tag.closed).then_some((start + 1, tag));
        }
    }
    match last {
        Some((start, tag)) if !tag.attributes.iter().any(|(k, _)| *k == "markdown") => {
            let mut out = format!("{}{} markdown=\"1\"", &html[..start], tag.name);
            for (key, value) in tag.attributes {
                out.push(' ');
                out.push_str(key);
                if let Some(value) = value {
                    let value = value.replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
                    out.push_str(&format!("=\"{value}\""));
                }
            }
            out.push('>');
            out.push_str(&html[start + tag.len..]);
            out.into()
        }
        _ => html.into(),
    }
}

struct StartTag<'t> {
    name: &'t str,
    attributes: Vec<(&'t str, Option<&'t str>)>,
    /// Whether it ends with `/>`.
    closed: bool,
    len: usize,
}

/// Parses a start tag after its `<`.
fn start_tag(s: &str) -> Option<StartTag<'_>> {
    if !s.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let delimiter = |c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>' | '=');
    let (name, mut rest) = s.split_at(s.find(delimiter)?);
    let mut attributes = Vec::new();
    loop {
        rest = rest.trim_ascii_start();
        let closed = rest.starts_with("/>");
        if closed || rest.starts_with('>') {
            let len = s.len() - rest.len() + if closed { 2 } else { 1 };
            return Some(StartTag { name, attributes, closed, len });
        }
        let end = rest.find(delimiter)?;
        if end == 0 {
            // A stray slash or equals sign.
            rest = &rest[1..];
            continue;
        }
        let key = &rest[..end];
        rest = rest[end..].trim_ascii_start();
        let value = match rest.strip_prefix('=').map(str::trim_ascii_start) {
            None => None,
            Some(r) => {
                let (value, after) = match r.chars().next()? {
                    quote @ ('"' | '\'') => r[1..].split_once(quote)?,
                    _ => r.split_at(r.find(|c: char| c.is_ascii_whitespace() || c == '>')?),
                };
                rest = after;
                Some(value)
            }
        };
        attributes.push((key, value));
    }
}
