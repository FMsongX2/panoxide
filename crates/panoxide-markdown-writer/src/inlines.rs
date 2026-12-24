//! Inline elements.

use crate::attributes::{breakable_attributes, html_attributes, markua_attributes};
use crate::escape::{list_marker, may_start_list};
use crate::references::link_address;
use crate::writer::{bare_address, is_plain_link, Note, Variant, Writer};
use panoxide_core::ast::{Attr, Block, Citation, CitationMode, Inline, MathType, QuoteType, Target};
use panoxide_core::ext::*;
use panoxide_core::uri::to_ascii_references;
use panoxide_core::util::{is_alnum, stringify};
use panoxide_core::{Result, WrapOption};
use panoxide_layout::{blankline, cr, hcat, hsep, inside, literal, nowrap, space, Doc};
use std::rc::Rc;

fn is_space(i: &Inline) -> bool {
    matches!(i, Inline::Space | Inline::SoftBreak)
}

impl Writer<'_> {
    /// Inlines inside of another element.
    pub fn inlines(&mut self, v: &[Inline]) -> Result<Doc> {
        self.inline_list(v, false)
    }

    /// The contents of a paragraph, where text at the start of a line must
    /// not look like the start of a block.
    pub fn paragraph(&mut self, v: &[Inline]) -> Result<Doc> {
        self.inline_list(v, true)
    }

    fn inline_list(&mut self, mut v: &[Inline], paragraph: bool) -> Result<Doc> {
        let mut out = Doc::Empty;
        if std::mem::take(&mut self.task) {
            if let Some((Inline::Str(s), rest)) = v.split_first() {
                let mark = match s.as_str() {
                    "\u{2610}" | "\u{274F}" => Some("[ ]"),
                    "\u{2612}" | "\u{2713}" => Some("[x]"),
                    _ => None,
                };
                if let (Some(mark), None | Some(Inline::Space | Inline::SoftBreak)) = (mark, rest.first()) {
                    out += literal(mark);
                    v = rest;
                }
            }
        }
        for (i, inline) in v.iter().enumerate() {
            match inline {
                Inline::Str(s) => {
                    let after_math = i > 0 && matches!(v[i - 1], Inline::Math(MathType::InlineMath, _));
                    if after_math && s.starts_with(|c: char| c.is_ascii_digit()) {
                        out += self.raw_inline("html", "<!-- -->");
                    }
                    let line_start = paragraph && (i == 0 || matches!(v[i - 1], Inline::LineBreak));
                    out += self.word(s, v.get(i + 1), line_start);
                }
                Inline::LineBreak if self.in_heading && self.variant != Variant::Commonmark => {
                    out +=
                        if self.escape_spaces && self.variant == Variant::Markdown { literal("\\ ") } else { space() };
                }
                Inline::Space | Inline::SoftBreak => {
                    let before_marker = matches!(&v[i + 1..], [word, next, ..] if is_space(next) && self.single_word(word).is_some_and(|s| self.starts_block(s)));
                    out += if matches!(inline, Inline::SoftBreak)
                        && self.opts.wrap == WrapOption::Preserve
                        && !self.in_heading
                    {
                        cr()
                    } else if self.escape_spaces && self.variant == Variant::Markdown {
                        literal("\\ ")
                    } else if before_marker {
                        // Wrapping here would start a list or quote in the middle of a paragraph.
                        literal(" ")
                    } else {
                        space()
                    };
                }
                Inline::Link(attr, text, target) => {
                    let next = &v[i + 1..];
                    out += self.link(attr, text, target, next)?;
                }
                _ => out += self.inline(inline)?,
            }
        }
        Ok(out)
    }

    /// The text of an inline that is written as a word without any markup.
    fn single_word<'a>(&self, i: &'a Inline) -> Option<&'a str> {
        let contents = match i {
            Inline::Str(s) => return Some(s),
            Inline::Code(_, s) if self.plain() => return Some(s),
            Inline::Emph(v) | Inline::Strong(v) if self.plain() && !self.has(GUTENBERG) => v,
            Inline::Underline(v) | Inline::SmallCaps(v) | Inline::Link(_, v, _) if self.plain() => v,
            Inline::Span(attr, v) if self.plain() || *attr == Attr::default() => v,
            _ => return None,
        };
        match contents.as_slice() {
            [i] => self.single_word(i),
            _ => None,
        }
    }

    /// Whether a word at the start of a line would start a list or quote.
    /// Outside of lists, only the number 1 interrupts a paragraph.
    fn starts_block(&self, s: &str) -> bool {
        let text = self.text(s);
        matches!(text.as_str(), "1." | "1)" | "-" | "+" | "*")
            || text.starts_with('>')
            || (self.in_list && may_start_list(&text))
    }

    fn word(&mut self, s: &str, next: Option<&Inline>, line_start: bool) -> Doc {
        let uppercase;
        let s = if self.uppercase {
            uppercase = s.to_uppercase();
            &uppercase
        } else {
            s
        };
        if line_start && !self.plain() {
            let title_mark = s == "%" && self.has(PANDOC_TITLE_BLOCK) && self.has(ALL_SYMBOLS_ESCAPABLE);
            if self.variant != Variant::Markua && (title_mark || matches!(s, "-" | "+")) {
                return literal(&format!("\\{s}"));
            }
            if next.is_none_or(|n| is_space(n) || matches!(n, Inline::LineBreak)) {
                if let Some((open, end)) = list_marker(s) {
                    // Markua cannot escape the marker and loses it.
                    if self.variant == Variant::Markua {
                        return Doc::Empty;
                    }
                    let paren = if open { "\\(" } else { "" };
                    return literal(&format!("{paren}{}\\{}", &s[usize::from(open)..end], &s[end..]));
                }
            }
        }
        let mut text = self.text(s);
        if text.ends_with('!') && matches!(next, Some(Inline::Link(..) | Inline::Span(..))) {
            text.insert(text.len() - 1, '\\');
        }
        Doc::from(text)
    }

    pub fn inline(&mut self, i: &Inline) -> Result<Doc> {
        Ok(match i {
            Inline::Str(_) | Inline::Space | Inline::SoftBreak | Inline::Link(..) => {
                self.inlines(std::slice::from_ref(i))?
            }
            Inline::Emph(v) => match v.as_slice() {
                [Inline::Emph(v)] => self.inlines(v)?,
                _ => self.emphasis("*", v)?,
            },
            Inline::Strong(v) => self.emphasis("**", v)?,
            Inline::Underline(v) => {
                if self.has(BRACKETED_SPANS) {
                    self.delimited("[", "]{.underline}", v)?
                } else if self.has(NATIVE_SPANS) {
                    inside("<span class=\"underline\">", "</span>", self.inlines(v)?)
                } else if self.raw_html() {
                    inside("<u>", "</u>", self.inlines(v)?)
                } else {
                    self.emphasis("*", v)?
                }
            }
            Inline::Strikeout(v) => {
                if self.has(STRIKEOUT) || self.variant == Variant::Markua {
                    self.delimited("~~", "~~", v)?
                } else if self.raw_html() {
                    inside("<s>", "</s>", self.inlines(v)?)
                } else {
                    self.inlines(v)?
                }
            }
            Inline::Superscript(v) | Inline::Subscript(v) if v.is_empty() => Doc::Empty,
            Inline::Superscript(v) => self.script(v, SUPERSCRIPT, "^", "sup", superscript)?,
            Inline::Subscript(v) => self.script(v, SUBSCRIPT, "~", "sub", subscript)?,
            Inline::SmallCaps(v) => {
                if self.has(BRACKETED_SPANS) {
                    inside("[", "]{.smallcaps}", self.inlines(v)?)
                } else if self.raw_html() {
                    inside("<span class=\"smallcaps\">", "</span>", self.inlines(v)?)
                } else {
                    self.uppercase(v)?
                }
            }
            Inline::Quoted(kind, v) => {
                let straight = self.has(SMART) || self.variant == Variant::Markua;
                let (open, close) = match (kind, straight) {
                    (QuoteType::SingleQuote, true) => ("'", "'"),
                    (QuoteType::DoubleQuote, true) => ("\"", "\""),
                    (QuoteType::SingleQuote, false) => ("\u{2018}", "\u{2019}"),
                    (QuoteType::DoubleQuote, false) => ("\u{201C}", "\u{201D}"),
                };
                let contents = self.inlines(v)?;
                if self.opts.ascii {
                    inside(&to_ascii_references(open), &to_ascii_references(close), contents)
                } else {
                    inside(open, close, contents)
                }
            }
            Inline::Cite(citations, text) => {
                if self.has(CITATIONS) && !citations.is_empty() {
                    self.citation(citations)?
                } else {
                    self.inlines(text)?
                }
            }
            Inline::Code(attr, s) => self.code(attr, s),
            Inline::LineBreak => {
                if matches!(self.variant, Variant::Plain | Variant::Markua) {
                    cr()
                } else if self.has(ESCAPED_LINE_BREAKS) || self.variant == Variant::Commonmark {
                    literal("\\") + cr()
                } else {
                    literal("  ") + cr()
                }
            }
            Inline::Math(kind, tex) => self.math(*kind, tex)?,
            Inline::RawInline(format, s) => self.raw_inline(format, s),
            Inline::Image(attr, alt, target) => self.image(attr, alt, target)?,
            Inline::Note(blocks) => {
                self.notes.push(Rc::new(Note {
                    blocks: blocks.clone(),
                    uppercase: self.uppercase,
                    in_heading: self.in_heading,
                }));
                let n = self.notes_written + self.notes.len();
                literal(&self.note_marker(n))
            }
            Inline::Span(attr, v) => {
                // Parts of a bibliography entry that start on a line of their own.
                let block = attr.1.iter().any(|c| matches!(c.as_str(), "csl-block" | "csl-left-margin" | "csl-indent"));
                let start = if block { cr() } else { Doc::Empty };
                start + self.span(attr, v)?
            }
        })
    }

    pub fn note_marker(&self, n: usize) -> String {
        let prefix = &self.opts.identifier_prefix;
        if self.has(FOOTNOTES) || self.variant == Variant::Markua {
            format!("[^{prefix}{n}]")
        } else {
            format!("[{prefix}{n}]")
        }
    }

    pub fn uppercase(&mut self, v: &[Inline]) -> Result<Doc> {
        let before = std::mem::replace(&mut self.uppercase, true);
        let contents = self.inlines(v);
        self.uppercase = before;
        contents
    }

    /// Delimiters go inside of surrounding spaces. Without contents, nothing is written.
    fn delimited(&mut self, open: &str, close: &str, v: &[Inline]) -> Result<Doc> {
        if v.is_empty() {
            return Ok(Doc::Empty);
        }
        let contents = self.inlines(v)?;
        let blank = |i: &Inline| is_space(i) || matches!(i, Inline::Emph(v) | Inline::Strong(v) if v.is_empty());
        if v.iter().all(blank) && !v.iter().all(is_space) {
            return Ok(contents);
        }
        Ok(inside_of_spaces(open, close, contents))
    }

    fn emphasis(&mut self, delimiter: &str, v: &[Inline]) -> Result<Doc> {
        if !self.plain() {
            return self.delimited(delimiter, delimiter, v);
        }
        match (self.has(GUTENBERG), delimiter) {
            (false, _) => self.inlines(v),
            // Project Gutenberg: _emphasis_ and STRONG EMPHASIS.
            (true, "**") => self.uppercase(v),
            (true, _) => self.delimited("_", "_", v),
        }
    }

    /// A superscript or subscript. Plain text uses the characters given by
    /// `convert` where possible.
    fn script(
        &mut self,
        v: &[Inline],
        ext: panoxide_core::Extension,
        mark: &str,
        tag: &str,
        convert: fn(char) -> Option<char>,
    ) -> Result<Doc> {
        let native = self.has(ext) || self.variant == Variant::Markua;
        let html = !native && self.raw_html();
        let before = self.escape_spaces;
        self.escape_spaces |= native || html;
        let contents = self.inlines(v);
        self.escape_spaces = before;
        let contents = contents?;
        Ok(if native {
            inside_of_spaces(mark, mark, contents)
        } else if html {
            inside(&format!("<{tag}>"), &format!("</{tag}>"), contents)
        } else {
            let text = contents.render(None);
            // Only unformatted subscripts get the right digits.
            let simple =
                |i: &Inline| matches!(i, Inline::Str(_) | Inline::Space | Inline::SoftBreak | Inline::Span(..));
            let convert = if v.iter().all(simple) && !self.opts.ascii { convert } else { superscript };
            match text.chars().map(convert).collect::<Option<String>>() {
                Some(s) => Doc::from(s),
                None => literal(&format!("{}({text})", if mark == "^" { "^" } else { "_" })),
            }
        })
    }

    fn code(&mut self, attr: &Attr, s: &str) -> Doc {
        if self.plain() {
            return literal(s);
        }
        let ticks = "`".repeat(longest_run(s, '`') + 1);
        let pad = if ticks.len() > 1 { " " } else { "" };
        let attributes = if self.variant == Variant::Markua {
            markua_attributes(&self.opts.identifier_prefix, attr, Vec::new())
        } else if !attr.is_empty() && (self.has(INLINE_CODE_ATTRIBUTES) || self.has(ATTRIBUTES)) {
            breakable_attributes(&self.opts.identifier_prefix, attr)
        } else {
            Doc::Empty
        };
        literal(&format!("{ticks}{pad}{s}{pad}{ticks}")) + attributes
    }

    fn math(&mut self, kind: MathType, tex: &str) -> Result<Doc> {
        let display = kind == MathType::DisplayMath;
        let trimmed = tex.trim();
        if self.variant == Variant::Markua {
            return Ok(if display {
                blankline() + literal("{format: latex}\n```") + cr() + literal(tex) + cr() + "```" + blankline()
            } else {
                literal(&format!("`{tex}`$"))
            });
        }
        if !self.plain() {
            if self.has(TEX_MATH_GFM) {
                return Ok(if display {
                    cr() + literal(&format!("``` math\n{trimmed}\n```")) + cr()
                } else {
                    literal(&format!("$`{trimmed}`$"))
                });
            }
            let delimiters = if self.has(TEX_MATH_DOLLARS) {
                Some(if display { ("$$", "$$") } else { ("$", "$") })
            } else if self.has(TEX_MATH_SINGLE_BACKSLASH) {
                Some(if display { ("\\[", "\\]") } else { ("\\(", "\\)") })
            } else if self.has(TEX_MATH_DOUBLE_BACKSLASH) {
                Some(if display { ("\\\\[", "\\\\]") } else { ("\\\\(", "\\\\)") })
            } else {
                None
            };
            if let Some((open, close)) = delimiters {
                return Ok(inside(open, close, literal(if display { tex } else { trimmed })));
            }
        }
        let doc = match panoxide_math::tex_to_inlines(kind, tex) {
            Ok(v) => nowrap(self.inlines(&v)?),
            Err(e) => {
                self.env.warn(format!("Could not convert TeX math {tex}, rendering as TeX:\n{e}"));
                let d = if display { "$$" } else { "$" };
                literal(&self.text(&format!("{d}{tex}{d}")))
            }
        };
        Ok(if display { cr() + doc + cr() } else { doc })
    }

    pub fn raw_inline(&mut self, format: &str, s: &str) -> Doc {
        if self.is_own_format(format) {
            literal(s)
        } else if self.has(RAW_ATTRIBUTE) {
            let ticks = "`".repeat(longest_run(s, '`') + 1);
            literal(&format!("{ticks}{s}{ticks}{{={format}}}"))
        } else if (is_html(format) && self.raw_html()) || (is_tex(format) && self.has(RAW_TEX)) {
            literal(s)
        } else {
            Doc::Empty
        }
    }

    /// Whether raw contents of a format are contents of the output format.
    pub fn is_own_format(&self, format: &str) -> bool {
        match self.variant {
            Variant::Plain => format == "plain",
            Variant::Markua => false,
            Variant::Markdown => format.starts_with("markdown"),
            Variant::Commonmark => matches!(format, "commonmark" | "commonmark_x" | "gfm" | "markdown"),
        }
    }

    fn citation(&mut self, citations: &[Citation]) -> Result<Doc> {
        let first = &citations[0];
        if first.mode != CitationMode::AuthorInText {
            let mut out = Doc::Empty;
            for (i, c) in citations.iter().enumerate() {
                if i > 0 {
                    out += literal("; ");
                }
                out += self.citation_item(c)?;
            }
            return Ok(inside("[", "]", out));
        }
        let mut out = literal(&format!("@{}", citation_key(&first.id)));
        let mut more = self.inlines(&first.suffix)?;
        for (i, c) in citations[1..].iter().enumerate() {
            if i > 0 || !more.is_empty() {
                more += literal("; ");
            }
            more += self.citation_item(c)?;
        }
        if !more.is_empty() {
            out += space() + inside("[", "]", more);
        }
        Ok(out)
    }

    fn citation_item(&mut self, c: &Citation) -> Result<Doc> {
        let prefix = self.inlines(&c.prefix)?;
        let suffix = self.inlines(&c.suffix)?;
        let separate = match c.suffix.first() {
            Some(Inline::Str(s)) => !s.starts_with(|c: char| c.is_ascii_punctuation() && !matches!(c, '[' | '(' | '{')),
            Some(Inline::Space | Inline::SoftBreak) | None => false,
            Some(_) => true,
        };
        let sign = if c.mode == CitationMode::SuppressAuthor { "-@" } else { "@" };
        let key = literal(&format!("{sign}{}", citation_key(&c.id)));
        Ok(prefix.beside(key) + if separate { space() } else { Doc::Empty } + suffix)
    }

    fn link(&mut self, attr: &Attr, text: &[Inline], target: &Target, next: &[Inline]) -> Result<Doc> {
        if self.variant != Variant::Markua && is_plain_link(attr) {
            if let Some(address) = bare_address(text, target) {
                return if self.plain() && !self.opts.ascii {
                    self.inlines(text)
                } else if self.plain() {
                    Ok(literal(address))
                } else {
                    Ok(literal(&format!("<{address}>")))
                };
            }
        }
        if let Some(link) = self.wikilink(attr, text, target) {
            return Ok(link);
        }
        // The definition of a reference link goes without attributes.
        if self.needs_html(attr) && !self.opts.reference_links {
            let link = Inline::Link(attr.clone(), text.to_vec(), target.clone());
            return Ok(literal(&self.html(vec![Block::Plain(vec![link])])?));
        }
        let outer = std::mem::replace(&mut self.full_references, continues_reference(next));
        let contents = self.inlines(text);
        self.full_references = outer;
        let contents = contents?;
        if self.variant == Variant::Markua && bare_address(text, target).is_some() {
            return Ok(self.markua_link(contents, attr, target));
        }
        self.link_to(contents, attr, target, continues_reference(next))
    }

    /// `[[title|url]]` or `[[url|title]]`.
    fn wikilink(&self, attr: &Attr, text: &[Inline], Target(url, _): &Target) -> Option<Doc> {
        let title_first = self.has(WIKILINKS_TITLE_BEFORE_PIPE);
        if !(title_first || self.has(WIKILINKS_TITLE_AFTER_PIPE)) || !attr.1.iter().any(|c| c == "wikilink") {
            return None;
        }
        let title = stringify(text);
        Some(literal(&if title == *url {
            format!("[[{url}]]")
        } else if title_first {
            format!("[[{title}|{url}]]")
        } else {
            format!("[[{url}|{title}]]")
        }))
    }

    fn needs_html(&self, attr: &Attr) -> bool {
        !attr.is_empty() && self.raw_html() && !self.has(LINK_ATTRIBUTES) && !self.has(ATTRIBUTES)
    }

    /// `[contents](target)`, or a reference to a link definition.
    fn link_to(&mut self, contents: Doc, attr: &Attr, target: &Target, continued: bool) -> Result<Doc> {
        let Target(url, title) = target;
        if self.opts.reference_links {
            let text = contents.render(None);
            let label = self.references.label(&text, attr, target);
            if !matches!(self.variant, Variant::Plain | Variant::Markua) {
                let label = if label.to_lowercase() != text.to_lowercase() {
                    format!("[{label}]")
                } else if (self.has(SHORTCUT_REFERENCE_LINKS) || self.variant == Variant::Commonmark) && !continued {
                    String::new()
                } else {
                    "[]".into()
                };
                return Ok(inside("[", "]", contents) + literal(&label));
            }
        }
        if self.plain() {
            return Ok(contents);
        }
        if self.variant == Variant::Markua {
            return Ok(self.markua_link(contents, attr, target));
        }
        let mut s = link_address(url).into_owned();
        if !title.is_empty() {
            s.push_str(&format!(" \"{title}\""));
        }
        let attributes = if attr.is_empty() || !(self.has(LINK_ATTRIBUTES) || self.has(ATTRIBUTES)) {
            Doc::Empty
        } else {
            breakable_attributes(&self.opts.identifier_prefix, attr)
        };
        Ok(inside("[", "]", contents) + literal(&format!("({s})")) + attributes)
    }

    fn markua_link(&self, contents: Doc, attr: &Attr, Target(url, title): &Target) -> Doc {
        let extra = if title.is_empty() { Vec::new() } else { vec![("title", literal(title))] };
        inside("[", "]", contents)
            + literal(&format!("({url})"))
            + markua_attributes(&self.opts.identifier_prefix, attr, extra)
    }

    pub fn image(&mut self, attr: &Attr, alt: &[Inline], target: &Target) -> Result<Doc> {
        let markua_alt = alt;
        let alt = match alt {
            [Inline::Str(s)] if *s == target.0 => &[],
            alt => alt,
        };
        if self.needs_html(attr) {
            let image = Inline::Image(attr.clone(), alt.to_vec(), target.clone());
            return Ok(literal(&self.html(vec![Block::Plain(vec![image])])?));
        }
        if let Some(link) = self.wikilink(attr, alt, target) {
            return Ok(literal("!") + link);
        }
        // The text is written twice, which counts when it contains notes.
        let contents = self.inlines(alt)?;
        let second = self.inlines(if self.variant == Variant::Markua { markua_alt } else { alt })?;
        if self.plain() {
            return Ok(inside("[", "]", self.link_to(contents, attr, target, false)?));
        }
        if self.variant == Variant::Markua {
            if self.opts.reference_links {
                // Defined, but not used.
                self.references.label(&contents.render(None), attr, target);
            }
            // Lines are filled as if the text stood alone.
            let width = (self.opts.wrap == WrapOption::Auto).then_some(self.opts.columns);
            let mut extra = vec![("alt", literal(&second.render(width))), ("title", literal(&target.1))];
            extra.retain(|(_, v)| !v.is_empty());
            return Ok(cr()
                + markua_attributes(&self.opts.identifier_prefix, attr, extra)
                + cr()
                + literal(&format!("![]({})", target.0))
                + cr());
        }
        Ok(literal("!") + self.link_to(contents, attr, target, self.full_references)?)
    }

    fn span(&mut self, attr: &Attr, v: &[Inline]) -> Result<Doc> {
        let Attr(id, classes, kvs) = attr;
        if self.variant == Variant::Markua {
            return Ok(
                inside("`", "`", self.inlines(v)?) + markua_attributes(&self.opts.identifier_prefix, attr, Vec::new())
            );
        }
        if classes.first().is_some_and(|c| c == "emoji") {
            if let (true, Some((_, name))) = (self.has(EMOJI), kvs.iter().find(|(k, _)| k == "data-emoji")) {
                return Ok(literal(&format!(":{name}:")));
            }
            return self.inlines(v);
        }
        let contents = self.inlines(v)?;
        Ok(if attr.is_empty() || self.plain() {
            contents
        } else if self.has(MARK) && id.is_empty() && kvs.is_empty() && *classes == ["mark"] {
            inside("==", "==", contents)
        } else if self.has(BRACKETED_SPANS) {
            inside("[", "]", contents) + breakable_attributes(&self.opts.identifier_prefix, attr)
        } else if self.raw_html() || self.has(NATIVE_SPANS) {
            literal("<span ") + hsep(html_attributes(attr)) + ">" + contents + "</span>"
        } else {
            contents
        })
    }
}

