//! Block structure other than lists and tables.

use crate::attr::{parse_attributes, parse_raw_attribute};
use crate::html::{Kind, Tag};
use crate::parser::OpenElement;
use crate::parser::{blank_at, dedent, indent, is_blank, line_at, push_str, Context, Parser};
use crate::state::{normalize_label, LinkRef, MAX_DEPTH};
use panoxide_core::ast::*;
use panoxide_core::builder::trim_inlines;
use panoxide_core::ext::*;
use panoxide_core::uri::escape_uri;
use panoxide_core::util::{heading_identifier, is_alnum, is_alpha};

type Blocks = Vec<Block>;

/// Fence character, length and info string of an opening code fence.
struct Fence<'a> {
    c: u8,
    len: usize,
    indent: usize,
    info: &'a str,
}

impl<'s> Parser<'s, '_, '_> {
    /// Parses a separate piece of text as blocks; `line` is the line of the
    /// document where it starts.
    pub fn sub_blocks(&mut self, text: &str, ctx: Context, line: usize) -> Blocks {
        if self.st.depth >= MAX_DEPTH {
            let mut out = Vec::new();
            push_str(&mut out, text.trim());
            return vec![Block::Plain(out)];
        }
        self.st.depth += 10;
        let mut p = Parser::new(text, self.st, ctx);
        p.base_line = line;
        let blocks = p.blocks();
        self.st.depth -= 10;
        blocks
    }

    /// Parses blocks until the end of the text or of the enclosing container.
    pub fn blocks(&mut self) -> Blocks {
        let mut out = Vec::new();
        loop {
            self.skip_blank_lines();
            if self.at_end() || self.container_ends() {
                return out;
            }
            let start = self.pos;
            self.skip_html_indent();
            self.block(&mut out);
            if self.pos == start {
                // Nothing recognizes this text; keep it literally.
                let line = self.line();
                let mut v = Vec::new();
                push_str(&mut v, line.trim());
                out.push(Block::Para(v));
                self.next_line();
            }
        }
    }

    /// Skips the indentation that the content of the current HTML element has.
    fn skip_html_indent(&mut self) {
        let Some(&OpenElement { width, .. }) = self.ctx.html.last() else { return };
        if width > 0 && self.at_line_start() {
            let lead = self.rest().len() - self.rest().trim_start_matches(' ').len();
            self.pos += lead.min(width);
        }
    }

    /// Whether the innermost container is closed here.
    fn container_ends(&self) -> bool {
        (self.ctx.fence && self.ctx.html.is_empty() && !self.no_line() && self.div_fence_closes(self.pos))
            || (self.div_tag_closes(self.pos) && indent(self.line(), self.tab()).0 < self.tab())
    }

    /// Whether the end tag of an open native div is at `pos`.
    fn div_tag_closes(&self, pos: usize) -> bool {
        let markup = self.has(MARKDOWN_IN_HTML_BLOCKS) || self.has(MARKDOWN_ATTRIBUTE);
        let raw = self.has(RAW_HTML) && markup || self.src[pos..].starts_with('<');
        raw && self.has(NATIVE_DIVS)
            && self.ctx.html.last().is_some_and(|e| e.name == "div")
            && self.open_tag_closes(pos).is_some()
    }

    /// Whether the line at `pos` starts with the end tag of the innermost element.
    pub fn end_tag_line(&self, pos: usize) -> bool {
        self.src[pos..].starts_with('<') && self.open_tag_closes(pos).is_some()
    }

