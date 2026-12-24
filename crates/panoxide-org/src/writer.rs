//! Emacs Org mode writer.

mod citations;
mod tables;

use panoxide_core::ast::*;
use panoxide_core::uri::escape_uri;
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::{ext, Env, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::{after_break, blankline, cr, hang, hcat, literal, nest, nowrap, prefixed, space, vcat, Doc};
use panoxide_template::{finish, meta_context, Context, Val};
use panoxide_writer::list_markers;
use std::borrow::Cow;

/// Block types written as `#+begin_NAME`, from the class of a `Div`.
const GREATER_BLOCKS: [&str; 7] = ["center", "quote", "note", "tip", "warning", "caution", "important"];

/// Greater blocks whose title is implied by the name.
const ADMONITIONS: &[&str] = GREATER_BLOCKS.split_at(2).1;

/// Keeps text from being read as markup.
const ZERO_WIDTH_SPACE: &str = "\u{200b}";

struct Writer<'a> {
    opts: &'a WriterOptions,
    notes: Vec<Vec<Block>>,
    /// Dashes, ellipses, apostrophes and shy hyphens are written as ASCII.
    special_strings: bool,
    straight_quotes: bool,
}

pub fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let smart = opts.has(ext::SMART);
    let mut w = Writer {
        opts,
        notes: Vec::new(),
        special_strings: smart || opts.has(ext::SPECIAL_STRINGS),
        straight_quotes: smart || opts.has(ext::SMART_QUOTES),
    };
    let mut context = Context::new();
    if opts.standalone() {
        let cell = std::cell::RefCell::new(&mut w);
        context = meta_context(&doc.meta, &mut |bs| cell.borrow_mut().blocks(bs), &mut |is| {
            Ok(cell.borrow_mut().inlines(is)?.chomp())
        })?;
        w.export_options(&mut context);
    }
    let body = w.blocks(&doc.blocks)?;
    let notes = w.write_notes()?;
    finish(opts, env, body.above_blank(notes), context)
}