/// Whether the text has a line break, also in its notes.
pub fn has_line_break(v: &[Inline]) -> bool {
    v.iter().any(|i| match i {
        Inline::LineBreak => true,
        Inline::Emph(v)
        | Inline::Underline(v)
        | Inline::Strong(v)
        | Inline::Strikeout(v)
        | Inline::Superscript(v)
        | Inline::Subscript(v)
        | Inline::SmallCaps(v)
        | Inline::Quoted(_, v)
        | Inline::Cite(_, v)
        | Inline::Link(_, v, _)
        | Inline::Image(_, v, _)
        | Inline::Span(_, v) => has_line_break(v),
        Inline::Note(bs) => blocks_have_line_break(bs),
        _ => false,
    })
}

fn blocks_have_line_break(bs: &[Block]) -> bool {
    bs.iter().any(|b| match b {
        Block::Plain(v) | Block::Para(v) | Block::Header(_, _, v) => has_line_break(v),
        Block::LineBlock(lines) => lines.iter().any(|v| has_line_break(v)),
        Block::BlockQuote(bs) | Block::Div(_, bs) | Block::Figure(_, _, bs) => blocks_have_line_break(bs),
        Block::BulletList(items) | Block::OrderedList(_, items) => items.iter().any(|i| blocks_have_line_break(i)),
        Block::DefinitionList(items) => {
            items.iter().any(|(term, ds)| has_line_break(term) || ds.iter().any(|d| blocks_have_line_break(d)))
        }
        _ => false,
    })
}

