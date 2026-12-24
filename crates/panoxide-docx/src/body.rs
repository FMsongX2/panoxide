//! Blocks and inlines as WordprocessingML.

use crate::image::Images;
use crate::numbering::{Marker, CONTINUATION};
use crate::styles::{Kind, Styles};
use crate::xml::{escape, escape_into, is_xml_char, val};
use panoxide_core::ast::*;
use panoxide_core::sha1::sha1_hex;
use panoxide_core::translations::{term, Term};
use panoxide_core::util::is_alnum;
use panoxide_core::walk::{walk_doc, Visitor};
use panoxide_core::{ext, Env, Highlighting, Result, TopLevelDivision, WriterOptions};
use std::collections::BTreeMap;
use std::fmt::Write;

/// Run properties in schema order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum RunProp {
    Bold,
    BoldComplex,
    Italic,
    ItalicComplex,
    SmallCaps,
    Strike,
    Highlight,
    Underline,
    VertAlign,
}

/// Formatting in effect at the current position.
#[derive(Debug, Clone, Default)]
pub(crate) struct Context {
    /// Identifier of the character style.
    char_style: Option<String>,
    /// Newest last.
    run_props: Vec<(RunProp, &'static str)>,
    pub rtl: bool,
    pub lang: Option<String>,
    /// Identifier of the style of ordinary paragraphs, if it is not the default.
    pub para_style: Option<String>,
    /// Alignments from enclosing cells and figures, newest last.
    pub align: Vec<&'static str>,
    pub hanging_indent: bool,
    /// Element for the spacing of bibliographies.
    spacing: Option<String>,
    deleted: bool,
    in_note: bool,
    /// Nesting level of the current list.
    pub list_level: Option<usize>,
    /// Number of the current list.
    list_number: usize,
    /// Inside of a list, where `Plain` blocks are set in the style "Compact".
    in_list: bool,
    /// In the caption of a figure, whose style applies to `Plain` blocks everywhere.
    /// Rendered `<w:rPr>` for text runs.
    run_cache: String,
}

impl Context {
    pub fn refresh(&mut self) {
        let mut s = String::new();
        if let Some(c) = &self.char_style {
            s += &val("rStyle", c);
        }
        let mut props: Vec<_> = self.run_props.iter().rev().collect();
        props.sort_by_key(|p| p.0);
        props.iter().for_each(|p| s += p.1);
        if self.rtl {
            s += "<w:rtl />";
        }
        if let Some(l) = &self.lang {
            s += &val("lang", l);
        }
        self.run_cache = if s.is_empty() { s } else { format!("<w:rPr>{s}</w:rPr>") };
    }
}

/// A block-level element of the output.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Part {
    Paragraph(String),
    Table(String),
    BookmarkStart(String),
    BookmarkEnd(String),
    /// XML from the document itself.
    Raw(String),
}

impl Part {
    pub fn xml(&self) -> &str {
        match self {
            Part::Paragraph(s) | Part::Table(s) | Part::BookmarkStart(s) | Part::BookmarkEnd(s) | Part::Raw(s) => s,
        }
    }
}

/// The parts on lines of their own.
pub(crate) fn lines(parts: &[Part]) -> String {
    let mut s = String::with_capacity(parts.iter().map(|p| p.xml().len() + 1).sum());
    for p in parts {
        if !s.is_empty() && !s.ends_with('\n') {
            s.push('\n');
        }
        s.push_str(p.xml());
    }
    s
}

pub(crate) struct Writer<'a> {
    pub opts: &'a WriterOptions,
    pub env: &'a mut Env,
    pub styles: Styles,
    pub ctx: Context,
    /// Last number used for bookmarks, notes, pictures and relationships.
    pub last_id: i64,
    insertions: i64,
    deletions: i64,
    /// The marker of the current list item has not been used by a paragraph yet.
    pub marker_pending: bool,
    /// Inside of a table. Text after a nested table does not count.
    pub in_table: bool,
    /// The next paragraph starts a run of body text.
    pub first_para: bool,
    pub lists: Vec<Marker>,
    pub notes: Vec<String>,
    /// Attributes and text of comments.
    pub comments: Vec<(String, Vec<Inline>)>,
    /// Relationship identifiers of external links.
    pub links: BTreeMap<String, String>,
    pub images: Images,
    pub lang: Option<String>,
    pub tables: usize,
    pub figures: usize,
    sections: usize,
    /// Section properties inserted before parts and chapters.
    pub section_break: Option<String>,
    /// Width of the text area in points.
    pub text_width: f64,
}

const HIGHLIGHT: &str = "<w:highlight w:val=\"yellow\" />";
const RULE: &str = "<w:p><w:r><w:pict><v:rect style=\"width:0;height:1.5pt\" o:hralign=\"center\" o:hrstd=\"t\" o:hr=\"t\" /></w:pict></w:r></w:p>";

impl<'a> Writer<'a> {
    pub fn new(opts: &'a WriterOptions, env: &'a mut Env, styles: Styles, images: Images, last_id: i64) -> Self {
        let mut ctx = Context::default();
        ctx.refresh();
        Writer {
            opts,
            env,
            styles,
            ctx,
            last_id,
            insertions: 0,
            deletions: 0,
            marker_pending: false,
            in_table: false,
            first_para: true,
            lists: vec![Marker::None],
            notes: Vec::new(),
            comments: Vec::new(),
            links: BTreeMap::new(),
            images,
            lang: None,
            tables: 0,
            figures: 0,
            sections: 0,
            section_break: None,
            text_width: 420.0,
        }
    }