impl Writer<'_> {
    /// Adds the `#+options` that make org read the text as it was written.
    fn export_options(&self, context: &mut Context) {
        let mut options = match context.get("options") {
            None => Context::new(),
            Some(Val::Map(m)) => m.clone(),
            Some(_) => return,
        };
        if self.opts.has(ext::SMART_QUOTES) {
            options.define("'", "t");
        }
        if !self.opts.has(ext::SPECIAL_STRINGS) {
            options.define("-", "nil");
        }
        options.0.sort_keys();
        if !options.0.is_empty() {
            context.set("options", options);
        }
    }

    fn write_notes(&mut self) -> Result<Doc> {
        let mut out = Doc::Empty;
        let mut i = 0;
        // Notes may contain notes, which are added at the end.
        while i < self.notes.len() {
            let note = std::mem::take(&mut self.notes[i]);
            i += 1;
            let marker = format!("[fn:{i}] ");
            let body = self.blocks(&note)?;
            out = out.above_blank(hang(marker.len(), literal(&marker), body));
        }
        Ok(out)
    }

    fn blocks(&mut self, blocks: &[Block]) -> Result<Doc> {
        let mut out = Doc::Empty;
        for b in blocks {
            out = out.above(self.block(b)?);
        }
        Ok(out)
    }

    fn block(&mut self, b: &Block) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) => self.inlines(i)?,
            Block::Para(i) => self.inlines(i)? + blankline(),
            Block::LineBlock(lines) => {
                let mut docs = Vec::with_capacity(lines.len());
                for l in lines {
                    docs.push(if l.is_empty() { blankline() } else { nowrap(self.inlines(l)?) });
                }
                blankline() + "#+begin_verse" + cr() + nest(2, vcat(docs)) + cr() + "#+end_verse" + blankline()
            }
            Block::HorizontalRule => blankline() + "--------------" + blankline(),
            Block::Header(level, attr, title) => self.header(*level, attr, title)?,
            Block::CodeBlock(attr, code) => self.code_block(attr, code),
            Block::RawBlock(format, text) => match format.to_lowercase().as_str() {
                "html" => {
                    let start = blankline() + "#+begin_export html" + cr();
                    start + nest(2, literal(text)) + cr() + "#+end_export" + blankline()
                }
                "org" | "latex" | "tex" => literal(text),
                _ => Doc::Empty,
            },
            Block::BlockQuote(bs) => {
                let body = self.blocks(bs)?.chomp();
                blankline() + "#+begin_quote" + cr() + body + cr() + "#+end_quote" + blankline()
            }
            Block::BulletList(items) => self.list(items, std::iter::repeat("-".to_string()))?,
            Block::OrderedList(ListAttributes(start, _, delim), items) => {
                let delim = match delim {
                    ListNumberDelim::OneParen | ListNumberDelim::TwoParens => ListNumberDelim::OneParen,
                    _ => ListNumberDelim::Period,
                };
                let mut markers = list_markers(&ListAttributes(*start, ListNumberStyle::Decimal, delim));
                let first = markers.next().map(|m| if *start == 1 { m } else { format!("{m} [@{start}]") });
                self.list(items, first.into_iter().chain(markers))?
            }
            Block::DefinitionList(items) => {
                let mut out = Doc::Empty;
                for (term, definitions) in items {
                    let term = self.inlines(term)?;
                    let mut body = Doc::Empty;
                    for d in definitions {
                        body = body.above(self.blocks(d)?);
                    }
                    out += hang(2, literal("- "), term + " :: " + body);
                    out += if is_tight(definitions) { cr() } else { blankline() };
                }
                out + blankline()
            }
            Block::Table(..) => match b.as_table() {
                Some(t) => self.table(&t)?,
                None => Doc::Empty,
            },
            Block::Figure(Attr(id, ..), Caption(_, caption), body) => {
                let caption = if caption.is_empty() {
                    Doc::Empty
                } else {
                    literal("#+caption: ") + self.inlines(&blocks_to_inlines(caption, &[Inline::LineBreak]))?
                };
                caption.above(anchor(id)).above(self.blocks(body)?) + blankline()
            }
            Block::Div(attr, body) => self.div(attr, body)?,
        })
    }

    fn header(&mut self, level: i64, attr: &Attr, title: &[Inline]) -> Result<Doc> {
        let tag = |i: &Inline| match i {
            Inline::Span(Attr(_, classes, kvs), _) if classes.iter().any(|c| c == "tag") => {
                kvs.iter().find(|(k, _)| k == "tag-name").map(|(_, v)| v.clone())
            }
            _ => None,
        };
        let tags: Vec<String> = title.iter().filter_map(tag).collect();
        let end = title.iter().position(|i| tag(i).is_some()).unwrap_or(title.len());
        let mut title = &title[..end];
        while let [rest @ .., Inline::Space] = title {
            title = rest;
        }
        let text = nowrap(self.inlines(title)?);
        let mut out = literal(&"*".repeat(level.max(0) as usize)) + " " + text;
        if !tags.is_empty() {
            // Tags are aligned to the right margin.
            let tags = literal(&format!(":{}:", tags.join(":")));
            let used = out.offset() + tags.offset();
            out += literal(&" ".repeat(self.opts.columns.saturating_sub(used).max(1))) + tags;
        }
        Ok(out + cr() + properties(attr))
    }

    fn list(&mut self, items: &[Vec<Block>], markers: impl Iterator<Item = String>) -> Result<Doc> {
        let tight = is_tight(items);
        let mut out = Doc::Empty;
        for (item, marker) in items.iter().zip(markers) {
            // The text is indented by the width of the marker without a counter.
            let width = marker.split(' ').next().map_or(0, str::len) + 1;
            let body = trim_end(self.item(item)?);
            let start = match marker.as_str() {
                "-" => literal("- "),
                // The space is kept only if there is no text to put after it.
                _ if starts_with_text(item) => literal(&marker) + space(),
                _ => literal(&marker) + " ",
            };
            out += hang(width, start, body);
            out += if tight && (item.is_empty() || ends_tight(item)) { cr() } else { blankline() };
        }
        Ok(out + blankline())
    }

    fn item(&mut self, blocks: &[Block]) -> Result<Doc> {
        if self.opts.has(ext::TASK_LISTS) {
            if let [b @ (Block::Plain(i) | Block::Para(i)), rest @ ..] = blocks {
                let checkbox = match &i[..] {
                    [Inline::Str(s), Inline::Space, ..] if s == "☐" => Some("[ ]"),
                    [Inline::Str(s), Inline::Space, ..] if s == "☒" => Some("[X]"),
                    _ => None,
                };
                if let Some(checkbox) = checkbox {
                    let end = if matches!(b, Block::Para(_)) { blankline() } else { Doc::Empty };
                    let text = literal(checkbox) + self.inlines(&i[1..])? + end;
                    return Ok(text.above(self.blocks(rest)?));
                }
            }
        }
        let start = if blocks.is_empty() || starts_with_text(blocks) { Doc::Empty } else { cr() };
        Ok(start + self.blocks(blocks)?)
    }

    fn code_block(&mut self, Attr(id, classes, kvs): &Attr, code: &str) -> Doc {
        let has = |c: &str| classes.iter().any(|x| x == c);
        let mut start = String::new();
        let lang = classes.iter().find(|c| *c != "example" && *c != "code");
        let end = match lang {
            None => {
                start.push_str("#+begin_example");
                "#+end_example"
            }
            Some(lang) => {
                start.push_str("#+begin_src ");
                if has("code") {
                    start.push_str("jupyter-");
                }
                start.push_str(match lang.as_str() {
                    "c" => "C",
                    "r" => "R",
                    "bash" => "sh",
                    "commonlisp" => "lisp",
                    l => l,
                });
                if has("numberLines") {
                    start.push_str(if has("continuedSourceBlock") { " +n" } else { " -n" });
                    if let Some((_, n)) = kvs.iter().find(|(k, _)| k == "startFrom") {
                        start.push(' ');
                        start.push_str(n);
                    }
                }
                for (k, v) in kvs.iter().filter(|(k, _)| k != "startFrom" && k != "org-language") {
                    start.push_str(&format!(" :{k} {v}"));
                }
                "#+end_src"
            }
        };
        let name = if id.is_empty() { Doc::Empty } else { literal(&format!("#+name: {id}")) };
        name.above(literal(&start)).above(literal(&escape_code(code))) + cr() + end + blankline()
    }

    fn div(&mut self, attr: &Attr, body: &[Block]) -> Result<Doc> {
        let Attr(id, classes, kvs) = attr;
        let has = |c: &str| classes.iter().any(|x| x == c);
        if id == "refs" && self.opts.has(ext::CITATIONS) {
            // The bibliography is created by org.
            return Ok(Doc::Empty);
        }
        if has("cell") && has("code") {
            if let [Block::CodeBlock(Attr(id, classes, kvs), code), rest @ ..] = body {
                let mut classes = classes.clone();
                classes.push("code".into());
                let code = self.code_block(&Attr(id.clone(), classes, kvs.clone()), code);
                return Ok(blankline() + code + self.blocks(rest)? + blankline());
            }
        }
        if let ([Block::CodeBlock(_, code)], true) = (body, has("output") && has("execute_result")) {
            return Ok(blankline() + "#+RESULTS:" + cr() + prefixed(": ", literal(code)) + blankline());
        }
        if has("drawer") {
            if let Some(name) = classes.iter().find(|c| *c != "drawer") {
                let kvs = kvs.iter().map(|(k, v)| literal(format!(":{k}: {v}").trim_end()));
                let start = literal(&format!(":{name}:")).above(vcat(kvs));
                let body = self.blocks(body)?;
                return Ok(start + blankline() + body + blankline() + ":END:" + blankline());
            }
        }
        if let Some(name) = classes.iter().find(|c| GREATER_BLOCKS.contains(&c.to_lowercase().as_str())) {
            let body = match body {
                [Block::Div(Attr(id, classes, kvs), _), rest @ ..]
                    if ADMONITIONS.contains(&name.as_str())
                        && id.is_empty()
                        && kvs.is_empty()
                        && *classes == ["title"] =>
                {
                    rest
                }
                _ => body,
            };
            let body = self.blocks(body)?.chomp();
            let id = if id.is_empty() { Doc::Empty } else { literal(&format!("#+name: {id}")) };
            let start = id.above(html_attributes(attr, name)).above(literal(&format!("#+begin_{name}")));
            return Ok(blankline() + start + cr() + body + cr() + literal(&format!("#+end_{name}")) + blankline());
        }
        Ok(blankline() + anchor(id) + cr() + self.blocks(body)? + blankline())
    }

    fn inlines(&mut self, inlines: &[Inline]) -> Result<Doc> {
        let mut out = Doc::Empty;
        let mut iter = inlines.iter().peekable();
        while let Some(i) = iter.next() {
            let glued = matches!(i, Inline::Space | Inline::SoftBreak) && iter.peek().is_some_and(|n| is_glued(n));
            out += if glued { literal(" ") } else { self.inline(i)? };
        }
        Ok(out)
    }

    fn wrapped(&mut self, open: &str, inlines: &[Inline], close: &str) -> Result<Doc> {
        Ok(literal(open) + self.inlines(inlines)? + close)
    }

    fn inline(&mut self, i: &Inline) -> Result<Doc> {
        Ok(match i {
            Inline::Str(s) => {
                let text = if self.special_strings { ascii_punctuation(s).into() } else { Cow::Borrowed(s.as_str()) };
                let mut out = Doc::Empty;
                for (i, line) in text.split('\n').enumerate() {
                    if i > 0 {
                        out += cr();
                    }
                    if line.starts_with(['*', '#', '|']) {
                        out += after_break(ZERO_WIDTH_SPACE);
                    }
                    out += literal(line);
                }
                out
            }
            Inline::Emph(x) => self.wrapped("/", x, "/")?,
            Inline::Underline(x) => self.wrapped("_", x, "_")?,
            Inline::Strong(x) => self.wrapped("*", x, "*")?,
            Inline::Strikeout(x) => self.wrapped("+", x, "+")?,
            Inline::Superscript(x) => self.wrapped("^{", x, "}")?,
            Inline::Subscript(x) => self.wrapped("_{", x, "}")?,
            Inline::Span(Attr(id, classes, kvs), x) if x.is_empty() && classes.is_empty() && kvs.is_empty() => {
                anchor(id)
            }
            Inline::SmallCaps(x) | Inline::Span(_, x) => self.inlines(x)?,
            Inline::Quoted(q, x) => {
                let (open, close) = match q {
                    QuoteType::SingleQuote if self.straight_quotes => ("'", "'"),
                    QuoteType::DoubleQuote if self.straight_quotes => ("\"", "\""),
                    QuoteType::SingleQuote => ("‘", "’"),
                    QuoteType::DoubleQuote => ("“", "”"),
                };
                self.wrapped(open, x, close)?
            }
            Inline::Cite(citations, _) if self.opts.has(ext::CITATIONS) => self.cite(citations)?,
            Inline::Cite(_, x) => self.inlines(x)?,
            Inline::Code(_, code) => {
                let mark = if code.contains('=') && !code.contains('~') { '~' } else { '=' };
                literal(&format!("{mark}{code}{mark}"))
            }
            Inline::Space => space(),
            Inline::SoftBreak if self.opts.wrap == WrapOption::Preserve => cr(),
            Inline::SoftBreak => space(),
            Inline::LineBreak => literal("\\\\") + cr(),
            Inline::Math(MathType::InlineMath, tex) => literal(&format!("\\({tex}\\)")),
            Inline::Math(MathType::DisplayMath, tex) => literal(&format!("\\[{tex}\\]")),
            Inline::RawInline(format, text) => match format.as_str() {
                "latex" | "tex" if text.starts_with("\\begin") => cr() + literal(text) + cr(),
                "org" | "latex" | "tex" => literal(text),
                _ => Doc::Empty,
            },
            Inline::Link(_, x, Target(src, _)) => {
                let target = link_target(src);
                match &x[..] {
                    [Inline::Str(s)] if escape_uri(s) == *src => literal(&format!("[[{target}]]")),
                    _ => {
                        let text = nowrap(self.inlines(x)?).render(None);
                        literal(&format!("[[{target}][{}]]", escape_description(&text)))
                    }
                }
            }
            Inline::Image(_, _, Target(src, _)) => literal(&format!("[[{}]]", link_target(src))),
            Inline::Note(blocks) => {
                self.notes.push(blocks.clone());
                literal(&format!("[fn:{}]", self.notes.len()))
            }
        })
    }
}