    /// The end tag of the innermost open HTML element at `pos`, after spaces.
    pub fn open_tag_closes(&self, pos: usize) -> Option<Tag<'s>> {
        let name = self.innermost_tag()?;
        let rest = self.src[pos..].trim_start_matches([' ', '\t']);
        if !rest.starts_with("</") {
            return None;
        }
        crate::html::tag(rest).filter(|t| t.kind == Kind::Close && t.name == name)
    }

    fn at_line_start(&self) -> bool {
        self.pos == 0 || self.src.as_bytes()[self.pos - 1] == b'\n'
    }

    fn block(&mut self, out: &mut Blocks) {
        let line = self.line();
        let (col, lead) = indent(line, self.tab());
        let first = line.as_bytes().get(lead).copied().unwrap_or(0);
        if self.open_line(self.pos) {
            if first == b'>' && col < self.tab() {
                return out.extend(self.block_quote());
            }
            if first == b'<' && self.html_block(out) {
                return;
            }
            if first == b'\\' && lead == 0 {
                if let Some(b) = self.raw_tex_block() {
                    return out.push(b);
                }
            }
            return self.paragraph(out);
        }
        if first == b'-' && self.has(YAML_METADATA_BLOCK) && self.yaml_block() {
            return;
        }
        if matches!(first, b'`' | b'~') {
            if let Some(b) = self.attempt(|p| p.fenced_code()) {
                return out.push(b);
            }
        }
        if col < self.tab() && matches!(first, b'-' | b'+' | b'*') {
            if let Some(b) = self.bullet_list() {
                return out.push(b);
            }
        }
        if first == b':' && self.has(FENCED_DIVS) {
            if let Some(b) = self.fenced_div() {
                return out.push(b);
            }
        }
        if first == b'*' && lead == 0 && self.has(ABBREVIATIONS) && self.abbreviation() {
            return;
        }
        if let Some(b) = self.attempt(|p| p.setext_heading()) {
            return out.push(b);
        }
        if self.has(LITERATE_HASKELL) && self.at_line_start() && self.open_tag_closes(self.pos).is_none() {
            if let Some(b) = self.literate_code() {
                return out.push(b);
            }
        }
        if first == self.atx_mark() && lead == 0 {
            if let Some(b) = self.attempt(|p| p.atx_heading()) {
                return out.push(b);
            }
        }
        if col >= self.tab() {
            if self.table_under_indented_line() {
                if let Some(b) = self.table() {
                    return out.push(b);
                }
            }
            if let Some(b) = self.attempt(|p| p.indented_code().filter(|_| !(p.ctx.open_end && p.at_end()))) {
                return out.push(b);
            }
        }
        if first == b'<' && self.html_block(out) {
            return;
        }
        if let Some(b) = self.table() {
            return out.push(b);
        }
        if first == b'>' && col < self.tab() {
            return out.extend(self.block_quote());
        }
        if first == b'['
            && col < self.tab()
            && !(self.has(DEFINITION_LISTS) && self.definition_starts())
            && (self.note_definition() || self.reference_definition())
        {
            return;
        }
        if first == b'\\' && lead == 0 {
            if let Some(b) = self.raw_tex_block() {
                return out.push(b);
            }
        }
        if col < self.tab() {
            if let Some(b) = self.ordered_list() {
                return out.push(b);
            }
        }
        if first == b'|' && lead == 0 && self.has(LINE_BLOCKS) {
            if let Some(b) = self.pipe_table_or_line_block() {
                return out.push(b);
            }
        }
        if matches!(first, b'-' | b'*' | b'_') && col < self.tab() && is_rule(line) {
            self.next_line();
            return out.push(Block::HorizontalRule);
        }
        if let Some(b) = self.definition_list() {
            return out.push(b);
        }
        self.paragraph(out);
    }

    // ------------------------------------------------------------ paragraphs

    /// Whether the line at `pos` ends the paragraph before it.
    pub fn interrupts_paragraph(&mut self, pos: usize) -> bool {
        let line = line_at(self.src, pos);
        let (col, lead) = indent(line, self.tab());
        match line.as_bytes().get(lead).copied().unwrap_or(0) {
            b'>' if !self.has(BLANK_BEFORE_BLOCKQUOTE) && col < self.tab() => return true,
            c if c == self.atx_mark() && lead == 0 && !self.has(BLANK_BEFORE_HEADER) => return true,
            b'`' if lead == 0 && self.has(BACKTICK_CODE_BLOCKS) && self.code_block_at(pos) => return true,
            b':' if self.div_fence_interrupts(pos) => return true,
            b'<' if lead == 0 && self.open_tag_closes(pos).is_some() => return true,
            _ => {}
        }
        (self.ctx.in_list || self.has(LISTS_WITHOUT_PRECEDING_BLANKLINE)) && self.item_starts(pos)
    }

    fn paragraph(&mut self, out: &mut Blocks) {
        let start = self.pos;
        let mut inlines = self.inlines();
        trim_inlines(&mut inlines);
        if self.pos == start {
            return;
        }
        if self.has(IMPLICIT_FIGURES) && matches!(&inlines[..], [Inline::Image(_, alt, _)] if !alt.is_empty()) {
            self.skip_spaces();
            if self.byte(0) == b'\n' {
                self.pos += 1;
            }
            return out.extend(inlines.pop().map(figure));
        }
        let plain = self.paragraph_is_plain();
        self.skip_spaces();
        if self.byte(0) == b'\n' {
            self.pos += 1;
            // The end tag that ended the paragraph may be indented like code.
            if self.open_tag_closes(self.pos).is_some() {
                self.skip_spaces();
            }
        }
        if plain {
            if !inlines.is_empty() {
                out.push(Block::Plain(inlines));
            }
            return;
        }
        out.push(Block::Para(inlines));
    }

    /// A paragraph is "plain" when neither a blank line nor certain blocks follow.
    fn paragraph_is_plain(&mut self) -> bool {
        let line = self.line();
        if !is_blank(line) {
            return true;
        }
        let next = self.pos + line.len() + 1;
        if next > self.src.len() {
            return true;
        }
        let after = line_at(self.src, next.min(self.src.len()));
        if next >= self.src.len() {
            return true;
        }
        if is_blank(after) {
            return false;
        }
        let (col, lead) = indent(after, self.tab());
        let block = match after.as_bytes()[lead] {
            b'>' => !self.has(BLANK_BEFORE_BLOCKQUOTE) && col < self.tab(),
            c if c == self.atx_mark() => !self.has(BLANK_BEFORE_HEADER) && lead == 0 && self.atx_heading_at(next),
            b'`' => self.code_block_at(next),
            b':' => self.div_fence_interrupts(next),
            b'<' => {
                lead == 0
                    && self.has(NATIVE_DIVS)
                    && self.innermost_tag() == Some("div")
                    && self.open_tag_closes(next).is_some()
            }
            _ => false,
        };
        !block && (self.ctx.in_list || !self.has(LISTS_WITHOUT_PRECEDING_BLANKLINE))
    }

    fn atx_heading_at(&mut self, pos: usize) -> bool {
        let save = self.save();
        self.pos = pos;
        let level = self.atx_level(self.line()).unwrap_or(0);
        self.pos += level;
        self.skip_spaces();
        let found = level > 0 && self.heading_text(true).is_some();
        self.restore(save);
        found
    }

    // ------------------------------------------------------------ headings

    /// Character of ATX headings. In literate Haskell `#` at the start of a
    /// line is left to the C preprocessor.
    fn atx_mark(&self) -> u8 {
        if self.has(LITERATE_HASKELL) {
            b'='
        } else {
            b'#'
        }
    }

    fn atx_level(&self, line: &str) -> Option<usize> {
        let mark = self.atx_mark();
        let n = line.bytes().take_while(|c| *c == mark).count();
        let rest = &line[n..];
        let ok = if self.has(SPACE_IN_ATX_HEADER) {
            rest.is_empty() || rest.starts_with([' ', '\t'])
        } else {
            // `#.` and `#)` are list markers.
            !(self.has(FANCY_LISTS) && rest.starts_with(['.', ')']))
        };
        (n > 0 && ok).then_some(n)
    }

    /// End of the closing part of an ATX heading at `pos`: hashes and attributes.
    fn heading_end(&self, pos: usize, hashes: bool) -> Option<(usize, Attr)> {
        let b = self.src.as_bytes();
        let mark = self.atx_mark();
        let spaces = |mut i: usize| {
            while matches!(b.get(i), Some(b' ' | b'\t')) {
                i += 1;
            }
            i
        };
        let mut i = spaces(pos);
        if hashes {
            while b.get(i) == Some(&mark) {
                i += 1;
            }
            i = spaces(i);
        }
        let mut attr = Attr::empty();
        let mut label = None;
        if b.get(i) == Some(&b'{') && self.has(HEADER_ATTRIBUTES) {
            let (a, n) = parse_attributes(&self.src[i..])?;
            attr = a;
            i = spaces(i + n);
        } else if b.get(i) == Some(&b'[') && b.get(i + 1) != Some(&b'^') && self.has(MMD_HEADER_IDENTIFIERS) {
            let line = line_at(self.src, i);
            let mut depth = 0;
            let end = line.find(|c: char| {
                depth += i32::from(c == '[') - i32::from(c == ']');
                depth == 0
            })?;
            label = Some((i + 1, i + end));
            attr.0 = line[1..end].chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
            i = spaces(i + end + 1);
            if hashes {
                while b.get(i) == Some(&mark) {
                    i += 1;
                }
                i = spaces(i);
            }
        }
        if !matches!(b.get(i), None | Some(b'\n')) {
            return None;
        }
        self.heading_label.set(label);
        Some((i, attr))
    }

    /// Heading text up to its closing part; returns source text, inlines and attributes.
    fn heading_text(&mut self, hashes: bool) -> Option<(&'s str, Vec<Inline>, Attr)> {
        let start = self.pos;
        let mut inlines = Vec::new();
        let outer = std::mem::replace(&mut self.ctx.single_line, true);
        let found = loop {
            if let Some((end, attr)) = self.heading_end(self.pos, hashes) {
                break Some((end, attr));
            }
            if !self.inline(&mut inlines) {
                break None;
            }
        };
        self.ctx.single_line = outer;
        let (end, attr) = found?;
        let raw = &self.src[start..self.pos];
        self.pos = end;
        if self.byte(0) == b'\n' {
            self.pos += 1;
        }
        trim_inlines(&mut inlines);
        Some((raw, inlines, attr))
    }

    fn atx_heading(&mut self) -> Option<Block> {
        let level = self.atx_level(self.line())?;
        self.pos += level;
        self.skip_spaces();
        let (raw, inlines, attr) = self.heading_text(true)?;
        Some(self.heading(level, raw, inlines, attr))
    }

    fn setext_heading(&mut self) -> Option<Block> {
        let underline = self.pos + self.line().len() + 1;
        if underline >= self.src.len() || self.open_line(underline) {
            return None;
        }
        let level = setext_level(line_at(self.src, underline))?;
        self.skip_spaces();
        let (raw, inlines, attr) = self.heading_text(false)?;
        if self.pos != underline {
            return None;
        }
        self.next_line();
        Some(self.heading(level, raw, inlines, attr))
    }

    /// Literate Haskell: lines starting with `>`, or with `<` for code that is
    /// not part of the program, and `code` environments.
    fn literate_code(&mut self) -> Option<Block> {
        let mark = self.byte(0);
        let block = |classes: &[&str], text: String| {
            let attr = Attr(String::new(), classes.iter().map(|c| c.to_string()).collect(), vec![]);
            Some(Block::CodeBlock(attr, text))
        };
        if matches!(mark, b'>' | b'<') {
            let mut lines = Vec::new();
            let mut end = self.pos;
            while self.src.as_bytes().get(end) == Some(&mark) {
                let line = line_at(self.src, end);
                lines.push(&line[1..]);
                end = (end + line.len() + 1).min(self.src.len());
            }
            let spaced = lines.iter().all(|l| l.is_empty() || l.starts_with(' '));
            let tags = mark == b'<' && lines.iter().any(|l| l.starts_with(is_alpha));
            if end >= self.src.len() || !blank_at(self.src, end) || tags {
                return None;
            }
            self.pos = end;
            let text: Vec<&str> = lines.iter().map(|l| if spaced { l.get(1..).unwrap_or("") } else { l }).collect();
            let classes: &[&str] = if mark == b'>' { &["haskell", "literate"] } else { &["haskell"] };
            return block(classes, text.join("\n"));
        }
        let rest = self.rest().trim_start_matches(' ').strip_prefix("\\begin{code}")?;
        let start = self.src.len() - rest.len();
        let first = line_at(self.src, start);
        if !is_blank(first) {
            return None;
        }
        let start = (start + first.len() + 1).min(self.src.len());
        let mut end = start;
        while !self.src[end..].starts_with("\\end{code}") {
            end += line_at(self.src, end).len() + 1;
            if end >= self.src.len() {
                return None;
            }
        }
        let after = end + "\\end{code}".len();
        if !blank_at(self.src, after) {
            return None;
        }
        self.pos = after;
        self.next_line();
        block(&["haskell", "literate"], self.src[start..end].trim_end_matches('\n').to_string())
    }

    /// `*[HTML]: Hyper Text Markup Language` is recognized and dropped.
    fn abbreviation(&mut self) -> bool {
        let found = self.byte(1) == b'['
            && self.byte(2) != b'^'
            && self.bracket_end(self.pos + 1).is_some_and(|e| self.src.as_bytes().get(e + 1) == Some(&b':'));
        if found {
            self.next_line();
        }
        found
    }

    fn heading(&mut self, level: usize, raw: &str, inlines: Vec<Inline>, mut attr: Attr) -> Block {
        if attr.0.is_empty() {
            // Identifiers come from the text with unresolved references.
            let known = self.st.known.heading_ids.get(raw).cloned();
            if let Some(base) = known.or_else(|| heading_identifier(&inlines, self.st.opts.extensions)) {
                attr.0 = self.st.used_ids.unique(&base);
                self.st.found.heading_ids.insert(raw.to_string(), base);
            }
        } else if !self.st.used_ids.insert(attr.0.clone()) {
            let mut next = self.pos;
            while next < self.src.len() && blank_at(self.src, next) {
                next = (next + line_at(self.src, next).len() + 1).min(self.src.len());
            }
            let at = self.position(next);
            self.st.warn(format!("Duplicate identifier '{}' at {at}", attr.0));
        }
        if self.has(IMPLICIT_HEADER_REFERENCES) {
            self.st.found.headings.entry(normalize_label(raw)).or_insert_with(|| attr.0.clone());
            if let Some((a, b)) = self.heading_label.take() {
                let label = normalize_label(&self.src[a..b]);
                self.st.found.headings.entry(label).or_insert_with(|| attr.0.clone());
            }
        }
        Block::Header(level as i64, attr, inlines)
    }

    // ------------------------------------------------------------ code

    fn fence_at(&self, pos: usize) -> Option<Fence<'s>> {
        let line = line_at(self.src, pos);
        let (indent, lead) = indent(line, self.tab());
        let rest = &line[lead..];
        let c = *rest.as_bytes().first()?;
        let len = rest.bytes().take_while(|b| *b == c).count();
        let allowed = match c {
            b'`' => self.has(BACKTICK_CODE_BLOCKS),
            b'~' => self.has(FENCED_CODE_BLOCKS),
            _ => false,
        };
        (allowed && len >= 3 && indent < self.tab()).then(|| Fence { c, len, indent, info: &rest[len..] })
    }

    /// Whether a complete fenced code block starts at `pos`.
    pub fn code_block_at(&mut self, pos: usize) -> bool {
        let Some(f) = self.fence_at(pos) else { return false };
        let save = self.pos;
        self.pos = pos;
        let ok = f.len >= 3 && self.fenced_code().is_some();
        self.pos = save;
        ok
    }

    fn fenced_code(&mut self) -> Option<Block> {
        let f = self.fence_at(self.pos)?;
        let tab = self.tab();
        let info_start = self.pos + self.line().len() - f.info.len();
        let mut raw_format = None;
        let mut attr = Attr::empty();
        let mut i = info_start;
        let skip = |i: usize| i + self.src[i..].len() - self.src[i..].trim_start_matches([' ', '\t']).len();
        i = skip(i);
        if self.byte(i - self.pos) != b'\n' {
            let rest = &self.src[i..];
            if let Some((format, n)) = parse_raw_attribute(rest).filter(|_| self.has(RAW_ATTRIBUTE)) {
                raw_format = Some(format);
                i += n;
            } else if rest.starts_with('{') {
                let (a, n) = parse_attributes(rest).filter(|_| self.has(FENCED_CODE_ATTRIBUTES))?;
                attr = a;
                i += n;
            } else {
                let n = rest.find(|c: char| c.is_whitespace() || matches!(c, '`' | '{' | '}'))?;
                if n == 0 {
                    return None;
                }
                i = skip(i + n);
                if !self.src[i..].starts_with('{') {
                    attr.1.push(language(&rest[..n]));
                } else {
                    attr.1.push(rest[..n].to_lowercase());
                    let (a, n) = parse_attributes(&self.src[i..]).filter(|_| self.has(FENCED_CODE_ATTRIBUTES))?;
                    attr.0 = a.0;
                    attr.1.extend(a.1);
                    attr.2 = a.2;
                    i += n;
                }
            }
        }
        i = skip(i);
        if self.src.as_bytes().get(i) != Some(&b'\n') {
            return None;
        }
        i += 1;
        let mut text = String::new();
        let mut first = true;
        let from = i;
        if self.unclosed_fence.is_some_and(|(c, len, pos)| c == f.c && len <= f.len && pos <= from) {
            return None;
        }
        loop {
            if i >= self.src.len() {
                self.unclosed_fence = Some((f.c, f.len, from));
                return None;
            }
            let line = line_at(self.src, i);
            i += line.len() + 1;
            let (col, lead) = indent(line, tab);
            let run = line[lead..].bytes().take_while(|b| *b == f.c).count();
            if run >= f.len && col < self.tab() && is_blank(&line[lead + run..]) {
                break;
            }
            if !first {
                text.push('\n');
            }
            first = false;
            text.push_str(&dedent(line, f.indent, tab));
        }
        self.pos = i.min(self.src.len());
        Some(match raw_format {
            Some(format) => Block::RawBlock(format, text),
            None => Block::CodeBlock(attr, text),
        })
    }

    fn indented_code(&mut self) -> Option<Block> {
        let tab = self.tab();
        let mut lines: Vec<std::borrow::Cow<str>> = Vec::new();
        let mut kept = 0;
        let mut i = self.pos;
        let mut end = i;
        while i < self.src.len() {
            let line = line_at(self.src, i);
            i += line.len() + 1;
            let col = indent(line, tab).0;
            // Blank lines at the end only count if they are longer than the
            // indentation and follow code.
            if is_blank(line) && (col <= tab || kept < lines.len()) {
                lines.push(dedent(line, tab, tab));
                continue;
            }
            if col < tab {
                break;
            }
            lines.push(dedent(line, tab, tab));
            kept = lines.len();
            end = i;
        }
        if kept == 0 {
            return None;
        }
        lines.truncate(kept);
        self.pos = end.min(self.src.len());
        let attr = Attr(String::new(), self.st.opts.indented_code_classes.clone(), vec![]);
        Some(Block::CodeBlock(attr, lines.join("\n")))
    }

    // ------------------------------------------------------------ containers

    fn block_quote(&mut self) -> Blocks {
        let at = self.line_number(self.pos);
        let tab = self.tab();
        let mut text = String::new();
        let mut lines = 0;
        while !self.at_end() {
            let line = self.line();
            let (col, lead) = indent(line, tab);
            if col < self.tab() && line[lead..].starts_with('>') {
                let rest = &line[lead + 1..];
                text.push_str(rest.strip_prefix(' ').unwrap_or(rest));
            } else if is_blank(line) || line[lead..].starts_with('>') || self.quote_line_ends(self.pos) {
                break;
            } else {
                // White space matters if line breaks do not become spaces.
                let keep = self.has(HARD_LINE_BREAKS) || self.has(IGNORE_LINE_BREAKS);
                text.push_str(if keep { line } else { line.trim_start_matches([' ', '\t']) });
            }
            text.push('\n');
            lines += 1;
            self.next_line();
        }
        text.push('\n');
        if self.has(ALERTS) {
            if let Some((kind, title, n)) = alert(&text) {
                if text[..n].len() < text.len() || lines == 1 {
                    let mut blocks = vec![Block::Div(
                        Attr(String::new(), vec!["title".into()], vec![]),
                        vec![Block::Para(vec![Inline::Str(title.into())])],
                    )];
                    let ctx = self.nested_ctx();
                    blocks.extend(self.sub_blocks(&text[n..], ctx, at + 1));
                    return vec![Block::Div(Attr(String::new(), vec![kind.into(), "alert".into()], vec![]), blocks)];
                }
            }
        }
        let ctx = self.nested_ctx();
        vec![Block::BlockQuote(self.sub_blocks(&text, ctx, at))]
    }

    /// Whether an unmarked line cannot continue a block quote.
    fn quote_line_ends(&mut self, pos: usize) -> bool {
        (self.byte(0) == b'`' && self.code_block_at(pos))
            || ((self.ctx.in_list || self.has(LISTS_WITHOUT_PRECEDING_BLANKLINE)) && self.item_starts(pos))
            || (self.byte(0) == self.atx_mark() && !self.has(BLANK_BEFORE_HEADER))
            || self.div_fence_interrupts(pos)
            || self.end_tag_line(pos)
    }

    /// Context for text extracted from this one.
    pub fn nested_ctx(&self) -> Context {
        Context {
            in_list: self.ctx.in_list,
            outer_fence: self.ctx.fence || self.ctx.outer_fence,
            outer_tag: self.innermost_tag().map(String::from),
            ..Context::default()
        }
    }

    /// Whether the line at `pos` closes a div that is open here or outside of
    /// the text being parsed.
    pub fn div_fence_interrupts(&self, pos: usize) -> bool {
        (self.ctx.fence || self.ctx.outer_fence) && !self.open_line(pos) && self.div_fence_closes(pos)
    }

    fn innermost_tag(&self) -> Option<&str> {
        self.ctx.html.last().map(|e| e.name.as_str()).or(self.ctx.outer_tag.as_deref())
    }

    /// Whether the line at `pos` is a closing div fence.
    pub fn div_fence_closes(&self, pos: usize) -> bool {
        let line = line_at(self.src, pos);
        let n = line.bytes().take_while(|c| *c == b':').count();
        n >= 3 && is_blank(&line[n..])
    }

    fn fenced_div(&mut self) -> Option<Block> {
        let start = self.pos;
        let n = self.run(b':');
        if n < 3 {
            return None;
        }
        let mut i = self.pos + n;
        i += self.src[i..].len() - self.src[i..].trim_start_matches([' ', '\t']).len();
        let rest = &self.src[i..];
        let (attr, len) = match parse_attributes(rest) {
            Some(a) => a,
            None => {
                let len = rest.find(char::is_whitespace).unwrap_or(rest.len());
                if len == 0 {
                    return None;
                }
                (Attr(String::new(), vec![rest[..len].to_string()], vec![]), len)
            }
        };
        i += len;
        let tail = line_at(self.src, i);
        if !is_blank(tail.trim_start_matches([' ', '\t']).trim_start_matches(':')) {
            return None;
        }
        self.pos = (i + tail.len() + 1).min(self.src.len());
        let inner =
            Context { fence: true, in_list: self.ctx.in_list, open_end: self.ctx.open_end, ..Context::default() };
        let outer = std::mem::replace(&mut self.ctx, inner);
        self.st.depth += 10;
        let blocks = if self.st.depth < MAX_DEPTH { self.blocks() } else { Vec::new() };
        self.st.depth -= 10;
        self.ctx = outer;
        if !self.no_line() && self.div_fence_closes(self.pos) {
            self.next_line();
        } else {
            self.warn_unclosed(start);
        }
        Some(Block::Div(attr, blocks))
    }

    fn warn_unclosed(&mut self, start: usize) {
        let from = self.position(start);
        let to = self.position(self.pos);
        self.st.warn(format!("Div at {from} unclosed at {to}, closing implicitly."));
    }

    // ------------------------------------------------------------ HTML

    /// Whether a tag ends the current paragraph (`start` is false) or is
    /// block-level at the start of a block.
    pub fn html_block_tag(&self, tag: &Tag, start: bool) -> bool {
        if tag.kind == Kind::Other {
            return start && self.has(RAW_HTML);
        }
        if start && matches!(tag.name.as_str(), "script" | "style") && self.has(RAW_HTML) {
            return true;
        }
        if tag.name == "div" && tag.kind != Kind::Close && self.has(NATIVE_DIVS) && start {
            return true;
        }
        if !(self.has(RAW_HTML) && (self.has(MARKDOWN_IN_HTML_BLOCKS) || self.has(MARKDOWN_ATTRIBUTE))) {
            return start && self.has(RAW_HTML) && (tag.is_block() || tag.is_either());
        }
        tag.is_block()
            || (start && tag.is_either())
            || (tag.kind == Kind::Close && self.innermost_tag() == Some(&tag.name))
    }

    /// Whether `tag` is a comment that `--strip-comments` removes.
    pub fn dropped_comment(&self, tag: &Tag) -> bool {
        self.st.opts.strip_comments && tag.text.starts_with("<!--")
    }

    /// A complete element whose start tag has malformed attributes is kept as it is.
    fn malformed_element(&mut self, out: &mut Blocks, start: usize) -> bool {
        if !self.has(RAW_HTML) {
            return false;
        }
        let Some(tag) = crate::html::malformed_tag(&self.src[start..]).filter(|t| t.is_block()) else { return false };
        let Some(end) = self.element_end(start + tag.text.len(), &tag.name, true) else { return false };
        out.push(Block::RawBlock("html".into(), self.src[start..end].to_string()));
        self.after_tag(end);
        if self.pos == end {
            self.skip_spaces();
        }
        true
    }

    fn html_block(&mut self, out: &mut Blocks) -> bool {
        let lead = self.line().len() - self.line().trim_start_matches([' ', '\t']).len();
        let start = self.pos + lead;
        let Some(tag) = self.tag_at(start) else { return lead == 0 && self.malformed_element(out, start) };
        // Indented tags only count when they can interrupt a paragraph.
        if !self.html_block_tag(&tag, lead == 0) {
            return false;
        }
        if tag.name == "div" && tag.kind != Kind::Close && self.has(NATIVE_DIVS) {
            self.native_div(out, start, &tag);
            return true;
        }
        let end = start + tag.text.len();
        if tag.is_verbatim() && tag.kind == Kind::Open {
            if let Some(end) = self.element_end(end, &tag.name, tag.name == "pre") {
                out.push(Block::RawBlock("html".into(), self.src[start..end].to_string()));
                self.after_tag(end);
                return true;
            }
        }
        // Whether the content is Markdown. Native divs do not count.
        let raw = |name: &str| name != "div" || !self.has(NATIVE_DIVS);
        let inside = self.has(MARKDOWN_IN_HTML_BLOCKS) && !self.has(MARKDOWN_ATTRIBUTE)
            || self.has(MARKDOWN_ATTRIBUTE)
                && self.innermost_tag().is_some_and(raw)
                && !tag.attr().2.iter().any(|(k, v)| k == "markdown" && v == "0");
        if tag.kind != Kind::Other && !inside {
            if !self.html_element(out, start, &tag) {
                out.push(Block::RawBlock("html".into(), tag.text.to_string()));
                if self.has(MARKDOWN_ATTRIBUTE) && tag.kind == Kind::Open && tag.markdown() {
                    let width = self.after_open_tag(end);
                    self.ctx.html.push(OpenElement { name: tag.name, width, block: out.len() - 1 });
                    return true;
                }
                self.after_tag(end);
                if self.pos == end {
                    self.skip_spaces();
                }
            }
            return true;
        }
        if !self.dropped_comment(&tag) {
            out.push(Block::RawBlock("html".into(), tag.text.to_string()));
        }
        match tag.kind {
            Kind::Open | Kind::SelfClosing => {
                let width = self.after_open_tag(end);
                if tag.kind == Kind::Open && !tag.is_void() {
                    self.ctx.html.push(OpenElement { name: tag.name, width, block: out.len() - 1 });
                }
            }
            Kind::Close => {
                self.after_tag(end);
                if let Some(e) = self.ctx.html.pop_if(|e| e.name == tag.name) {
                    if let Some(Block::RawBlock(_, start)) = out.get_mut(e.block) {
                        crate::html::normalize_start_tag(start);
                    }
                } else {
                    // `<embed></embed>`
                    let n = out.len();
                    let mut matched = false;
                    if let Some(Block::RawBlock(_, s)) = n.checked_sub(2).and_then(|i| out.get_mut(i)) {
                        if self.src[..start].ends_with(s.as_str())
                            && crate::html::tag(s).is_some_and(|t| t.is_void() && t.name == tag.name)
                        {
                            crate::html::normalize_start_tag(s);
                            matched = true;
                        }
                    }
                    if !matched && self.pos == end {
                        self.skip_spaces();
                    }
                }
            }
            Kind::Other => {
                self.after_tag(end);
                if self.pos == end {
                    self.skip_spaces();
                }
            }
        }
        true
    }

    /// Continues after a block-level tag, dropping a newline behind it.
    fn after_tag(&mut self, end: usize) {
        self.pos = end;
        let lead = self.line().len() - self.line().trim_start_matches([' ', '\t']).len();
        if self.byte(lead) == b'\n' {
            self.pos += lead + 1;
        }
    }

    /// Continues after a start tag, dropping the white space up to its content.
    /// Returns the indentation of the content.
    fn after_open_tag(&mut self, end: usize) -> usize {
        self.pos = end;
        self.skip_spaces();
        if self.byte(0) != b'\n' {
            return 0;
        }
        self.pos += 1;
        let width = self.skip_spaces();
        if self.byte(0) == b'\n' {
            return 0;
        }
        width
    }

    fn native_div(&mut self, out: &mut Blocks, start: usize, tag: &Tag) {
        self.after_tag(start + tag.text.len());
        let inner = Context {
            html: vec![OpenElement { name: "div".into(), width: 0, block: 0 }],
            open_end: self.ctx.open_end,
            in_list: self.ctx.in_list,
            outer_fence: self.ctx.fence || self.ctx.outer_fence,
            ..Context::default()
        };
        let outer = std::mem::replace(&mut self.ctx, inner);
        self.st.depth += 10;
        let blocks = if self.st.depth < MAX_DEPTH { self.blocks() } else { Vec::new() };
        self.st.depth -= 10;
        if self.div_tag_closes(self.pos) {
            self.skip_spaces();
            let end = self.pos + self.tag_at(self.pos).map_or(0, |t| t.text.len());
            self.after_tag(end);
        } else {
            self.warn_unclosed(start);
        }
        self.ctx = outer;
        out.push(Block::Div(tag.attr(), blocks));
    }

    /// End of the element whose content starts at `from`.
    fn element_end(&mut self, from: usize, name: &str, nested: bool) -> Option<usize> {
        if self.last_end("</") < from {
            return None;
        }
        if let Some(&failed) = self.unclosed_tags.get(name) {
            if failed <= from {
                return None;
            }
        }
        let mut depth = 1;
        let mut ends = false;
        let mut i = from;
        while let Some(n) = self.src[i..].find('<') {
            i += n;
            let Some(t) = self.tag_at(i) else {
                // Whatever looks like a tag is skipped, except in scripts.
                let letter = self.src[i + 1..].starts_with(char::is_alphabetic);
                let end = if letter && name != "script" { crate::html::loose_tag_end(&self.src[i..]) } else { None };
                i += end.unwrap_or(1);
                continue;
            };
            if t.name == "script" && t.kind == Kind::Open && name != "script" {
                i = self.element_end(i + t.text.len(), "script", false)?;
                continue;
            }
            if t.name == name {
                match t.kind {
                    Kind::Close => {
                        ends = true;
                        depth -= 1;
                    }
                    Kind::Open if nested => depth += 1,
                    _ => {}
                }
            }
            i += if name != "script" || t.name == name { t.text.len() } else { 1 };
            if depth == 0 {
                return Some(i);
            }
        }
        if !ends {
            self.unclosed_tags.insert(name.to_string(), from);
        }
        None
    }

    /// A whole element kept as raw HTML, or its tags around Markdown when it
    /// has the attribute `markdown="1"`.
    fn html_element(&mut self, out: &mut Blocks, start: usize, tag: &Tag) -> bool {
        let end = start + tag.text.len();
        let close = match tag.kind {
            Kind::Open if !tag.is_void() && tag.is_block() => self.element_end(end, &tag.name, true),
            _ => None,
        };
        let Some(close) = close else { return false };
        if self.has(MARKDOWN_ATTRIBUTE) && tag.markdown() {
            return false;
        }
        out.push(Block::RawBlock("html".into(), self.src[start..close].to_string()));
        self.after_tag(close);
        if self.pos == close {
            self.skip_spaces();
        }
        true
    }

    // ------------------------------------------------------------ definitions

    /// Text of a definition whose first line starts at the current position:
    /// lazy lines up to a blank line, then lines indented by `width`.
    fn indented_text(&mut self, width: usize, stop: impl Fn(&Self, usize) -> bool) -> String {
        let tab = self.tab();
        let mut text = String::new();
        text.push_str(self.line());
        text.push('\n');
        self.next_line();
        let mut blank = false;
        while !self.at_end() {
            let line = self.line();
            if is_blank(line) {
                let mut i = self.pos;
                while i < self.src.len() && blank_at(self.src, i) {
                    i += line_at(self.src, i).len() + 1;
                }
                if i >= self.src.len() || indent(line_at(self.src, i), tab).0 < width {
                    break;
                }
                while self.pos < i {
                    text.push('\n');
                    self.next_line();
                }
                blank = true;
                continue;
            }
            if !blank && stop(self, self.pos) {
                break;
            }
            text.push_str(&if indent(line, tab).0 < width { line.into() } else { dedent(line, width, tab) });
            text.push('\n');
            blank = false;
            self.next_line();
        }
        text
    }

    fn note_definition(&mut self) -> bool {
        if !self.has(FOOTNOTES) {
            return false;
        }
        let start = self.pos;
        let lead = self.line().len() - self.line().trim_start_matches([' ', '\t']).len();
        let Some((label, end)) = self.note_marker(start + lead) else { return false };
        if self.src.as_bytes().get(end) != Some(&b':') {
            return false;
        }
        self.pos = end + 1;
        let mut spaced = false;
        if is_blank(self.line()) {
            self.next_line();
            if !self.at_end() && is_blank(self.line()) {
                self.next_line();
                spaced = true;
            }
            if indent(self.line(), self.tab()).0 >= self.tab() {
                self.pos += self.line().len() - dedent(self.line(), self.tab(), self.tab()).len();
            }
        }
        if self.at_end() || is_blank(self.line()) || spaced && self.note_marker(self.pos).is_some() {
            return self.define_note(label, Vec::new(), start);
        }
        let spaces = self.line().len() - self.line().trim_start_matches(' ').len();
        if spaces >= self.tab() && self.pos == end + 1 {
            self.pos += spaces - 1;
        }
        let mut text = self.indented_text(self.tab(), |p, pos| {
            if p.div_fence_interrupts(pos) || p.end_tag_line(pos) {
                return true;
            }
            let line = line_at(p.src, pos);
            let lead = line.len() - line.trim_start_matches([' ', '\t']).len();
            lead < p.tab() && p.note_marker(pos + lead).is_some()
        });
        text.push('\n');
        let outer = (self.st.in_note, self.st.in_definition);
        (self.st.in_note, self.st.in_definition) = (true, true);
        let line = self.line_number(start);
        let blocks = self.sub_blocks(&text, Context::default(), line);
        (self.st.in_note, self.st.in_definition) = outer;
        self.define_note(label, blocks, start)
    }

    fn define_note(&mut self, label: &str, blocks: Blocks, start: usize) -> bool {
        let new = self.st.found.notes.insert(label.to_string());
        if self.st.last_pass {
            let at = self.position(start);
            if !new {
                self.st.duplicates.push(format!("Duplicate note reference '{label}' at {at}"));
            }
            self.st.note_positions.insert(label.to_string(), at);
        }
        self.st.notes.insert(label.to_string(), blocks);
        true
    }

    fn reference_definition(&mut self) -> bool {
        self.attempt(|p| {
            let start = p.pos;
            p.skip_spaces();
            let close = p.bracket_end(p.pos)?;
            let label = &p.src[p.pos + 1..close];
            if p.src.as_bytes().get(close + 1) != Some(&b':')
                || label.starts_with('^') && p.has(FOOTNOTES) && p.note_marker(p.pos).is_some()
                || p.has(CITATIONS) && p.citation_key(p.pos + 1).is_some()
            {
                return None;
            }
            p.pos = close + 2;
            p.pos = p.after_line_break(p.pos);
            let (url, title) = p.definition_target()?;
            let mut attr = Attr::empty();
            if p.has(LINK_ATTRIBUTES) {
                let end = p.after_line_break(p.pos);
                if let Some((a, n)) = parse_attributes(&p.src[end..]) {
                    attr = a;
                    p.pos = end + n;
                }
            }
            if p.has(MMD_LINK_ATTRIBUTES) {
                p.mmd_attributes(&mut attr);
            }
            if !is_blank(p.line()) {
                return None;
            }
            p.next_line();
            let url = p.rebase(url, start);
            let key = normalize_label(label);
            let link = LinkRef { url, title, attr };
            // Repeating the same definition is harmless.
            if p.st.found.links.get(&key).is_some_and(|l| *l != link) {
                let at = p.position(start);
                p.st.duplicates.push(format!("Duplicate link reference '[{label}]' at {at}"));
            }
            p.st.found.links.insert(key, link);
            Some(())
        })
        .is_some()
    }

    /// Offset after spaces and at most one newline from `pos`.
    fn after_line_break(&self, mut pos: usize) -> usize {
        let b = self.src.as_bytes();
        let mut newline = false;
        loop {
            match b.get(pos) {
                Some(b' ' | b'\t') => pos += 1,
                Some(b'\n') if !newline => {
                    newline = true;
                    pos += 1;
                }
                _ => return pos,
            }
        }
    }

    /// URL and title of a reference definition.
    fn definition_target(&mut self) -> Option<(String, String)> {
        let b = self.src.as_bytes();
        let mut url = String::new();
        if self.title_at(self.pos) {
            // Only a title.
            self.definition_title(self.pos)?;
        } else if self.byte(0) == b'<' {
            let line = self.line();
            match line.find('>') {
                Some(end) => {
                    url.push_str(&line[1..end]);
                    self.pos += end + 1;
                }
                None => {
                    let end = line.find([' ', '\t']).unwrap_or(line.len());
                    url.push_str(&line[..end]);
                    self.pos += end;
                }
            }
        } else {
            if self.byte(0) == b'[' {
                return None;
            }
            loop {
                let attributes = self.has(LINK_ATTRIBUTES);
                if self.byte(0) == b'{' && attributes && parse_attributes(self.rest()).is_some()
                    || url.is_empty() && self.has(MMD_LINK_ATTRIBUTES) && mmd_attribute(self.rest()).is_some()
                {
                    break;
                }
                let word = self.line().find([' ', '\t']).unwrap_or(self.line().len());
                url.push_str(&self.src[self.pos..self.pos + word]);
                self.pos += word;
                let next = self.pos + self.skip_ahead_spaces();
                let stop = match b.get(next) {
                    None | Some(b'\n') => true,
                    Some(b'"' | b'\'' | b'(') if self.title_at(next) => {
                        self.definition_title(next)?;
                        true
                    }
                    Some(b'[') if next > self.pos && (b.get(next + 1) != Some(&b'^') || !self.has(FOOTNOTES)) => {
                        return None
                    }
                    Some(b'{') if attributes => parse_attributes(&self.src[next..]).is_some(),
                    _ => self.has(MMD_LINK_ATTRIBUTES) && mmd_attribute(&self.src[next..]).is_some(),
                };
                if stop {
                    break;
                }
                url.push(' ');
                self.pos = next;
            }
        }
        // Only ASCII white space separates the parts.
        if url.contains(|c: char| !c.is_ascii() && c.is_whitespace()) {
            return None;
        }
        let mut title = String::new();
        let at = self.after_line_break(self.pos);
        if let Some((t, end)) = self.definition_title(at) {
            title = t;
            self.pos = end;
        } else if self.title_at(at) {
            return None;
        }
        Some((escape_uri(&self.unescape(&url)).into_owned(), title))
    }

    fn skip_ahead_spaces(&self) -> usize {
        self.rest().len() - self.rest().trim_start_matches([' ', '\t']).len()
    }

    /// Whether text in quotes or parentheses starts at `pos`.
    fn title_at(&self, pos: usize) -> bool {
        match self.src.as_bytes().get(pos) {
            Some(b'(') => self.quoted_title(pos, b')').is_some(),
            Some(q @ (b'"' | b'\'')) => self.quoted_title(pos, *q).is_some(),
            _ => false,
        }
    }

    /// A title in quotes or parentheses that is followed only by attributes.
    fn definition_title(&self, pos: usize) -> Option<(String, usize)> {
        let q = match self.src.as_bytes().get(pos)? {
            b'(' => b')',
            q @ (b'"' | b'\'') => *q,
            _ => return None,
        };
        let (title, end) = self.quoted_title(pos, q)?;
        let rest = line_at(self.src, end).trim_start_matches([' ', '\t']);
        let ends = rest.is_empty()
            || (self.has(LINK_ATTRIBUTES) && parse_attributes(rest).is_some())
            || (self.has(MMD_LINK_ATTRIBUTES) && mmd_attribute(rest).is_some());
        ends.then_some((title, end))
    }

    /// `key=value` attributes after a MultiMarkdown reference definition.
    fn mmd_attributes(&mut self, attr: &mut Attr) {
        loop {
            let at = self.after_line_break(self.pos);
            let Some((k, v, n)) = mmd_attribute(&self.src[at..]) else { return };
            match k.as_str() {
                "id" => attr.0 = v,
                "class" => attr.1.extend(v.split_whitespace().map(String::from)),
                _ => {
                    attr.2.retain(|(old, _)| *old != k);
                    attr.2.push((k, v));
                }
            }
            self.pos = at + n;
        }
    }
}