    pub fn next_id(&mut self) -> i64 {
        self.last_id += 1;
        self.last_id
    }

    /// Runs `f` with a changed context.
    pub fn scoped<T>(&mut self, change: impl FnOnce(&mut Context), f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.ctx.clone();
        change(&mut self.ctx);
        self.ctx.refresh();
        let r = f(self);
        self.ctx = saved;
        r
    }

    fn with_props<T>(&mut self, props: &[(RunProp, &'static str)], f: impl FnOnce(&mut Self) -> T) -> T {
        let n = self.ctx.run_props.len();
        self.ctx.run_props.extend(props.iter().rev());
        self.ctx.refresh();
        let r = f(self);
        self.ctx.run_props.truncate(n);
        self.ctx.refresh();
        r
    }

    // ------------------------------------------------------------ blocks

    /// Elements for `blocks`, each a separate string.
    pub fn blocks(&mut self, blocks: &[Block], out: &mut Vec<Part>) -> Result<()> {
        let visible = |b: &&Block| match b {
            Block::RawBlock(f, _) => f == "openxml",
            _ => true,
        };
        let mut it = blocks.iter().filter(visible).peekable();
        while let Some(b) = it.next() {
            self.block(b, out)?;
            // Word would join adjacent tables.
            if matches!(b, Block::Table(..)) && matches!(it.peek(), Some(Block::Table(..))) {
                out.push(Part::Paragraph("<w:p />".into()));
            }
        }
        Ok(())
    }

    /// Like [`Writer::blocks`], as one string.
    pub fn nested(&mut self, blocks: &[Block]) -> Result<String> {
        let mut out = Vec::new();
        self.blocks(blocks, &mut out)?;
        Ok(out.iter().map(Part::xml).collect())
    }

    fn block(&mut self, b: &Block, out: &mut Vec<Part>) -> Result<()> {
        match b {
            Block::Plain(v) => self.para(v, true, out),
            Block::Para(v) => self.para(v, false, out),
            Block::LineBlock(lines) => {
                let mut v = Vec::new();
                for (i, l) in lines.iter().enumerate() {
                    if i > 0 {
                        v.push(Inline::LineBreak);
                    }
                    v.extend(l.iter().cloned());
                }
                self.para(&v, false, out)
            }
            Block::RawBlock(f, s) => {
                if f == "openxml" {
                    out.push(Part::Raw(s.clone()));
                }
                Ok(())
            }
            Block::HorizontalRule => {
                out.push(Part::Paragraph(RULE.into()));
                self.first_para = true;
                Ok(())
            }
            Block::CodeBlock(attr, s) => {
                let style = self.styles.id(Kind::Paragraph, "Source Code");
                let props = self.para_props(&style, false);
                let runs = self.code(attr, s);
                self.bookmarked(&attr.0, out, |_, out| {
                    out.push(Part::Paragraph(format!("<w:p>{props}{runs}</w:p>")));
                    Ok(())
                })?;
                self.first_para = true;
                Ok(())
            }
            Block::BlockQuote(bs) => {
                let quote = if self.ctx.in_note { "Footnote Block Text" } else { "Block Text" };
                let style = self.styles.id(Kind::Paragraph, quote);
                self.scoped(|c| c.para_style = Some(style), |w| w.blocks(bs, out))?;
                self.first_para = true;
                Ok(())
            }
            Block::Header(level, attr, v) => self.heading(*level, attr, &attr.0, v, out),
            Block::Div(attr, bs) => self.div(attr, bs, out),
            Block::BulletList(items) => {
                if items.is_empty() {
                    return Ok(());
                }
                match task_items(items) {
                    Some(tasks) => {
                        for (checked, item) in tasks {
                            self.lists.push(Marker::Task { checked });
                            self.list_item(self.lists.len() - 1, &item, out)?;
                        }
                        self.first_para = true;
                        Ok(())
                    }
                    None => self.list(Marker::Bullet, items, out),
                }
            }
            Block::OrderedList(ListAttributes(start, style, delim), items) => {
                self.list(Marker::Number(*style, *delim, *start), items, out)
            }
            Block::DefinitionList(items) => {
                let term = self.styles.id(Kind::Paragraph, "Definition Term");
                let definition = self.styles.id(Kind::Paragraph, "Definition");
                for (t, defs) in items {
                    self.scoped(|c| c.para_style = Some(term.clone()), |w| w.para(t, false, out))?;
                    for d in defs {
                        self.scoped(|c| c.para_style = Some(definition.clone()), |w| w.blocks(d, out))?;
                    }
                }
                self.first_para = true;
                Ok(())
            }
            Block::Table(attr, ..) => {
                let table = b.as_table().expect("a table");
                self.bookmarked(&attr.0, out, |w, out| w.table(&table, out))
            }
            Block::Figure(attr, caption, bs) => {
                self.bookmarked(&attr.0, out, |w, out| w.figure(attr, caption, bs, out))
            }
        }
    }

    /// Surrounds what `f` writes with a bookmark unless `id` is empty.
    fn bookmarked(
        &mut self,
        id: &str,
        out: &mut Vec<Part>,
        f: impl FnOnce(&mut Self, &mut Vec<Part>) -> Result<()>,
    ) -> Result<()> {
        if id.is_empty() {
            return f(self, out);
        }
        let at = out.len();
        out.push(Part::BookmarkStart(String::new()));
        f(self, out)?;
        let (start, end) = self.bookmark(id);
        out[at] = Part::BookmarkStart(start);
        out.push(Part::BookmarkEnd(end));
        Ok(())
    }

    pub fn bookmark(&mut self, id: &str) -> (String, String) {
        bookmark_tags(self.next_id(), &bookmark_name(id))
    }

    fn list(&mut self, marker: Marker, items: &[Vec<Block>], out: &mut Vec<Part>) -> Result<()> {
        // All example lists of a document are numbered through.
        let is_example = |m: &Marker| matches!(m, Marker::Number(ListNumberStyle::Example, ..));
        let list = match self.lists.iter().position(|m| is_example(&marker) && is_example(m)) {
            Some(list) => list,
            None => {
                self.lists.push(marker);
                self.lists.len() - 1
            }
        };
        for item in items {
            self.list_item(list, item, out)?;
        }
        self.first_para = true;
        Ok(())
    }

    fn list_item(&mut self, list: usize, item: &[Block], out: &mut Vec<Part>) -> Result<()> {
        let c = &mut self.ctx;
        let saved = (c.list_level, c.list_number, c.in_list);
        self.marker_pending = true;
        self.ctx.list_level = Some(self.ctx.list_level.map_or(0, |l| l + 1));
        self.ctx.list_number = CONTINUATION + list;
        self.ctx.in_list = true;
        self.first_para = true;
        if matches!(item.first(), Some(Block::BulletList(_) | Block::OrderedList(..))) {
            // Without a paragraph of its own, the item would have no marker.
            self.simple_para(&[], true, out)?;
        }
        let r = self.blocks(item, out);
        let c = &mut self.ctx;
        (c.list_level, c.list_number, c.in_list) = saved;
        r
    }

    fn div(&mut self, Attr(id, classes, kvs): &Attr, bs: &[Block], out: &mut Vec<Part>) -> Result<()> {
        // The identifier of a section belongs to its heading.
        let is_section = classes.first().is_some_and(|c| c == "section");
        let heading = match bs {
            [Block::Header(level, attr, title), ..] if is_section && (attr.0.is_empty() || attr.0 == *id) => {
                Some((level, attr, title))
            }
            _ => None,
        };
        let has = |c: &str| classes.iter().any(|x| x == c);
        let style = match attribute(kvs, "custom-style") {
            Some(name) => Some(self.styles.custom_id(Kind::Paragraph, name)),
            None if id == "refs" && heading.is_none() => Some(self.styles.id(Kind::Paragraph, "Bibliography")),
            None => None,
        };
        let bibliography = (id == "refs" && heading.is_none()) || has("csl-bib-body");
        let hanging = bibliography && has("hanging-indent");
        let spacing = if bibliography { bibliography_spacing(kvs) } else { None };
        let lang = attribute(kvs, "lang").map(str::to_string);
        let rtl = direction(kvs);
        let first = std::mem::replace(&mut self.first_para, true);
        let r = self.scoped(
            |c| {
                c.para_style = style.or(c.para_style.take());
                c.lang = lang.or(c.lang.take());
                c.rtl = rtl.unwrap_or(c.rtl);
                c.hanging_indent |= hanging;
                c.spacing = spacing.or(c.spacing.take());
            },
            |w| match heading {
                Some((level, attr, title)) => {
                    w.heading(*level, attr, id, title, out)?;
                    w.blocks(&bs[1..], out)
                }
                None => w.bookmarked(id, out, |w, out| w.blocks(bs, out)),
            },
        );
        self.first_para = first || has("math");
        r
    }

    fn heading(&mut self, level: i64, attr: &Attr, id: &str, title: &[Inline], out: &mut Vec<Part>) -> Result<()> {
        let top = if self.opts.top_level_division == TopLevelDivision::Part { 2 } else { 1 };
        if level <= top {
            self.sections += 1;
            if self.sections > 1 {
                if let Some(s) = &self.section_break {
                    out.push(Part::Paragraph(format!("<w:p><w:pPr>{s}</w:pPr></w:p>")));
                }
            }
        }
        let style = self.styles.id(Kind::Paragraph, &format!("Heading {level}"));
        let props = self.para_props(&style, false);
        let mut runs = String::new();
        if self.opts.number_sections {
            if let Some(n) = attribute(&attr.2, "number") {
                let style = self.styles.id(Kind::Character, "Section Number");
                self.with_char_style(style, |w| w.text_run(n, &mut runs));
                runs += "<w:r><w:tab /></w:r>";
            }
        }
        self.inlines(title, &mut runs)?;
        if !id.is_empty() {
            let (start, end) = self.bookmark(id);
            runs = start + &runs + &end;
        }
        out.push(Part::Paragraph(format!("<w:p>{props}{runs}</w:p>")));
        self.first_para = true;
        Ok(())
    }

    /// `<w:pPr>` of the next paragraph. The first one in a list item gets its marker.
    pub fn para_props(&mut self, style: &str, unnumbered: bool) -> String {
        let marker = std::mem::take(&mut self.marker_pending);
        let mut s = format!("<w:pPr>{}", val("pStyle", style));
        if let Some(level) = self.ctx.list_level {
            if !unnumbered {
                let _ = write!(
                    s,
                    "<w:numPr><w:ilvl w:val=\"{level}\" /><w:numId w:val=\"{}\" /></w:numPr>",
                    if marker { self.ctx.list_number } else { CONTINUATION }
                );
            }
        }
        if self.ctx.rtl {
            s += "<w:bidi />";
        }
        s += self.ctx.spacing.as_deref().unwrap_or_default();
        if self.ctx.hanging_indent {
            s += "<w:ind w:left=\"720\" w:hanging=\"720\" />";
        }
        for a in self.ctx.align.iter().rev() {
            s += &val("jc", a);
        }
        s + "</w:pPr>"
    }

    /// Highlighted lines of code. Numbered code counts as highlighted even
    /// without a language.
    fn tokens(&mut self, attr: &Attr, s: &str) -> Option<Vec<panoxide_highlight::SourceLine>> {
        match panoxide_highlight::try_tokenize(attr, s) {
            Ok(Some(lines)) => Some(lines),
            Ok(None) => attr
                .1
                .iter()
                .any(|c| matches!(c.as_str(), "numberLines" | "number-lines"))
                .then(|| s.lines().map(|l| vec![(panoxide_highlight::TokenType::Normal, l.to_string())]).collect()),
            Err(e) => {
                self.env.warn(format!("Could not highlight code block:\n{e}"));
                None
            }
        }
    }

    fn para(&mut self, v: &[Inline], plain: bool, out: &mut Vec<Part>) -> Result<()> {
        if v.is_empty() && !self.opts.has(ext::EMPTY_PARAGRAPHS) {
            return Ok(());
        }
        self.simple_para(v, plain, out)
    }

    fn simple_para(&mut self, v: &[Inline], plain: bool, out: &mut Vec<Part>) -> Result<()> {
        let first = std::mem::take(&mut self.first_para);
        let style = if plain && (self.ctx.in_list || self.in_table) {
            self.styles.id(Kind::Paragraph, "Compact")
        } else if let Some(s) = &self.ctx.para_style {
            s.clone()
        } else {
            self.styles.id(Kind::Paragraph, if first { "First Paragraph" } else { "Body Text" })
        };
        let unnumbered = matches!(v, [i] if is_display_math(i));
        let props = self.para_props(&style, unnumbered);
        let mut runs = String::new();
        self.inlines(v, &mut runs)?;
        if matches!(v, [Inline::Math(MathType::InlineMath, _)]) {
            // Word displays a formula that is alone in its paragraph.
            self.text_run("\u{200B}", &mut runs);
        }
        out.push(Part::Paragraph(format!("<w:p>{props}{runs}</w:p>")));
        Ok(())
    }

    /// Caption paragraphs in the given style, starting with `label` (see
    /// [`Writer::caption_label`]).
    pub fn caption(&mut self, style: &str, blocks: &[Block], label: Option<String>) -> Result<Vec<Part>> {
        let style = self.styles.id(Kind::Paragraph, style);
        let mut out = Vec::new();
        let labelled;
        let blocks = match label {
            None => blocks,
            Some(xml) => {
                let label = Inline::RawInline("openxml".into(), xml);
                let mut all = blocks.to_vec();
                match all.first_mut() {
                    Some(Block::Plain(v) | Block::Para(v)) => {
                        v.splice(..0, [label, Inline::Str(": ".into())]);
                    }
                    _ => all.insert(0, Block::Para(vec![label])),
                }
                labelled = all;
                &labelled
            }
        };
        self.scoped(|c| c.para_style = Some(style), |w| w.blocks(blocks, &mut out))?;
        Ok(out)
    }

    /// `Table 1` as a field inside of a bookmark, for cross references.
    pub fn caption_label(&mut self, kind: Term, number: usize, bookmark: &str) -> String {
        let (start, end) = self.bookmark(bookmark);
        let mut out = start;
        let label = format!("{}\u{A0}", self.term(kind));
        self.text_run(&label, &mut out);
        let _ = write!(
            out,
            "<w:fldSimple w:instr=\"SEQ {kind:?} \\* ARABIC \"><w:r><w:t>{number}</w:t></w:r></w:fldSimple>{end}"
        );
        out
    }

    // ------------------------------------------------------------ inlines

    /// Runs for `v`, appended to `out`.
    pub fn inlines(&mut self, v: &[Inline], out: &mut String) -> Result<()> {
        self.inlines_between("", v, "", out)
    }

    /// Like [`Writer::inlines`], with text joined to both ends. Neighbouring
    /// words separated by single spaces form one run.
    fn inlines_between(&mut self, before: &str, v: &[Inline], after: &str, out: &mut String) -> Result<()> {
        // `None` when the last inline was not a string.
        let mut text: Option<String> = (!before.is_empty()).then(|| before.to_string());
        let mut i = 0;
        while i < v.len() {
            match (&v[i], &mut text) {
                (Inline::Str(s), Some(t)) => t.push_str(s),
                (Inline::Str(s), None) => text = Some(s.clone()),
                (Inline::Space, Some(t)) if matches!(v.get(i + 1), Some(Inline::Str(_))) => t.push(' '),
                (Inline::Space, Some(t)) if i + 1 == v.len() && !after.is_empty() => t.push(' '),
                (inline, _) => {
                    if let Some(t) = text.take() {
                        self.text_run(&t, out);
                    }
                    self.inline(inline, out)?;
                    if is_span(inline, "csl-left-margin")
                        && v.get(i + 1).is_some_and(|n| is_span(n, "csl-right-inline"))
                    {
                        self.text_run("\t", out);
                    }
                }
            }
            i += 1;
        }
        match text {
            Some(mut t) => {
                t.push_str(after);
                self.text_run(&t, out);
            }
            None if !after.is_empty() => self.text_run(after, out),
            None => {}
        }
        Ok(())
    }

    /// Runs with the current formatting; soft hyphens become elements.
    pub fn text_run(&self, s: &str, out: &mut String) {
        for (i, part) in s.split('\u{AD}').enumerate() {
            if i > 0 {
                let _ = write!(out, "<w:r>{}<w:softHyphen /></w:r>", self.ctx.run_cache);
            }
            if part.is_empty() {
                continue;
            }
            for (cjk, part) in split_cjk(part) {
                self.plain_run(part, cjk, out);
            }
        }
    }

    fn plain_run(&self, part: &str, cjk: bool, out: &mut String) {
        const HINT: &str = "<w:rFonts w:hint=\"eastAsia\" />";
        let tag = if self.ctx.deleted { "delText" } else { "t" };
        out.push_str("<w:r>");
        match (cjk, &self.ctx.run_cache[..]) {
            (false, props) => out.push_str(props),
            (true, "") => {
                let _ = write!(out, "<w:rPr>{HINT}</w:rPr>");
            }
            (true, props) => {
                // The font follows the character style.
                let at = if self.ctx.char_style.is_some() { props.find("/>").map_or(7, |i| i + 2) } else { 7 };
                let _ = write!(out, "{}{HINT}{}", &props[..at], &props[at..]);
            }
        }
        let _ = write!(out, "<w:{tag} xml:space=\"preserve\">");
        if part.chars().all(is_xml_char) {
            escape_into(part, out);
        } else {
            escape_into(&part.chars().filter(|&c| is_xml_char(c)).collect::<String>(), out);
        }
        let _ = write!(out, "</w:{tag}></w:r>");
    }

    fn with_char_style<T>(&mut self, id: String, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.ctx.char_style.replace(id);
        self.ctx.refresh();
        let r = f(self);
        self.ctx.char_style = saved;
        self.ctx.refresh();
        r
    }

    fn code(&mut self, attr: &Attr, s: &str) -> String {
        const BREAK: &str = "<w:r><w:br /></w:r>";
        let mut out = String::new();
        let tokens = match &self.opts.highlighting {
            Highlighting::None | Highlighting::Idiomatic => None,
            Highlighting::Style(_) => self.tokens(attr, s),
        };
        if let Some(lines) = tokens {
            for (i, line) in lines.iter().enumerate() {
                if i > 0 {
                    out += BREAK;
                }
                for (token, text) in line {
                    // Tokens have no other properties than their style.
                    let id = self.styles.id(Kind::Character, &crate::styles::token_style(*token));
                    let _ = write!(
                        out,
                        "<w:r><w:rPr>{}</w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                        val("rStyle", &id),
                        escape(text)
                    );
                }
            }
            return out;
        }
        let id = self.styles.id(Kind::Character, "Verbatim Char");
        self.with_char_style(id, |w| {
            for (i, line) in s.lines().enumerate() {
                if i > 0 {
                    out += BREAK;
                }
                if !line.is_empty() {
                    w.text_run(line, &mut out);
                }
            }
        });
        out
    }

    fn inline(&mut self, i: &Inline, out: &mut String) -> Result<()> {
        use RunProp::*;
        match i {
            Inline::Str(s) => {
                self.text_run(s, out);
                Ok(())
            }
            Inline::Space | Inline::SoftBreak => {
                self.text_run(" ", out);
                Ok(())
            }
            Inline::LineBreak => {
                out.push_str("<w:r><w:br /></w:r>");
                Ok(())
            }
            Inline::Emph(v) => {
                let p = [(Italic, "<w:i />"), (ItalicComplex, "<w:iCs />")];
                self.with_props(&p, |w| w.inlines(v, out))
            }
            Inline::Strong(v) => {
                let p = [(Bold, "<w:b />"), (BoldComplex, "<w:bCs />")];
                self.with_props(&p, |w| w.inlines(v, out))
            }
            Inline::Underline(v) => self.with_props(&[(Underline, "<w:u w:val=\"single\" />")], |w| w.inlines(v, out)),
            Inline::Strikeout(v) => self.with_props(&[(Strike, "<w:strike />")], |w| w.inlines(v, out)),
            Inline::Superscript(v) => {
                self.with_props(&[(VertAlign, "<w:vertAlign w:val=\"superscript\" />")], |w| w.inlines(v, out))
            }
            Inline::Subscript(v) => {
                self.with_props(&[(VertAlign, "<w:vertAlign w:val=\"subscript\" />")], |w| w.inlines(v, out))
            }
            Inline::SmallCaps(v) => self.with_props(&[(SmallCaps, "<w:smallCaps />")], |w| w.inlines(v, out)),
            Inline::Quoted(q, v) => {
                let (open, close) = match q {
                    QuoteType::SingleQuote => ("\u{2018}", "\u{2019}"),
                    QuoteType::DoubleQuote => ("\u{201C}", "\u{201D}"),
                };
                self.inlines_between(open, v, close, out)
            }
            Inline::Cite(_, v) => self.inlines(v, out),
            Inline::Code(attr, s) => {
                let runs = self.code(attr, s);
                out.push_str(&runs);
                Ok(())
            }
            Inline::Math(kind, tex) => {
                self.math(*kind, tex, out);
                Ok(())
            }
            Inline::RawInline(f, s) => {
                if f == "openxml" {
                    out.push_str(s);
                }
                Ok(())
            }
            Inline::Link(_, v, Target(url, title)) => {
                let id = self.styles.id(Kind::Character, "Hyperlink");
                let mut runs = String::new();
                self.with_char_style(id, |w| w.inlines(v, &mut runs))?;
                let target = match url.strip_prefix('#') {
                    Some(anchor) => format!("w:anchor=\"{}\"", escape(&bookmark_name(anchor))),
                    None => format!("r:id=\"{}\"", self.link_id(url)),
                };
                let tip = if title.is_empty() { String::new() } else { format!(" w:tooltip=\"{}\"", escape(title)) };
                if runs.is_empty() && !has_raw(v) {
                    let _ = write!(out, "<w:hyperlink {target}{tip} />");
                } else {
                    let _ = write!(out, "<w:hyperlink {target}{tip}>{runs}</w:hyperlink>");
                }
                Ok(())
            }
            Inline::Image(attr, alt, Target(src, title)) => self.image(attr, alt, src, title, out),
            Inline::Note(bs) => self.note(bs, out),
            Inline::Span(attr, v) => self.span(attr, v, out),
        }
    }

    fn link_id(&mut self, url: &str) -> String {
        if let Some(id) = self.links.get(url) {
            return id.clone();
        }
        let id = format!("rId{}", self.next_id());
        self.links.insert(url.to_string(), id.clone());
        id
    }

    fn math(&mut self, kind: MathType, tex: &str, out: &mut String) {
        if kind == MathType::DisplayMath {
            self.first_para = true;
        }
        match panoxide_math::tex_to_omml(kind, tex) {
            Ok(xml) if self.ctx.run_props.iter().any(|p| p.0 == RunProp::Highlight) => mark_math(&xml, out),
            Ok(xml) => out.push_str(&xml),
            Err(message) => {
                self.env.warn(format!("Could not convert TeX math {tex}, rendering as TeX:\n{message}"));
                let delimiter = if kind == MathType::DisplayMath { "$$" } else { "$" };
                self.text_run(&format!("{delimiter}{tex}{delimiter}"), out);
            }
        }
    }

    fn note(&mut self, bs: &[Block], out: &mut String) -> Result<()> {
        let id = self.next_id();
        let before = self.notes.len();
        let style = self.styles.id(Kind::Paragraph, "Footnote Text");
        let mut content = Vec::with_capacity(bs.len() + 1);
        // The text starts with the note's own number.
        let mark = format!(
            "<w:r>\n  <w:rPr>\n    {}\n  </w:rPr>\n  <w:footnoteRef />\n</w:r>",
            val("rStyle", &self.styles.id(Kind::Character, "Footnote Reference"))
        );
        let mut start = vec![Inline::RawInline("openxml".into(), mark)];
        let rest = match bs {
            [Block::Para(v) | Block::Plain(v), rest @ ..] => {
                start.push(Inline::Space);
                start.extend(v.iter().cloned());
                rest
            }
            _ => bs,
        };
        content.push(if let Some(Block::Plain(_)) = bs.first() { Block::Plain(start) } else { Block::Para(start) });
        content.extend(rest.iter().cloned());
        let first = self.first_para;
        let context = Context {
            para_style: Some(style),
            lang: self.ctx.lang.clone(),
            rtl: self.ctx.rtl,
            in_list: self.ctx.in_list,
            deleted: self.ctx.deleted,
            in_note: true,
            ..Default::default()
        };
        let xml = self.scoped(|c| *c = context, |w| w.nested(&content));
        self.first_para = first;
        // Notes inside of notes are not supported by Word.
        self.notes.truncate(before);
        self.notes.push(format!("<w:footnote w:id=\"{id}\">{}</w:footnote>", xml?));
        let style = self.styles.id(Kind::Character, "Footnote Reference");
        let _ = write!(out, "<w:r><w:rPr>{}</w:rPr><w:footnoteReference w:id=\"{id}\" /></w:r>", val("rStyle", &style));
        Ok(())
    }

    fn span(&mut self, Attr(id, classes, kvs): &Attr, v: &[Inline], out: &mut String) -> Result<()> {
        let only = |c: &str| matches!(&classes[..], [x] if x == c);
        if only("comment-start") {
            self.comment(id, kvs, v, out);
            return Ok(());
        }
        if only("comment-end") {
            let id = escape(comment_id(id, kvs));
            let style = val("rStyle", &self.styles.id(Kind::Character, "Comment Reference"));
            let _ = write!(
                out,
                "<w:commentRangeEnd w:id=\"{id}\" /><w:r><w:rPr>{style}</w:rPr><w:commentReference w:id=\"{id}\" /></w:r>"
            );
            return self.inlines(v, out);
        }
        if only("mark") && id.is_empty() && kvs.is_empty() {
            let mark = [(RunProp::Highlight, HIGHLIGHT)];
            return self.with_props(&mark, |w| w.inlines(v, out));
        }
        let mut runs = String::new();
        self.span_content(classes, kvs, v, &mut runs)?;
        self.bookmark_runs(id, &runs, out);
        Ok(())
    }

    /// Appends runs, inside of a bookmark unless `id` is empty.
    pub fn bookmark_runs(&mut self, id: &str, runs: &str, out: &mut String) {
        if id.is_empty() {
            out.push_str(runs);
        } else {
            let (start, end) = self.bookmark(id);
            out.push_str(&start);
            out.push_str(runs);
            out.push_str(&end);
        }
    }

    fn span_content(
        &mut self,
        classes: &[String],
        kvs: &[(String, String)],
        v: &[Inline],
        out: &mut String,
    ) -> Result<()> {
        let has = |c: &str| classes.iter().any(|x| x == c);
        let style = attribute(kvs, "custom-style").map(|n| self.styles.custom_id(Kind::Character, n));
        let lang = attribute(kvs, "lang").map(str::to_string);
        let rtl = direction(kvs);
        let (inserted, deleted) = (has("insertion"), has("deletion"));
        let insertion = inserted.then(|| {
            self.insertions += 1;
            change_tag("ins", self.insertions, kvs)
        });
        let deletion = deleted.then(|| {
            self.deletions += 1;
            change_tag("del", self.deletions, kvs)
        });
        out.extend(insertion);
        out.extend(deletion);
        let start = out.len();
        self.scoped(
            |c| {
                c.char_style = style.or(c.char_style.take());
                c.lang = lang.or(c.lang.take());
                c.rtl = rtl.unwrap_or(c.rtl);
                c.deleted |= deleted;
            },
            |w| w.inlines(v, out),
        )?;
        for (on, end) in [(deleted, "</w:del>"), (inserted, "</w:ins>")] {
            if on {
                if out.len() == start && !has_raw(v) {
                    out.truncate(out.len() - 1);
                    out.push_str(" />");
                } else {
                    out.push_str(end);
                }
            }
        }
        Ok(())
    }

    fn comment(&mut self, id: &str, kvs: &[(String, String)], v: &[Inline], out: &mut String) {
        let id = escape(comment_id(id, kvs));
        let _ = write!(out, "<w:commentRangeStart w:id=\"{id}\" />");
        let mut attrs = String::new();
        for (name, v) in kvs.iter().filter(|(k, _)| k != "comment-id" && k != "id") {
            let _ = write!(attrs, " w:{name}=\"{}\"", escape(v));
        }
        self.comments.push((format!("w:id=\"{id}\"{attrs}"), v.to_vec()));
    }

    /// The comments found so far as elements.
    pub fn comments(&mut self) -> Result<String> {
        let style = self.styles.id(Kind::Paragraph, "Comment Text");
        let reference = val("rStyle", &self.styles.id(Kind::Character, "Comment Reference"));
        let mut xml = String::new();
        for (attrs, text) in std::mem::take(&mut self.comments) {
            let _ = write!(
                xml,
                "<w:comment {attrs}><w:p><w:pPr>{}</w:pPr><w:r><w:rPr>{reference}</w:rPr><w:annotationRef /></w:r>",
                val("pStyle", &style)
            );
            self.inlines(&text, &mut xml)?;
            xml.push_str("</w:p></w:comment>");
        }
        Ok(xml)
    }

    /// Localized term, by the language of the document.
    pub fn term(&mut self, t: Term) -> &'static str {
        let lang = self.lang.clone();
        term(self.env, lang.as_deref(), t)
    }
}

/// Characters for which Word needs a hint to choose the East Asian font.
fn is_cjk(c: char) -> bool {
    matches!(c, '\u{4E00}'..='\u{A4CF}' | '\u{F900}'..='\u{FAFF}' | '\u{FE10}'..='\u{FE1F}' | '\u{FE30}'..='\u{FE6F}'
        | '\u{FF00}'..='\u{FFEF}' | '\u{1B000}'..='\u{1B16F}' | '\u{20000}'..='\u{2A6DF}' | '\u{2A700}'..='\u{2EBEF}'
        | '\u{2F800}'..='\u{2FA1F}' | '\u{30000}'..='\u{3134F}')
}

/// Splits text into words with CJK characters and the text between them.
fn split_cjk(s: &str) -> Vec<(bool, &str)> {
    if !s.chars().any(is_cjk) {
        return vec![(false, s)];
    }
    let mut parts: Vec<(bool, std::ops::Range<usize>)> = Vec::new();
    let mut start = 0;
    while start < s.len() {
        let rest = &s[start..];
        let space = rest.starts_with(char::is_whitespace);
        let end = start + rest.find(|c: char| c.is_whitespace() != space).unwrap_or(rest.len());
        let cjk = s[start..end].chars().any(is_cjk);
        match parts.last_mut() {
            Some(last) if last.0 == cjk => last.1.end = end,
            _ => parts.push((cjk, start..end)),
        }
        start = end;
    }
    parts.into_iter().map(|(cjk, range)| (cjk, &s[range])).collect()
}

pub(crate) fn attribute<'k>(kvs: &'k [(String, String)], name: &str) -> Option<&'k str> {
    kvs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// Whether `dir` asks for right-to-left text; `None` without a valid `dir`.