fn starts_with_text(blocks: &[Block]) -> bool {
    matches!(blocks.first(), Some(Block::Plain(_) | Block::Para(_)))
}

/// `<<id>>`, a target for links.
fn anchor(id: &str) -> Doc {
    if id.is_empty() {
        Doc::Empty
    } else {
        literal(&format!("<<{id}>>"))
    }
}

fn properties(Attr(id, classes, kvs): &Attr) -> Doc {
    let id = (!id.is_empty()).then(|| ("CUSTOM_ID", id.clone()));
    let classes = (!classes.is_empty()).then(|| ("CLASS", classes.join(" ")));
    let kvs = kvs.iter().map(|(k, v)| (k.as_str(), v.clone()));
    let lines: Vec<Doc> =
        id.into_iter().chain(classes).chain(kvs).map(|(k, v)| literal(&format!(":{k}: {v}"))).collect();
    if lines.is_empty() {
        Doc::Empty
    } else {
        literal(":PROPERTIES:") + cr() + vcat(lines) + cr() + ":END:" + cr()
    }
}

/// `#+attr_html:` line for the attributes of a block of type `name`.
fn html_attributes(Attr(_, classes, kvs): &Attr, name: &str) -> Doc {
    let classes: Vec<&str> = classes.iter().map(String::as_str).filter(|c| *c != name).collect();
    let classes = (!classes.is_empty()).then(|| ("class", classes.join(" ")));
    let mut out = String::new();
    for (k, v) in classes.into_iter().chain(kvs.iter().map(|(k, v)| (k.as_str(), v.clone()))) {
        out.push_str(&format!(" :{k} {v}"));
    }
    if out.is_empty() {
        Doc::Empty
    } else {
        literal(&format!("#+attr_html:{out}"))
    }
}

