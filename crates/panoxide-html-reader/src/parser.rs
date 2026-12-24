//! Recursive-descent parser from tags to pandoc blocks and inlines.
//!
//! Elements are tried in order and undone when their content does not fit;
//! the tag alone is then skipped (or kept as raw HTML) and its content parsed
//! as if the tag were not there. This is what pandoc does with malformed
//! markup, instead of building an HTML5 tree.

use crate::attrs::{self, css_get, get, to_attr, Attrs};
use crate::names::{end_closes, heading_level, is_grouping, is_inline_tag, start_closes};
use crate::tags::{render, Tag, Token};
use crate::text::{self, QuoteContext, TextMarkup};
use crate::uri::UriRef;
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, trim_inlines};
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::uri::escape_uri;
use panoxide_core::util::{escape_xml, heading_identifier};
use panoxide_core::walk::Visitor;
use panoxide_core::{ext, Error, ReaderOptions};
use std::cell::OnceCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Why an element could not be parsed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fail {
    /// Another interpretation of the same tag may be tried.
    Soft,
    /// The enclosing element fails as well.
    Hard,
}

pub type Res<T> = Result<T, Fail>;

/// Settings inherited by nested elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Context {
    /// Inside a paragraph or heading, where more tags count as inline.
    pub paragraph: bool,
    /// Inside `<pre>`, where whitespace is significant.
    pub pre: bool,
    /// Inside a list item, where checkboxes are recognized.
    pub list_item: bool,
    pub quotes: QuoteContext,
}

/// Raw format of the placeholders for references to notes.
const NOTE_REF: &str = "noteref";

/// Nesting beyond this is refused instead of risking the stack.
const MAX_DEPTH: usize = 3000;

/// Changes made while parsing, kept as logs so that failed attempts can be undone.
#[derive(Default)]
struct Log {
    ids: Vec<String>,
    warnings: Vec<String>,
    notes: Vec<(String, Vec<Block>)>,
    /// Key, value, and whether earlier values are replaced rather than extended.
    meta: Vec<(String, Vec<Inline>, bool)>,
}

/// Identifies an attempt to parse an element; the outcome depends on nothing else.
#[derive(PartialEq, Eq, Hash)]
struct Attempt {
    pos: usize,
    inline: bool,
    in_notes: bool,
    ctx: Context,
}

struct Checkpoint {
    pos: usize,
    ctx: Context,
    in_notes: bool,
    depth: usize,
    ids: usize,
    warnings: usize,
    notes: usize,
    meta: usize,
    base: Option<Rc<str>>,
}

pub struct Parser<'a> {
    toks: &'a [Token],
    src: &'a str,
    /// Offsets where lines start, computed when a location is first reported.
    line_starts: OnceCell<Vec<usize>>,
    /// Position of the last closing tag of each element.
    last_close: HashMap<&'a str, usize>,
    opts: &'a ReaderOptions,
    markup: TextMarkup,
    pub pos: usize,
    pub ctx: Context,
    /// In a section of endnotes, whose list items are notes. The end of such a
    /// section turns this off even inside another one.
    in_notes: bool,
    depth: usize,
    log: Log,
    used_ids: UsedIdentifiers,
    base: Option<Rc<str>>,
    /// Elements known not to parse, by position, kind and context, with the
    /// furthest token reached.
    failed: HashMap<Attempt, usize>,
    /// Furthest token that did not fit since the last committed element began.
    error_at: usize,
    /// Set when the document exceeds a limit; everything fails from then on.
    refused: Option<&'static str>,
}

/// What parsing produced besides the blocks.
pub struct Outcome {
    pub blocks: Vec<Block>,
    pub meta: Meta,
    pub warnings: Vec<String>,
}

impl<'a> Parser<'a> {
    pub fn new(toks: &'a [Token], src: &'a str, opts: &'a ReaderOptions) -> Self {
        let closes = toks.iter().enumerate().filter_map(|(i, t)| match &t.tag {
            Tag::Close(n) => Some((n.as_str(), i)),
            _ => None,
        });
        Parser {
            toks,
            src,
            line_starts: OnceCell::new(),
            last_close: closes.collect(),
            opts,
            markup: TextMarkup::new(opts),
            pos: 0,
            ctx: Context::default(),
            in_notes: false,
            depth: 0,
            log: Log::default(),
            used_ids: UsedIdentifiers::new(),
            base: None,
            failed: HashMap::new(),
            error_at: 0,
            refused: None,
        }
    }

    /// Parses all tags.
    pub fn document(mut self) -> panoxide_core::Result<Outcome> {
        let mut blocks = Vec::new();
        while self.pos < self.toks.len() {
            match self.block() {
                Ok(b) => blocks.extend(b),
                Err(_) => {
                    return Err(match self.refused {
                        Some(what) => Error::not_implemented(what),
                        None => Error::Parse(self.error_message()),
                    })
                }
            }
        }
        fix_plains(&mut blocks, false);
        self.resolve_notes(&mut blocks);
        Ok(Outcome { blocks, meta: build_meta(self.log.meta), warnings: self.log.warnings })
    }

    fn error_message(&self) -> String {
        match self.toks.get(self.error_at).map(|t| &t.tag) {
            None => String::new(),
            Some(Tag::Close(n)) => format!("TagClose {n:?}"),
            Some(Tag::Text(s)) => format!("TagText {s:?}"),
            Some(Tag::Comment(s)) => format!("TagComment {s:?}"),
            Some(Tag::Open(n, a)) => {
                let list: Vec<String> = a.iter().map(|(k, v)| format!("({k:?},{v:?})")).collect();
                format!("TagOpen {n:?} [{}]", list.join(","))
            }
        }
    }

    /// Gives up on the whole document.
    pub fn refuse(&mut self, what: &'static str) -> Fail {
        self.refused = Some(what);
        Fail::Hard
    }

    pub fn has(&self, e: ext::Extension) -> bool {
        self.opts.has(e)
    }