fn direction(kvs: &[(String, String)]) -> Option<bool> {
    match attribute(kvs, "dir")? {
        "rtl" => Some(true),
        "ltr" => Some(false),
        _ => None,
    }
}

/// `<w:spacing>` for the line and entry spacing that citation styles ask for.
fn bibliography_spacing(kvs: &[(String, String)]) -> Option<String> {
    let number = |name| {
        let v = attribute(kvs, name)?.trim();
        let n = v.parse::<f64>().ok().filter(|_| v.starts_with(|c: char| c.is_ascii_digit()))?;
        (n > 0.0).then(|| (n * 240.0).round() as i64)
    };
    let mut attrs = String::new();
    if let Some(n) = number("line-spacing").filter(|n| *n != 240) {
        let _ = write!(attrs, " w:line=\"{}\" w:lineRule=\"auto\"", n);
    }
    if let Some(n) = number("entry-spacing") {
        let _ = write!(attrs, " w:after=\"{}\"", n);
    }
    (!attrs.is_empty()).then(|| format!("<w:spacing{attrs} />"))
}

fn comment_id<'k>(id: &'k str, kvs: &'k [(String, String)]) -> &'k str {
    attribute(kvs, "comment-id").or(attribute(kvs, "id")).unwrap_or(id)
}