/// Drops blank space at the end, also after the marker of an empty last item.
fn trim_end(doc: Doc) -> Doc {
    match doc.chomp() {
        Doc::Concat(mut v) if matches!(v.last(), Some(Doc::Text(1, s)) if s == " ") => {
            v.pop();
            hcat(v)
        }
        Doc::Prefixed(p, d) => prefixed(&p, trim_end(*d)),
        d => d,
    }
}

/// Whether all items start with plain text or are tight lists.
fn is_tight(items: &[Vec<Block>]) -> bool {
    items.iter().all(|i| match &i[..] {
        [] | [Block::Plain(_), ..] => true,
        [Block::BulletList(x) | Block::OrderedList(_, x)] => is_tight(x),
        _ => false,
    })
}

/// Whether the last line belongs to plain text, so that no blank line follows.
fn ends_tight(blocks: &[Block]) -> bool {
    match blocks.last() {
        Some(Block::Plain(_)) => true,
        Some(Block::BulletList(items) | Block::OrderedList(_, items)) => items.last().is_some_and(|i| ends_tight(i)),
        Some(Block::DefinitionList(items)) => {
            items.last().and_then(|(_, definitions)| definitions.last()).is_some_and(|d| ends_tight(d))
        }
        _ => false,
    }
}

/// Whether no line may break before `i`.
fn is_glued(i: &Inline) -> bool {
    match i {
        Inline::Note(_) => true,
        Inline::Str(s) => is_list_marker(s),
        _ => false,
    }
}