/// An image that is a paragraph of its own. An `alt` attribute becomes the
/// image description, while the original one stays in the caption.
fn figure(image: Inline) -> Block {
    let Inline::Image(mut attr, mut alt, target) = image else { return Block::Plain(vec![image]) };
    let id = std::mem::take(&mut attr.0);
    let caption = Caption(None, vec![Block::Plain(alt.clone())]);
    if let Some(i) = attr.2.iter().position(|(k, _)| k == "alt") {
        alt = panoxide_core::builder::text(&attr.2.remove(i).1);
    }
    Block::Figure(Attr(id, vec![], vec![]), caption, vec![Block::Plain(vec![Inline::Image(attr, alt, target)])])
}

/// `key=value` or `key="value"`.
fn mmd_attribute(s: &str) -> Option<(String, String, usize)> {
    let k = s.find(|c: char| !(is_alnum(c) || matches!(c, '-' | '_' | ':' | '.')))?;
    if k == 0 || s.as_bytes()[k] != b'=' {
        return None;
    }
    let rest = &s[k + 1..];
    let (value, n) = match rest.as_bytes().first().unwrap_or(&b' ') {
        &q @ (b'"' | b'\'') => {
            let end = rest[1..].find(q as char)?;
            (&rest[1..1 + end], end + 2)
        }
        _ => {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            (&rest[..end], end)
        }
    };
    Some((s[..k].to_string(), value.to_string(), k + 1 + n))
}