    pub fn tag(&self) -> Option<&'a Tag> {
        self.toks.get(self.pos).map(|t| &t.tag)
    }

    /// Runs `f`, undoing everything when it fails. `inline` tells the two
    /// kinds of elements that may start at the same tag apart.
    pub fn attempt<T>(&mut self, inline: bool, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let key = Attempt { pos: self.pos, inline, in_notes: self.in_notes, ctx: self.ctx };
        if let Some(&at) = self.failed.get(&key) {
            self.error_at = self.error_at.max(at);
            return Err(Fail::Soft);
        }
        let start = Checkpoint {
            pos: self.pos,
            ctx: self.ctx,
            in_notes: self.in_notes,
            depth: self.depth,
            ids: self.log.ids.len(),
            warnings: self.log.warnings.len(),
            notes: self.log.notes.len(),
            meta: self.log.meta.len(),
            base: self.base.clone(),
        };
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.refuse("HTML nested this deeply"));
        }
        match f(self) {
            Ok(v) => {
                self.depth = start.depth;
                Ok(v)
            }
            Err(_) if self.refused.is_some() => Err(Fail::Hard),
            Err(_) => {
                self.pos = start.pos;
                self.ctx = start.ctx;
                self.in_notes = start.in_notes;
                self.depth = start.depth;
                for id in self.log.ids.drain(start.ids..) {
                    self.used_ids.remove(&id);
                }
                self.log.warnings.truncate(start.warnings);
                self.log.notes.truncate(start.notes);
                self.log.meta.truncate(start.meta);
                self.base = start.base;
                self.failed.insert(key, self.error_at);
                Err(Fail::Soft)
            }
        }
    }

    pub fn with_context<T>(&mut self, ctx: Context, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let outer = std::mem::replace(&mut self.ctx, ctx);
        let r = f(self);
        self.ctx = outer;
        r
    }

    /// Consumes the closing tag of `name`, or detects that it is implied here.
    pub fn closes(&mut self, name: &str) -> bool {
        match self.tag() {
            // A header cell may also be closed as a data cell.
            Some(Tag::Close(n)) if n == name || (name == "th" && n == "td") => {
                self.pos += 1;
                true
            }
            Some(Tag::Close(n)) => end_closes(name, n),
            Some(Tag::Open(n, _)) => start_closes(name, n),
            _ => false,
        }
    }

    /// Consumes the closing tag that `<name/>` or `<name></name>` has here.
    pub fn skip_end(&mut self, name: &str) {
        self.pos += matches!(self.tag(), Some(Tag::Close(n)) if n == name) as usize;
    }

    pub fn skip_space(&mut self) {
        while let Some(t) = self.tag() {
            let blank = match t {
                Tag::Text(s) => s.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r')),
                Tag::Comment(_) => true,
                _ => false,
            };
            if !blank {
                break;
            }
            self.pos += 1;
        }
    }

    // ------------------------------------------------------------ blocks

    /// Blocks up to the end of the element `name`, whose start has been consumed.
    pub fn blocks_in(&mut self, name: &str) -> Res<Vec<Block>> {
        let mut out = Vec::new();
        while self.tag().is_some() && !self.closes(name) {
            out.extend(self.block()?);
        }
        Ok(out)
    }

    /// Parses the block at the current tag. Tags with no meaning of their own yield nothing.
    pub fn block(&mut self) -> Res<Vec<Block>> {
        if let Some(Tag::Open(name, attrs)) = self.tag() {
            match self.attempt(false, |p| p.block_element(name, attrs)) {
                Err(Fail::Soft) => {}
                r => return r,
            }
        }
        match self.plain() {
            Err(Fail::Soft) => self.raw_block(),
            r => r,
        }
    }

    fn block_element(&mut self, name: &'a str, attrs: &'a Attrs) -> Res<Vec<Block>> {
        self.pos += 1;
        if let Some(r) = self.special_section(name, attrs) {
            return r;
        }
        let one = |b| Ok(vec![b]);
        match name {
            "p" => self.paragraph(),
            "blockquote" => {
                let mut b = self.blocks_in(name)?;
                fix_plains(&mut b, false);
                one(Block::BlockQuote(b))
            }
            "ul" => {
                let items = self.list_items(name)?;
                one(Block::BulletList(items))
            }
            "ol" => {
                let items = self.list_items(name)?;
                if self.in_notes {
                    return Ok(Vec::new());
                }
                one(Block::OrderedList(list_attributes(attrs), items))
            }
            "dl" => self.definition_list(),
            "hr" => {
                self.skip_end(name);
                if self.in_notes {
                    return Ok(Vec::new());
                }
                one(Block::HorizontalRule)
            }
            "table" => crate::table::table(self, attrs).map(|b| vec![b]),
            "pre" => self.pre(attrs),
            "div" | "section" | "header" | "aside" | "main" => self.div(name, attrs),
            "figure" => self.figure(attrs),
            "iframe" => self.iframe(attrs),
            "style" => {
                let start = self.pos - 1;
                if !self.skip_to_close(name) {
                    return Err(Fail::Soft);
                }
                let raw = self.has(ext::RAW_HTML).then(|| Block::RawBlock("html".into(), self.render_since(start)));
                Ok(raw.into_iter().collect())
            }
            "head" => self.head(),
            "html" | "body" => {
                if let Some(lang) = get(attrs, "lang").or_else(|| get(attrs, "xml:lang")) {
                    self.log.meta.push(("lang".into(), panoxide_core::builder::text(lang), true));
                }
                self.blocks_in(name)
            }
            "switch" if self.has(ext::EPUB_HTML_EXTS) => self.switch(),
            _ => match heading_level(name) {
                Some(level) => self.heading(name, level, attrs),
                None => Err(Fail::Soft),
            },
        }
    }

    /// EPUB structural semantics and sections of notes.
    fn special_section(&mut self, name: &'a str, attrs: &'a Attrs) -> Option<Res<Vec<Block>>> {
        if is_inline_tag(name, false) {
            return None;
        }
        let kind = get(attrs, "type").or_else(|| get(attrs, "epub:type")).unwrap_or("");
        let epub = self.has(ext::EPUB_HTML_EXTS);
        if epub && matches!(kind, "footnote" | "rearnote") {
            let id = get(attrs, "id").unwrap_or("");
            return Some(self.blocks_in(name).map(|b| {
                self.log.notes.push((id.to_string(), b));
                Vec::new()
            }));
        }
        if get(attrs, "role") == Some("doc-endnotes") || (epub && matches!(kind, "footnotes" | "rearnotes")) {
            self.in_notes = true;
            let content = self.blocks_in(name);
            self.in_notes = false;
            return Some(content.map(|b| {
                if b.is_empty() {
                    b
                } else {
                    vec![Block::Div(to_attr(attrs, &[]), b)]
                }
            }));
        }
        let title_page = is_grouping(name)
            && kind.split_whitespace().any(|t| matches!(t, "titlepage" | "halftitlepage"));
        if title_page || (epub && kind == "toc") {
            return Some(self.blocks_in(name).map(|_| Vec::new()));
        }
        if epub && name == "section" && kind.split_whitespace().any(|t| matches!(t, "chapter" | "subchapter")) {
            return Some(self.blocks_in(name));
        }
        None
    }

    fn paragraph(&mut self) -> Res<Vec<Block>> {
        let ctx = Context { paragraph: true, ..self.ctx };
        let mut v = self.with_context(ctx, |p| p.inlines_in("p", true))?;
        trim_inlines(&mut v);
        if v.is_empty() && !self.has(ext::EMPTY_PARAGRAPHS) {
            return Ok(Vec::new());
        }
        Ok(vec![Block::Para(v)])
    }

    /// Inline content outside of any paragraph element.
    fn plain(&mut self) -> Res<Vec<Block>> {
        let mut v = Vec::new();
        self.inline(&mut v)?;
        loop {
            match self.inline(&mut v) {
                Ok(()) => {}
                Err(Fail::Soft) => break,
                Err(Fail::Hard) => return Err(Fail::Hard),
            }
        }
        trim_inlines(&mut v);
        Ok(if v.is_empty() { Vec::new() } else { vec![Block::Plain(v)] })
    }

    /// Skips the current tag, or keeps it as raw HTML.
    fn raw_block(&mut self) -> Res<Vec<Block>> {
        let start = self.pos;
        let Some(tag) = self.tag() else { return Err(Fail::Soft) };
        self.pos += 1;
        let name = match tag {
            Tag::Open(name, _) => {
                if matches!(name.as_str(), "script" | "style" | "textarea") {
                    self.skip_to_close(name);
                }
                name
            }
            Tag::Close(name) => name,
            _ => return Ok(Vec::new()),
        };
        if !self.has(ext::RAW_HTML)
            || matches!(name.as_str(), "html" | "body" | "head" | "!DOCTYPE" | "?xml")
        {
            return Ok(Vec::new());
        }
        let html = self.render_since(start);
        Ok(vec![Block::RawBlock("html".into(), html)])
    }

    /// Moves past the closing tag of `name` if there is one.
    fn skip_to_close(&mut self, name: &str) -> bool {
        if self.last_close.get(name).is_none_or(|&last| last < self.pos) {
            return false;
        }
        let close = self.toks[self.pos..].iter().position(|t| matches!(&t.tag, Tag::Close(n) if n == name));
        if let Some(n) = close {
            self.pos += n + 1;
        }
        close.is_some()
    }

    fn render_since(&self, start: usize) -> String {
        let tags = self.toks[start..self.pos].iter().map(|t| &t.tag);
        render(tags, &["script", "style"])
    }

    fn heading(&mut self, name: &str, level: i64, attrs: &Attrs) -> Res<Vec<Block>> {
        let ctx = Context { paragraph: true, ..self.ctx };
        let mut v = self.with_context(ctx, |p| p.inlines_in(name, true))?;
        trim_inlines(&mut v);
        let mut attr = attrs::heading_attr(attrs);
        self.register_heading(&mut attr, &v);
        Ok(vec![Block::Header(level, attr, v)])
    }

    /// Gives a heading its automatic identifier and records explicit ones.
    fn register_heading(&mut self, attr: &mut Attr, content: &[Inline]) {
        if attr.0.is_empty() {
            let Some(base) = heading_identifier(content, self.opts.extensions) else { return };
            let id = self.used_ids.unique(&base);
            self.log.ids.push(id.clone());
            attr.0 = id;
        } else if self.used_ids.insert(attr.0.clone()) {
            self.log.ids.push(attr.0.clone());
        } else {
            let place = self.place(self.pos.saturating_sub(1));
            self.log.warnings.push(format!("Duplicate identifier '{}' at {place}", attr.0));
        }
    }

    /// Location of a token in pandoc's wording.
    fn place(&self, token: usize) -> String {
        let offset = self.toks.get(token).map_or(self.src.len(), |t| t.offset);
        let starts = self.line_starts.get_or_init(|| {
            std::iter::once(0).chain(self.src.match_indices('\n').map(|(i, _)| i + 1)).collect()
        });
        let line = starts.partition_point(|&s| s <= offset);
        let column = self.src[starts[line - 1]..offset].chars().count() + 1;
        format!("input line {line} column {column}")
    }

    fn pre(&mut self, attrs: &Attrs) -> Res<Vec<Block>> {
        let Some(Tag::Open(name, code_attrs)) = self.tag() else { return self.pre_blocks() };
        if name != "code" {
            return self.pre_blocks();
        }
        let start = self.pos;
        if !self.skip_to_close("pre") {
            self.pos = self.toks.len();
        }
        let mut code = String::new();
        for t in &self.toks[start..self.pos] {
            match &t.tag {
                Tag::Text(s) => code.push_str(s),
                Tag::Open(n, _) if n == "br" => code.push('\n'),
                _ => {}
            }
        }
        if code.ends_with('\n') {
            code.pop();
        }
        // Attributes of both elements count; those of <pre> take precedence.
        let mut attr = to_attr(attrs, &[]);
        let inner = to_attr(code_attrs, &[]);
        if attr.0.is_empty() {
            attr.0 = inner.0;
        }
        if attr.1.is_empty() {
            attr.1 = inner.1;
        }
        for (k, v) in inner.2 {
            if !attr.2.iter().any(|(have, _)| *have == k) {
                attr.2.push((k, v));
            }
        }
        for c in &mut attr.1 {
            if let Some(lang) = c.strip_prefix("language-") {
                *c = lang.to_string();
            }
        }
        Ok(vec![Block::CodeBlock(attr, code)])
    }

    fn pre_blocks(&mut self) -> Res<Vec<Block>> {
        let ctx = Context { pre: true, ..self.ctx };
        self.with_context(ctx, |p| p.blocks_in("pre"))
    }

    fn div(&mut self, name: &str, attrs: &'a Attrs) -> Res<Vec<Block>> {
        if name == "div" && self.has(ext::LINE_BLOCKS) && get(attrs, "class") == Some("line-block") {
            if attrs.len() > 1 {
                return Err(Fail::Soft);
            }
            let ctx = Context { paragraph: true, ..self.ctx };
            let v = self.with_context(ctx, |p| {
                let mut v = Vec::new();
                while !matches!(p.tag(), Some(Tag::Close(n)) if n == "div") {
                    p.inline(&mut v)?;
                }
                Ok(v)
            })?;
            self.pos += 1;
            return Ok(vec![Block::LineBlock(lines(v))]);
        }
        if !self.has(ext::NATIVE_DIVS) {
            return Err(Fail::Soft);
        }
        let mut blocks = self.blocks_in(name)?;
        let mut attr = to_attr(attrs, &[]);
        if let Some(Block::Header(_, heading, _)) = blocks.first_mut() {
            if heading.0 == attr.0 {
                heading.0.clear();
            }
        }
        match name {
            "div" => {}
            "main" => {
                if get(attrs, "role").is_none() {
                    attr.2.insert(0, ("role".into(), "main".into()));
                }
            }
            _ => attr.1.insert(0, name.to_string()),
        }
        Ok(vec![Block::Div(attr, blocks)])
    }

    fn figure(&mut self, attrs: &Attrs) -> Res<Vec<Block>> {
        let mut body = Vec::new();
        let mut caption = Vec::new();
        while self.tag().is_some() && !self.closes("figure") {
            match self.tag() {
                Some(Tag::Open(n, _)) if n == "figcaption" => {
                    self.pos += 1;
                    caption.extend(self.blocks_in("figcaption")?);
                }
                _ => body.extend(self.block()?),
            }
        }
        Ok(vec![Block::Figure(to_attr(attrs, &[]), Caption(None, caption), body)])
    }

    /// Embedded documents. The reference build of pandoc cannot fetch any
    /// resource, so they are always dropped with a warning.
    fn iframe(&mut self, attrs: &Attrs) -> Res<Vec<Block>> {
        let src = get(attrs, "src").unwrap_or("");
        self.skip_space();
        let closed = matches!(self.tag(), Some(Tag::Close(n)) if n == "iframe");
        if self.has(ext::RAW_HTML) || src.is_empty() || !(closed || self.tag().is_none()) {
            return Err(Fail::Soft);
        }
        self.pos += closed as usize;
        let url = self.resolve(src).unwrap_or_else(|| src.to_string());
        self.log.warnings.push(format!(
            "Could not fetch resource {url}: Could not fetch {url}\n  pandoc was compiled without HTTP support"
        ));
        Ok(Vec::new())
    }

    fn head(&mut self) -> Res<Vec<Block>> {
        while let Some(tag) = self.tag() {
            match tag {
                Tag::Close(n) if n == "head" => {
                    self.pos += 1;
                    break;
                }
                Tag::Open(n, _) if n == "body" => break,
                Tag::Close(n) if end_closes("head", n) => break,
                Tag::Open(n, attrs) => {
                    self.pos += 1;
                    match n.as_str() {
                        "title" => self.title(),
                        "meta" => {
                            if let Some(name) = get(attrs, "name").filter(|n| !n.is_empty()) {
                                let v = panoxide_core::builder::text(get(attrs, "content").unwrap_or(""));
                                self.log.meta.push((name.to_string(), v, false));
                            }
                        }
                        "base" => {
                            if let Some(href) = get(attrs, "href") {
                                self.base = Some(href.into());
                            }
                        }
                        _ => {}
                    }
                }
                _ => self.pos += 1,
            }
        }
        Ok(Vec::new())
    }

    fn title(&mut self) {
        let mut v = Vec::new();
        while let Some(Tag::Text(_) | Tag::Comment(_)) = self.tag() {
            // Text and comments always parse.
            let _ = self.inline(&mut v);
        }
        if matches!(self.tag(), Some(Tag::Close(n)) if n != "title") {
            return;
        }
        trim_inlines(&mut v);
        self.log.meta.push(("title".into(), v, true));
    }

    /// `<epub:switch>`: the first supported case, or else the default.
    fn switch(&mut self) -> Res<Vec<Block>> {
        let mut found = Vec::new();
        self.skip_space();
        while let Some(Tag::Open(n, attrs)) = self.tag() {
            if n != "case" {
                break;
            }
            self.pos += 1;
            if get(attrs, "required-namespace") == Some("http://www.w3.org/1998/Math/MathML") {
                self.skip_space();
                if !matches!(self.tag(), Some(Tag::Open(n, _)) if n == "math") {
                    return Err(Fail::Soft);
                }
                let mut v = Vec::new();
                self.inline(&mut v)?;
                self.skip_space();
                match self.tag() {
                    Some(Tag::Close(n)) if n == "case" => self.pos += 1,
                    _ => return Err(Fail::Soft),
                }
                if found.is_empty() {
                    found = vec![Block::Para(v)];
                }
            } else if !self.skip_to_close("case") {
                return Err(Fail::Soft);
            }
            self.skip_space();
        }
        if !matches!(self.tag(), Some(Tag::Open(n, _)) if n == "default") {
            return Err(Fail::Soft);
        }
        self.pos += 1;
        let fallback = self.blocks_in("default")?;
        self.skip_space();
        match self.tag() {
            Some(Tag::Close(n)) if n == "switch" => self.pos += 1,
            _ => return Err(Fail::Soft),
        }
        Ok(if found.is_empty() { fallback } else { found })
    }

    // ------------------------------------------------------------- lists

    fn list_items(&mut self, name: &str) -> Res<Vec<Vec<Block>>> {
        let ctx = Context { list_item: true, ..self.ctx };
        let mut items: Vec<(&str, Vec<Block>)> = Vec::new();
        // Blocks between items belong to the item before them.
        let mut open = false;
        self.skip_space();
        loop {
            match self.tag() {
                Some(Tag::Close(n)) if n == name => {
                    self.pos += 1;
                    break;
                }
                Some(Tag::Close(n)) if end_closes(name, n) => break,
                None | Some(Tag::Close(_)) => return Err(Fail::Soft),
                Some(Tag::Open(n, attrs)) if n == "li" => {
                    self.pos += 1;
                    let blocks = self.with_context(ctx, |p| p.blocks_in("li"))?;
                    let id = get(attrs, "id").unwrap_or("");
                    if self.in_notes && name == "ol" {
                        self.log.notes.push((id.to_string(), blocks));
                    } else {
                        items.push((id, blocks));
                        open = true;
                    }
                    self.skip_space();
                }
                Some(_) => {
                    let blocks = self.with_context(ctx, |p| p.block())?;
                    match items.last_mut() {
                        Some((_, last)) if open => last.extend(blocks),
                        _ => {
                            items.push(("", blocks));
                            open = true;
                        }
                    }
                }
            }
        }
        let finish = |(id, blocks)| {
            let mut blocks = with_id(id, blocks);
            fix_plains(&mut blocks, true);
            blocks
        };
        Ok(items.into_iter().map(finish).collect())
    }

    fn definition_list(&mut self) -> Res<Vec<Block>> {
        let mut items = Vec::new();
        let empty = matches!(self.tag(), Some(Tag::Close(n)) if n == "dl");
        loop {
            self.skip_to_definition();
            match self.tag() {
                Some(Tag::Close(n)) if n == "dl" && (empty || !items.is_empty()) => {
                    self.pos += 1;
                    break;
                }
                Some(Tag::Open(n, _)) if n == "dt" => {}
                _ => return Err(Fail::Soft),
            }
            let mut term = Vec::new();
            let mut defs = Vec::new();
            while let Some(Tag::Open(n, _)) = self.tag() {
                self.pos += 1;
                if n == "dt" && defs.is_empty() {
                    let ctx = Context { paragraph: true, ..self.ctx };
                    let mut v = self.with_context(ctx, |p| p.inlines_in("dt", false))?;
                    trim_inlines(&mut v);
                    if !term.is_empty() {
                        push_inline(&mut term, Inline::LineBreak);
                    }
                    append_inlines(&mut term, v);
                } else if n == "dd" {
                    let mut b = self.blocks_in("dd")?;
                    fix_plains(&mut b, true);
                    defs.push(b);
                } else {
                    self.pos -= 1;
                    break;
                }
                self.skip_to_definition();
            }
            if defs.is_empty() {
                return Err(Fail::Soft);
            }
            items.push((term, defs));
        }
        Ok(vec![Block::DefinitionList(items)])
    }

    /// Skips anything in a definition list that is not a term or definition.
    fn skip_to_definition(&mut self) {
        while let Some(tag) = self.tag() {
            match tag {
                Tag::Open(n, _) if matches!(n.as_str(), "dt" | "dd") => break,
                Tag::Close(n) if n == "dl" => break,
                _ => self.pos += 1,
            }
        }
    }

    // ----------------------------------------------------------- inlines

    /// Inlines up to the end of the element `name`, whose start has been
    /// consumed. `at_end` tells whether the end of the input closes it too.
    fn inlines_in(&mut self, name: &str, at_end: bool) -> Res<Vec<Inline>> {
        let mut v = Vec::new();
        loop {
            if self.tag().is_none() {
                self.error_at = self.error_at.max(self.pos);
                return if at_end { Ok(v) } else { Err(Fail::Soft) };
            }
            if self.closes(name) {
                return Ok(v);
            }
            self.inline(&mut v)?;
        }
    }

    /// Parses the inline at the current tag onto `out`. Fails without
    /// consuming anything when the tag does not belong in inline content.
    pub fn inline(&mut self, out: &mut Vec<Inline>) -> Res<()> {
        let start = self.pos;
        match self.tag() {
            None => Err(Fail::Soft),
            Some(Tag::Text(s)) => {
                self.pos += 1;
                append_inlines(out, text::parse(s, self.markup, self.ctx.quotes, self.ctx.pre));
                Ok(())
            }
            Some(Tag::Comment(_)) => {
                self.pos += 1;
                self.raw_inline(start, out);
                Ok(())
            }
            Some(Tag::Close(name)) => {
                if !is_inline_tag(name, self.ctx.paragraph) {
                    self.error_at = self.error_at.max(self.pos);
                    return Err(Fail::Soft);
                }
                self.pos += 1;
                self.raw_inline(start, out);
                Ok(())
            }
            Some(Tag::Open(name, attrs)) => match self.inline_element(name, attrs, out) {
                Some(r) => r,
                None if is_inline_tag(name, self.ctx.paragraph) => {
                    self.pos += 1;
                    self.raw_inline(start, out);
                    Ok(())
                }
                None => {
                    self.error_at = self.error_at.max(self.pos);
                    Err(Fail::Soft)
                }
            },
        }
    }

    fn raw_inline(&self, start: usize, out: &mut Vec<Inline>) {
        if self.has(ext::RAW_HTML) {
            push_inline(out, Inline::RawInline("html".into(), self.render_since(start)));
        }
    }

    /// Inline elements with a meaning of their own; `None` for other names.
    fn inline_element(&mut self, name: &'a str, attrs: &'a Attrs, out: &mut Vec<Inline>) -> Option<Res<()>> {
        let r = match name {
            "em" | "i" => self.formatted(name, Inline::Emph, out),
            "strong" | "b" => self.formatted(name, Inline::Strong, out),
            "u" | "ins" => self.formatted(name, Inline::Underline, out),
            "s" | "strike" | "del" => self.formatted(name, Inline::Strikeout, out),
            "sup" => self.formatted(name, Inline::Superscript, out),
            "sub" => self.formatted(name, Inline::Subscript, out),
            "small" => {
                let attr = Attr(String::new(), vec!["small".into()], Vec::new());
                self.formatted(name, |v| Inline::Span(attr, v), out)
            }
            "q" => self.quotation(attrs, out),
            "br" => {
                self.pos += 1;
                self.skip_end(name);
                push_inline(out, Inline::LineBreak);
                Ok(())
            }
            "a" => self.attempt(true, |p| p.anchor(attrs)).map(|v| append_inlines(out, v)),
            "img" => self.image(attrs, out),
            "code" | "tt" | "samp" | "var" => {
                self.attempt(true, |p| p.code(name, attrs)).map(|v| append_inlines(out, v))
            }
            // Pandoc commits to these once it has seen the start tag.
            "abbr" | "dfn" | "kbd" | "mark" => {
                self.error_at = self.pos;
                self.pos += 1;
                let mut attr = to_attr(attrs, &[]);
                attr.1.insert(0, name.to_string());
                match self.inlines_in(name, true) {
                    Ok(v) => {
                        push_inline(out, Inline::Span(attr, v));
                        Ok(())
                    }
                    Err(_) => Err(Fail::Hard),
                }
            }
            "span" if self.has(ext::NATIVE_SPANS) => {
                let r = self.attempt(true, |p| {
                    p.pos += 1;
                    p.inlines_in(name, true)
                });
                r.map(|v| {
                    let attr = to_attr(attrs, &[]);
                    let small_caps = attr.1.iter().any(|c| c == "smallcaps")
                        || get(attrs, "style").and_then(|s| css_get(s, "font-variant")) == Some("small-caps");
                    push_inline(out, if small_caps { Inline::SmallCaps(v) } else { Inline::Span(attr, v) });
                })
            }
            "bdo" => {
                let r = self.attempt(true, |p| {
                    p.pos += 1;
                    p.inlines_in(name, true)
                });
                r.map(|v| match get(attrs, "dir") {
                    Some(dir) => {
                        let attr = Attr(String::new(), Vec::new(), vec![("dir".into(), dir.to_lowercase())]);
                        push_inline(out, Inline::Span(attr, v));
                    }
                    None => append_inlines(out, v),
                })
            }
            "input" if get(attrs, "type") == Some("checkbox") => {
                if !self.ctx.list_item {
                    self.error_at = self.error_at.max(self.pos);
                    return Some(Err(Fail::Soft));
                }
                self.pos += 1;
                self.skip_end(name);
                let mark = if get(attrs, "checked").is_some() { "☒" } else { "☐" };
                push_inline(out, Inline::Str(mark.into()));
                push_inline(out, Inline::Space);
                Ok(())
            }
            "script" => self.math_script(attrs, out),
            "style" => self.attempt(true, |p| {
                let start = p.pos;
                p.pos += 1;
                if !p.skip_to_close("style") {
                    return Err(Fail::Soft);
                }
                p.raw_inline(start, out);
                Ok(())
            }),
            "svg" => self.svg(attrs, out),
            "math" => self.math(attrs, out),
            _ => return None,
        };
        if r == Err(Fail::Soft) {
            self.error_at = self.error_at.max(self.pos);
        }
        Some(r)
    }

    /// An element that wraps its content; spaces at the edges move outside.
    fn formatted(&mut self, name: &str, wrap: impl FnOnce(Vec<Inline>) -> Inline, out: &mut Vec<Inline>) -> Res<()> {
        let v = self.attempt(true, |p| {
            p.pos += 1;
            p.inlines_in(name, true)
        })?;
        extract_spaces(v, wrap, out);
        Ok(())
    }

    fn quotation(&mut self, attrs: &Attrs, out: &mut Vec<Inline>) -> Res<()> {
        self.error_at = self.pos;
        self.pos += 1;
        let (quotes, kind) = match self.ctx.quotes {
            QuoteContext::Double => (QuoteContext::Single, QuoteType::SingleQuote),
            _ => (QuoteContext::Double, QuoteType::DoubleQuote),
        };
        let ctx = Context { quotes, ..self.ctx };
        let v = self.with_context(ctx, |p| p.inlines_in("q", false)).map_err(|_| Fail::Hard)?;
        let cite = get(attrs, "cite").map(|c| Attr(String::new(), Vec::new(), vec![("cite".into(), c.into())]));
        let wrap = |v| {
            Inline::Quoted(
                kind,
                match cite {
                    Some(a) => vec![Inline::Span(a, v)],
                    None => v,
                },
            )
        };
        extract_spaces(v, wrap, out);
        Ok(())
    }

    fn anchor(&mut self, attrs: &Attrs) -> Res<Vec<Inline>> {
        let start = self.pos;
        self.pos += 1;
        let href = get(attrs, "href");
        let role = get(attrs, "role");
        let kind = get(attrs, "type").or_else(|| get(attrs, "epub:type"));
        let mut out = Vec::new();
        if let Some(href) = href {
            let note_ref = role == Some("doc-noteref") || (self.has(ext::EPUB_HTML_EXTS) && kind == Some("noteref"));
            if let Some(id) = href.strip_prefix('#').filter(|_| note_ref) {
                if !self.skip_to_close("a") {
                    return Err(Fail::Soft);
                }
                // The token index is kept to locate the reference in warnings.
                return Ok(vec![Inline::RawInline(NOTE_REF.into(), format!("{start}\n{id}"))]);
            }
        }
        let v = self.inlines_in("a", false)?;
        if self.in_notes && role == Some("doc-backlink") {
            return Ok(out);
        }
        if let Some(href) = href {
            let attr = to_attr(attrs, &["href", "title"]);
            let target = Target(self.url(href), get(attrs, "title").unwrap_or("").to_string());
            extract_spaces(v, |v| Inline::Link(attr, v, target), &mut out);
        } else {
            let attr = to_attr(attrs, &["title"]);
            extract_spaces(v, |v| Inline::Span(attr, v), &mut out);
        }
        Ok(out)
    }

    /// `url` escaped and resolved against the document's base.
    fn url(&self, url: &str) -> String {
        self.resolve(url).unwrap_or_else(|| escape_uri(url).into_owned())
    }

    fn resolve(&self, url: &str) -> Option<String> {
        let base = UriRef::parse(self.base.as_deref()?)?;
        Some(UriRef::parse(url)?.resolve(&base))
    }

    fn image(&mut self, attrs: &Attrs, out: &mut Vec<Inline>) -> Res<()> {
        let src = get(attrs, "src").ok_or(Fail::Soft)?;
        self.pos += 1;
        self.skip_end("img");
        let alt = panoxide_core::builder::text(get(attrs, "alt").unwrap_or(""));
        let target = Target(self.url(src), get(attrs, "title").unwrap_or("").to_string());
        push_inline(out, Inline::Image(to_attr(attrs, &["src", "alt", "title"]), alt, target));
        Ok(())
    }

    fn code(&mut self, name: &str, attrs: &Attrs) -> Res<Vec<Inline>> {
        self.pos += 1;
        let v = self.inlines_in(name, false)?;
        let mut attr = to_attr(attrs, &[]);
        match name {
            "samp" => attr.1.insert(0, "sample".into()),
            "var" => attr.1.insert(0, "variable".into()),
            _ => {}
        }
        Ok(as_code(&attr, v))
    }

    fn math_script(&mut self, attrs: &Attrs, out: &mut Vec<Inline>) -> Res<()> {
        let kind = get(attrs, "type").unwrap_or("");
        if !kind.starts_with("math/tex") {
            return Err(Fail::Soft);
        }
        let start = self.pos;
        self.pos += 1;
        if !self.skip_to_close("script") {
            self.pos = start;
            return Err(Fail::Soft);
        }
        let tex = plain_text(&self.toks[start..self.pos]);
        let kind = if kind.contains("display") { MathType::DisplayMath } else { MathType::InlineMath };
        push_inline(out, Inline::Math(kind, tex));
        Ok(())
    }

    fn svg(&mut self, attrs: &Attrs, out: &mut Vec<Inline>) -> Res<()> {
        if self.has(ext::RAW_HTML) {
            return Err(Fail::Soft);
        }
        let start = self.pos;
        self.pos += 1;
        let closed = self.skip_to_close("svg");
        if !closed {
            self.pos = self.toks.len();
        }
        let mut source = render(self.toks[start..self.pos].iter().map(|t| &t.tag), &["script", "style"]);
        if !closed {
            source.push_str("</svg>");
        }
        let Attr(id, classes, _) = to_attr(attrs, &[]);
        let url = format!("data:image/svg+xml;base64,{}", crate::base64(source.as_bytes()));
        push_inline(out, Inline::Image(Attr(id, classes, Vec::new()), Vec::new(), Target(url, String::new())));
        Ok(())
    }

    fn math(&mut self, attrs: &Attrs, out: &mut Vec<Inline>) -> Res<()> {
        if get(attrs, "xmlns").is_some_and(|ns| ns != "http://www.w3.org/1998/Math/MathML") {
            return Err(Fail::Soft);
        }
        let start = self.pos;
        self.pos += 1;
        if !self.skip_to_close("math") {
            self.pos = start;
            return Err(Fail::Soft);
        }
        let toks = &self.toks[start..self.pos];
        let display = get(attrs, "display") == Some("block");
        let kind = if display { MathType::DisplayMath } else { MathType::InlineMath };
        if let Some(tex) = tex_annotation(toks) {
            push_inline(out, Inline::Math(kind, tex));
            return Ok(());
        }
        match panoxide_math::mathml_to_tex(&balanced_xml(toks)) {
            Ok(tex) if tex.is_empty() => {}
            Ok(tex) => push_inline(out, Inline::Math(kind, tex)),
            Err(_) => {
                let attr = Attr(String::new(), vec!["math".into()], attrs::distinct(attrs));
                push_inline(out, Inline::Span(attr, panoxide_core::builder::text(&plain_text(toks))));
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------- notes

    /// Replaces references to notes in the text (but not inside notes) by the notes.
    fn resolve_notes(&mut self, blocks: &mut Vec<Block>) {
        struct Resolver<'p, 'a> {
            parser: &'p Parser<'a>,
            notes: HashMap<&'p str, &'p Vec<Block>>,
            /// Location of the first reference to each missing note.
            places: HashMap<String, String>,
            missing: Vec<String>,
        }
        impl Visitor for Resolver<'_, '_> {
            fn inline(&mut self, i: &mut Inline) {
                let Inline::RawInline(format, data) = i else { return };
                let Some((token, id)) = data.split_once('\n').filter(|_| format == NOTE_REF) else { return };
                let mut content = match self.notes.get(id) {
                    Some(b) => b.to_vec(),
                    None => {
                        let place = self
                            .places
                            .entry(id.to_string())
                            .or_insert_with(|| self.parser.place(token.parse().unwrap_or(0)));
                        self.missing.push(format!("Reference not found for '{id}' at {place}"));
                        Vec::new()
                    }
                };
                strip_note_refs(&mut content);
                *i = Inline::Note(content);
            }
        }
        let mut r = Resolver {
            parser: self,
            notes: self.log.notes.iter().map(|(id, b)| (id.as_str(), b)).collect(),
            places: HashMap::new(),
            missing: Vec::new(),
        };
        r.blocks(blocks);
        let missing = r.missing;
        self.log.warnings.extend(missing);
    }
}

/// References inside notes stay unresolved, as in pandoc.
fn strip_note_refs(blocks: &mut Vec<Block>) {
    struct Strip;
    impl Visitor for Strip {
        fn inline(&mut self, i: &mut Inline) {
            if let Inline::RawInline(format, data) = i {
                if format == NOTE_REF {
                    if let Some((_, id)) = data.split_once('\n') {
                        *data = id.to_string();
                    }
                }
            }
        }
    }
    Strip.blocks(blocks);
}

fn build_meta(log: Vec<(String, Vec<Inline>, bool)>) -> Meta {
    let mut meta = Meta::new();
    for (key, value, replace) in log {
        let new = MetaValue::MetaInlines(value);
        match meta.get_mut(&key) {
            Some(MetaValue::MetaList(l)) if !replace => l.push(new),
            Some(old) if !replace => *old = MetaValue::MetaList(vec![old.clone(), new]),
            _ => {
                meta.insert(key, new);
            }
        }
    }
    meta
}

fn plain_text(toks: &[Token]) -> String {
    toks.iter()
        .filter_map(|t| match &t.tag {
            Tag::Text(s) => Some(s.as_str()),
            _ => None,
        })
        .collect()
}

/// TeX source given along with MathML.
fn tex_annotation(toks: &[Token]) -> Option<String> {
    let start = toks.iter().position(|t| {
        matches!(&t.tag, Tag::Open(n, a) if n == "annotation" && get(a, "encoding") == Some("application/x-tex"))
    })?;
    let len = toks[start..].iter().position(|t| matches!(&t.tag, Tag::Close(n) if n == "annotation"))?;
    Some(plain_text(&toks[start..start + len]))
}

/// Well-formed XML for a run of tags: stray closing tags are dropped, missing
/// ones added, and attributes that XML does not allow left out.
fn balanced_xml(toks: &[Token]) -> String {
    let is_name = |s: &str| {
        s.starts_with(|c: char| c.is_alphabetic() || c == '_')
            && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
    };
    let close = |out: &mut String, name: &str| {
        out.push_str("</");
        out.push_str(name);
        out.push('>');
    };
    let mut open: Vec<&str> = Vec::new();
    let mut out = String::new();
    for t in toks {
        match &t.tag {
            Tag::Close(n) => {
                if let Some(depth) = open.iter().rposition(|o| o == n) {
                    open.drain(depth..).rev().for_each(|o| close(&mut out, o));
                }
            }
            Tag::Open(n, attrs) if is_name(n) => {
                out.push('<');
                out.push_str(n);
                for (k, v) in attrs::distinct(attrs).iter().filter(|(k, _)| is_name(k) && k != "xmlns") {
                    out.push_str(&format!(" {k}=\"{}\"", escape_xml(v, true)));
                }
                out.push('>');
                open.push(n);
            }
            Tag::Text(s) => out.push_str(&escape_xml(s, false)),
            Tag::Open(..) | Tag::Comment(_) => {}
        }
    }
    open.into_iter().rev().for_each(|o| close(&mut out, o));
    out
}

/// Makes stray inline content paragraphs when it stands next to other
/// text blocks. Lists inside of list items do not count as such.
pub fn fix_plains(blocks: &mut [Block], in_list: bool) {
    let is_text = |b: &Block| match b {
        Block::Para(_) | Block::Header(..) | Block::CodeBlock(..) | Block::BlockQuote(_) => true,
        Block::BulletList(_) | Block::OrderedList(..) | Block::DefinitionList(_) => !in_list,
        _ => false,
    };
    if !blocks.iter().any(is_text) {
        return;
    }
    for b in blocks {
        if let Block::Plain(v) = b {
            *b = Block::Para(std::mem::take(v));
        }
    }
}

/// Attaches the identifier of a list item to its content.
fn with_id(id: &str, mut blocks: Vec<Block>) -> Vec<Block> {
    if id.is_empty() {
        return blocks;
    }
    let attr = Attr(id.to_string(), Vec::new(), Vec::new());
    if let Some(Block::Plain(v)) = blocks.first_mut() {
        *v = vec![Inline::Span(attr, std::mem::take(v))];
        return blocks;
    }
    vec![Block::Div(attr, blocks)]
}

/// Wraps `v` with `wrap`, moving a space at either edge outside.
fn extract_spaces(mut v: Vec<Inline>, wrap: impl FnOnce(Vec<Inline>) -> Inline, out: &mut Vec<Inline>) {
    let space = |i: Option<&Inline>| match i {
        Some(Inline::Space) => Some(Inline::Space),
        Some(Inline::SoftBreak) => Some(Inline::SoftBreak),
        _ => None,
    };
    let (left, right) = (space(v.first()), space(v.last()));
    trim_inlines(&mut v);
    if let Some(s) = left {
        push_inline(out, s);
    }
    push_inline(out, wrap(v));
    if let Some(s) = right {
        push_inline(out, s);
    }
}

/// Lines of a line block. Line endings in the source do not count, not even as spaces.
fn lines(v: Vec<Inline>) -> Vec<Vec<Inline>> {
    let mut out = vec![Vec::new()];
    for i in v {
        match i {
            Inline::LineBreak => out.push(Vec::new()),
            Inline::SoftBreak => {}
            i => out.last_mut().expect("never empty").push(i),
        }
    }
    for l in &mut out {
        trim_inlines(l);
    }
    out
}

/// Turns the text in `v` into code, keeping links, formatting and line breaks.
fn as_code(attr: &Attr, v: Vec<Inline>) -> Vec<Inline> {
    fn flush(attr: &Attr, text: &mut String, out: &mut Vec<Inline>) {
        if !text.is_empty() {
            out.push(Inline::Code(attr.clone(), std::mem::take(text)));
        }
    }
    let mut out = Vec::new();
    let mut text = String::new();
    for i in v {
        let sub = |v| as_code(attr, v);
        let new = match i {
            Inline::Str(s) => {
                text.push_str(&s);
                continue;
            }
            Inline::Space | Inline::SoftBreak => {
                text.push(' ');
                continue;
            }
            i @ Inline::Quoted(..) => {
                text.push_str(&panoxide_core::util::stringify(&[i]));
                continue;
            }
            Inline::Emph(v) => Inline::Emph(sub(v)),
            Inline::Strong(v) => Inline::Strong(sub(v)),
            Inline::Underline(v) => Inline::Underline(sub(v)),
            Inline::Strikeout(v) => Inline::Strikeout(sub(v)),
            Inline::Superscript(v) => Inline::Superscript(sub(v)),
            Inline::Subscript(v) => Inline::Subscript(sub(v)),
            Inline::SmallCaps(v) => Inline::SmallCaps(sub(v)),
            Inline::Span(a, v) => Inline::Span(a, sub(v)),
            Inline::Link(a, v, t) => Inline::Link(a, sub(v), t),
            Inline::Image(a, v, t) => Inline::Image(a, sub(v), t),
            other => other,
        };
        flush(attr, &mut text, &mut out);
        out.push(new);
    }
    flush(attr, &mut text, &mut out);
    out
}

/// Numbering of an ordered list from its attributes and style.
fn list_attributes(attrs: &Attrs) -> ListAttributes {
    use ListNumberStyle::*;
    let start = get(attrs, "start").and_then(|s| s.parse().ok()).unwrap_or(1);
    let by_name = |s: &str| {
        Some(match s {
            "lower-roman" => LowerRoman,
            "upper-roman" => UpperRoman,
            "lower-alpha" => LowerAlpha,
            "upper-alpha" => UpperAlpha,
            "decimal" => Decimal,
            _ => return None,
        })
    };
    let by_type = match get(attrs, "type") {
        Some("1") => Some(Decimal),
        Some("I") => Some(UpperRoman),
        Some("i") => Some(LowerRoman),
        Some("A") => Some(UpperAlpha),
        Some("a") => Some(LowerAlpha),
        _ => None,
    };
    let style = by_type
        .or_else(|| get(attrs, "class").unwrap_or("").split_whitespace().find_map(by_name))
        .or_else(|| {
            let css = get(attrs, "style")?;
            attrs::css_get(css, "list-style-type").or_else(|| css_get(css, "list-style")).and_then(by_name)
        })
        .unwrap_or(DefaultStyle);
    ListAttributes(start, style, ListNumberDelim::DefaultDelim)
}