/// `-`, `1.` or `1)`, which would start a list at the beginning of a line.
fn is_list_marker(s: &str) -> bool {
    let digits = s.trim_end_matches(['.', ')']);
    s == "-" || (s.len() == digits.len() + 1 && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn ascii_punctuation(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\u{2013}' => out.push_str("--"),
            '\u{2014}' => out.push_str("---"),
            '\u{2019}' => out.push('\''),
            '\u{2026}' => out.push_str("..."),
            '\u{ad}' => out.push_str("\\-"),
            c => out.push(c),
        }
    }
    out
}

/// Puts a comma before lines that org would take for headings or keywords.
fn escape_code(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    for (i, line) in code.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let text = line.trim_start_matches([' ', '\t']);
        let marker = text.trim_start_matches(',');
        if marker.starts_with('*') || marker.starts_with("#+") {
            out.push_str(&line[..line.len() - text.len()]);
            out.push(',');
            out.push_str(text);
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Link target with `file:` before relative paths and brackets escaped.
fn link_target(src: &str) -> String {
    let has_scheme = src.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    let is_link = src.is_empty() || has_scheme || ["/", "#", "./", "../"].iter().any(|p| src.starts_with(p));
    let mut out = String::from(if is_link { "" } else { "file:" });
    let mut backslashes = 0;
    for c in src.chars() {
        if c == '[' || c == ']' {
            // Backslashes before a bracket are doubled.
            out.extend(std::iter::repeat_n('\\', backslashes + 1));
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        out.push(c);
    }
    out
}

/// Separates closing brackets from each other and from the end of the link.
fn escape_description(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ']' && chars.peek().is_none() {
            out.push_str(ZERO_WIDTH_SPACE);
        }
        out.push(c);
        if c == ']' && chars.peek() == Some(&']') {
            out.push_str(ZERO_WIDTH_SPACE);
        }
    }
    out
}