/// Level of a setext underline.
fn setext_level(line: &str) -> Option<usize> {
    let t = line.trim_end_matches([' ', '\t']);
    let c = *t.as_bytes().first()?;
    if !t.bytes().all(|b| b == c) {
        return None;
    }
    match c {
        b'=' => Some(1),
        b'-' => Some(2),
        _ => None,
    }
}

/// `***`, `- - -` and the like.
pub fn is_rule(line: &str) -> bool {
    let mut chars = line.bytes().filter(|c| !matches!(c, b' ' | b'\t'));
    let Some(c) = chars.next() else { return false };
    let mut n = 1;
    matches!(c, b'*' | b'-' | b'_')
        && chars.all(|d| {
            n += 1;
            d == c
        })
        && n >= 3
}

/// Code language names as classes: lowercase, with two traditional spellings.
fn language(s: &str) -> String {
    match s {
        "c++" => "cpp".into(),
        "objective-c" => "objectivec".into(),
        _ => s.to_lowercase(),
    }
}

/// Class, title and length of the marker line of an alert.
fn alert(text: &str) -> Option<(&'static str, &'static str, usize)> {
    let line = line_at(text, 0);
    let name = line.trim().strip_prefix("[!")?.strip_suffix(']')?;
    let (kind, title) = match name.to_ascii_lowercase().as_str() {
        "note" => ("note", "Note"),
        "tip" => ("tip", "Tip"),
        "warning" => ("warning", "Warning"),
        "important" => ("important", "Important"),
        "caution" => ("caution", "Caution"),
        _ => return None,
    };
    Some((kind, title, line.len() + 1))
}