fn change_tag(name: &str, id: i64, kvs: &[(String, String)]) -> String {
    let author = escape(attribute(kvs, "author").unwrap_or("unknown"));
    let date = attribute(kvs, "date").map_or(String::new(), |d| format!(" w:date=\"{}\"", escape(d)));
    format!("<w:{name} w:id=\"{id}\" w:author=\"{author}\"{date}>")
}

pub(crate) fn bookmark_tags(id: i64, name: &str) -> (String, String) {
    (
        format!("<w:bookmarkStart w:id=\"{id}\" w:name=\"{}\" />", escape(name)),
        format!("<w:bookmarkEnd w:id=\"{id}\" />"),
    )
}

/// Word allows letters, digits and underscores, up to 40 characters; other
/// names are replaced by a hash.
pub(crate) fn bookmark_name(id: &str) -> String {
    if id.chars().count() < 40 && id.chars().all(|c| c == '_' || is_alnum(c)) {
        format!("_{id}")
    } else {
        format!("_{}", &sha1_hex(id.as_bytes())[1..])
    }
}

/// Whether `i` is a span with just the given class.
fn is_span(i: &Inline, class: &str) -> bool {
    matches!(i, Inline::Span(Attr(_, classes, _), _) if matches!(&classes[..], [c] if c == class))
}