/// `doc` between delimiters, with line breaks and spaces at its edges outside of them.
fn inside_of_spaces(open: &str, close: &str, doc: Doc) -> Doc {
    let is_edge = |d: &Doc| matches!(d, Doc::BreakingSpace | Doc::CarriageReturn | Doc::NewLine | Doc::BlankLines(_));
    let mut parts = match doc {
        Doc::Concat(parts) => parts,
        doc => vec![doc],
    };
    let start = parts.iter().take_while(|d| is_edge(d)).count();
    let end = parts.iter().rposition(|d| !is_edge(d)).map_or(start, |i| i + 1);
    let after = hcat(parts.drain(end..));
    let contents = hcat(parts.drain(start..));
    hcat(parts) + inside(open, close, contents) + after
}

/// Whether what follows a shortcut reference `[label]` would change its meaning.
fn continues_reference(next: &[Inline]) -> bool {
    match next {
        [Inline::Space | Inline::SoftBreak | Inline::LineBreak, i, ..] => match i {
            Inline::Link(..) | Inline::Cite(..) => true,
            Inline::Str(s) | Inline::RawInline(_, s) => s.starts_with('['),
            _ => false,
        },
        [Inline::Link(..) | Inline::Cite(..), ..] => true,
        [Inline::Str(s) | Inline::RawInline(_, s), ..] => s.starts_with(['[', '(', ':']),
        _ => false,
    }
}