/// Whether a label can be put in front of a caption's text.
pub(crate) fn starts_with_text(blocks: &[Block]) -> bool {
    matches!(blocks.first(), Some(Block::Plain(_) | Block::Para(_)))
}

/// Raw XML counts as content even if it is empty.
fn has_raw(v: &[Inline]) -> bool {
    v.iter().any(|i| matches!(i, Inline::RawInline(f, _) if f == "openxml"))
}

/// Moves displayed formulas into paragraphs of their own, in a `math` div.
pub fn separate_formulas(doc: &mut Pandoc) {
    struct Separate;
    impl Visitor for Separate {
        fn block(&mut self, b: &mut Block) {
            let (Block::Plain(v) | Block::Para(v)) = &*b else { return };
            if v.iter().all(is_display_math) || !v.iter().any(is_display_math) {
                return;
            }
            let plain = matches!(b, Block::Plain(_));
            let mut parts = Vec::new();
            let mut rest = &v[..];
            while !rest.is_empty() {
                let math = is_display_math(&rest[0]);
                let n = rest.iter().position(|i| is_display_math(i) != math).unwrap_or(rest.len());
                let (mut part, tail) = rest.split_at(n);
                rest = tail;
                while let [Inline::Space | Inline::SoftBreak, tail @ ..] = part {
                    part = tail;
                }
                while let [head @ .., Inline::Space | Inline::SoftBreak] = part {
                    part = head;
                }
                if !part.is_empty() {
                    parts.push(if plain { Block::Plain(part.to_vec()) } else { Block::Para(part.to_vec()) });
                }
            }
            *b = Block::Div(Attr(String::new(), vec!["math".into()], Vec::new()), parts);
        }
    }
    walk_doc(&mut Separate, doc);
}