/// A citation key, in braces if a reader would not take all of it as key.
/// Single punctuation characters may join letters and digits, slashes in any number.
fn citation_key(id: &str) -> String {
    let mut joined = false;
    let mut prev = None;
    for c in id.chars() {
        joined = is_alnum(c) || c == '_';
        let after_word = prev.is_some_and(|p| is_alnum(p) || p == '_');
        let ok = joined
            || (after_word && matches!(c, ':' | '.' | '#' | '$' | '%' | '&' | '-' | '+' | '?' | '<' | '>' | '~' | '/'))
            || (c == '/' && matches!(prev, Some('/' | ':')));
        if !ok {
            joined = false;
            break;
        }
        prev = Some(c);
    }
    if joined || id == "*" {
        id.to_string()
    } else {
        format!("{{{id}}}")
    }
}

/// Length of the longest run of `c`.
pub fn longest_run(s: &str, c: char) -> usize {
    s.split(|x| x != c).map(str::len).max().unwrap_or(0)
}

pub fn is_html(format: &str) -> bool {
    matches!(format, "html" | "html4" | "html5" | "s5" | "slidy" | "slideous" | "dzslides" | "revealjs")
}

pub fn is_tex(format: &str) -> bool {
    matches!(format, "tex" | "latex" | "beamer")
}

fn superscript(c: char) -> Option<char> {
    Some(match c {
        '1' => '\u{00B9}',
        '2' => '\u{00B2}',
        '3' => '\u{00B3}',
        '+' => '\u{207A}',
        '-' | '\u{2212}' => '\u{207B}',
        '=' => '\u{207C}',
        '(' => '\u{207D}',
        ')' => '\u{207E}',
        '0'..='9' => char::from_u32(0x2070 + c as u32 - '0' as u32)?,
        c if c.is_whitespace() => c,
        _ => return None,
    })
}

fn subscript(c: char) -> Option<char> {
    Some(match c {
        '+' => '\u{208A}',
        '-' | '\u{2212}' => '\u{208B}',
        '=' => '\u{208C}',
        '(' => '\u{208D}',
        ')' => '\u{208E}',
        '0'..='9' => char::from_u32(0x2080 + c as u32 - '0' as u32)?,
        c if c.is_whitespace() => c,
        _ => return None,
    })
}