/// A displayed formula, possibly wrapped in spans.
fn is_display_math(i: &Inline) -> bool {
    match i {
        Inline::Math(MathType::DisplayMath, _) => true,
        Inline::Span(_, v) => matches!(&v[..], [x] if is_display_math(x)),
        _ => false,
    }
}

/// The items of a task list without their check boxes, or `None` for other lists.
fn task_items(items: &[Vec<Block>]) -> Option<Vec<(bool, Vec<Block>)>> {
    items
        .iter()
        .map(|item| {
            let (Block::Plain(v) | Block::Para(v)) = item.first()? else { return None };
            let checked = match v.first()? {
                Inline::Str(s) if s == "\u{2610}" => false,
                Inline::Str(s) if s == "\u{2612}" => true,
                _ => return None,
            };
            let skip = match v.get(1) {
                None => 1,
                Some(Inline::Space) => 2,
                Some(_) => return None,
            };
            let mut item = item.clone();
            if let Some(Block::Plain(v) | Block::Para(v)) = item.first_mut() {
                v.drain(..skip);
            }
            Some((checked, item))
        })
        .collect()
}

/// Appends a formula with its runs and structures highlighted.
fn mark_math(xml: &str, out: &mut String) {
    const STRUCTURES: [&str; 18] = [
        "acc",
        "bar",
        "borderBox",
        "box",
        "d",
        "eqArr",
        "f",
        "func",
        "groupChr",
        "limLow",
        "limUpp",
        "m",
        "nary",
        "phant",
        "rad",
        "sSub",
        "sSubSup",
        "sSup",
    ];
    let props = format!("<w:rPr>{HIGHLIGHT}</w:rPr>");
    let mut rest = xml;
    while let Some(end) = rest.find('>') {
        let (piece, after) = rest.split_at(end + 1);
        let tag = piece.rfind('<').map_or("", |i| &piece[i..]);
        rest = after;
        if let Some(name) = tag.strip_prefix("</m:").and_then(|t| t.strip_suffix("Pr>")) {
            if STRUCTURES.contains(&name) {
                let _ = write!(out, "<m:ctrlPr>{props}</m:ctrlPr>");
            }
            out.push_str(piece);
            if name == "r" {
                out.push_str(&props);
            }
            continue;
        }
        out.push_str(piece);
        let Some(name) = tag.strip_prefix("<m:").and_then(|t| t.strip_suffix('>')) else { continue };
        if rest.strip_prefix("<m:").and_then(|r| r.strip_prefix(name)).is_some_and(|r| r.starts_with("Pr>")) {
            continue;
        }
        if name == "r" {
            out.push_str(&props);
        } else if STRUCTURES.contains(&name) {
            let _ = write!(out, "<m:{name}Pr><m:ctrlPr>{props}</m:ctrlPr></m:{name}Pr>");
        }
    }
    out.push_str(rest);
}
