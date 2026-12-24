//! reStructuredText writer.

mod inlines;
mod tables;

use inlines::{escape, is_mark, normalize_inlines};
use panoxide_core::ast::*;
use panoxide_core::image::Dimension;
use panoxide_core::uri::{escape_uri, is_absolute_uri};
use panoxide_core::{ext, util, Env, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::{blankline, cr, hang, literal, nest, nowrap, space, vcat, Doc};
use panoxide_template::{finish, meta_context, Context};
use panoxide_writer::{list_markers, show_dimension};
use std::borrow::Cow;
use std::collections::HashMap;

/// Characters underlining headings of level 1, 2, ...
const UNDERLINES: [&str; 5] = ["=", "-", "~", "^", "'"];

const ADMONITIONS: [&str; 10] =
    ["attention", "caution", "danger", "error", "hint", "important", "note", "tip", "warning", "admonition"];

/// How a block list begins.
#[derive(Clone, Copy, PartialEq)]
enum Start {
    /// A block quote at the start is recognized by its indentation.
    Plain,
    /// A block quote at the start needs an empty comment before it, or its
    /// indentation would be taken for that of the container.
    Comment,
}

/// An image, defined after the text as a substitution.
#[derive(PartialEq)]
struct Picture {
    label: Vec<Inline>,
    attr: Attr,
    target: Target,
    /// Destination of a link around the image.
    link: Option<String>,
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    notes: Vec<Vec<Block>>,
    links: Vec<(Vec<Inline>, Target)>,
    /// Positions in `links` by the text of the label.
    link_index: HashMap<String, Vec<usize>>,
    pictures: Vec<Picture>,
    /// Positions in `pictures` by the text of the label.
    picture_index: HashMap<String, Vec<usize>>,
    /// Number of generated image names.
    generated: usize,
    raw_tex: bool,
    top_level: bool,
    smart: bool,
}

pub fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Writer {
        opts,
        notes: Vec::new(),
        links: Vec::new(),
        link_index: HashMap::new(),
        pictures: Vec::new(),
        picture_index: HashMap::new(),
        generated: 0,
        raw_tex: false,
        top_level: true,
        smart: opts.has(ext::SMART),
    };
    let inlines_of = |key: &str| match doc.meta.get(key) {
        Some(MetaValue::MetaInlines(i)) => i.clone(),
        Some(MetaValue::MetaString(s)) => vec![Inline::Str(s.clone())],
        _ => Vec::new(),
    };
    let mut title = Doc::Empty;
    let mut context = Context::new();
    let body = if opts.standalone() {
        title = w.title(&inlines_of("title"), &inlines_of("subtitle"))?;
        let cell = std::cell::RefCell::new(&mut w);
        context = meta_context(
            &doc.meta,
            &mut |bs| cell.borrow_mut().nested(bs, Start::Plain),
            &mut |is| Ok(cell.borrow_mut().inlines(is)?.chomp()),
        )?;
        w.blocks(&normalize_headings(&doc.blocks), Start::Plain)?
    } else {
        w.blocks(&doc.blocks, Start::Plain)?
    };
    let notes = w.write_notes()?;
    let links = w.write_links()?;
    let pictures = w.write_pictures()?;
    let main = panoxide_layout::vsep([body, notes, links, pictures]);

    context.define("toc", opts.table_of_contents);
    context.define("toc-depth", opts.toc_depth.to_string());
    context.define("number-sections", opts.number_sections);
    context.define("math", false);
    context.define("titleblock", title);
    context.define("math", false);
    context.define("rawtex", w.raw_tex);
    finish(opts, env, main, context)
}

/// Renumbers top-level headings so that no level is skipped.
fn normalize_headings(blocks: &[Block]) -> Vec<Block> {
    let mut open: Vec<i64> = Vec::new();
    let mut out = blocks.to_vec();
    for b in &mut out {
        if let Block::Header(level, ..) = b {
            while open.last().is_some_and(|l| *l >= *level) {
                open.pop();
            }
            open.push(*level);
            *level = open.len() as i64;
        }
    }
    out
}

impl Writer<'_> {
    fn title(&mut self, title: &[Inline], subtitle: &[Inline]) -> Result<Doc> {
        if title.is_empty() {
            return Ok(Doc::Empty);
        }
        let mut out = Doc::Empty;
        for (text, border) in [(title, "="), (subtitle, "-")] {
            if !text.is_empty() {
                let text = self.inlines(text)?;
                let border = literal(&border.repeat(text.offset()));
                out = vcat([out, border.clone(), literal(&text.render(None)), border]);
            }
        }
        Ok(out)
    }

    fn write_notes(&mut self) -> Result<Doc> {
        // Notes inside of notes are not written, like in pandoc.
        let mut out = Doc::Empty;
        for i in 0..self.notes.len() {
            let note = std::mem::take(&mut self.notes[i]);
            let body = self.nested(&note, Start::Plain)?;
            out = out.above_blank(literal(&format!(".. [{}]", i + 1)) + cr() + nest(3, body));
        }
        Ok(out)
    }

    fn write_links(&mut self) -> Result<Doc> {
        let mut out = Vec::new();
        self.link_index.clear();
        for (label, Target(src, _)) in std::mem::take(&mut self.links) {
            let label = nowrap(self.render(&label)?).render(None);
            out.push(literal(&format!(".. _{}: {src}", quote_label(&label))));
        }
        Ok(vcat(out))
    }

    fn write_pictures(&mut self) -> Result<Doc> {
        let mut out = Vec::new();
        self.picture_index.clear();
        for p in std::mem::take(&mut self.pictures) {
            let label = nowrap(self.render(&p.label)?);
            let mut options = image_options(&p.attr, "class", &["top", "middle", "bottom"]);
            if let Some(link) = p.link {
                options.push(literal(&format!(":target: {link}")));
            }
            let start = literal(".. |") + label + "| image:: " + literal(&p.target.0);
            out.push(start + cr() + nest(3, vcat(options)));
        }
        Ok(vcat(out))
    }

    /// Blocks inside of another block, where headings are not allowed.
    fn nested(&mut self, blocks: &[Block], start: Start) -> Result<Doc> {
        let outer = std::mem::replace(&mut self.top_level, false);
        let doc = self.blocks(blocks, start);
        self.top_level = outer;
        doc
    }

    fn blocks(&mut self, blocks: &[Block], start: Start) -> Result<Doc> {
        let mut out = Doc::Empty;
        if start == Start::Comment && matches!(blocks.first(), Some(Block::BlockQuote(_))) {
            out += literal("..") + blankline();
        }
        // Whether an indented block would be taken for a part of the previous one.
        let mut absorbs = false;
        for b in blocks {
            let quote = matches!(b, Block::BlockQuote(_));
            if absorbs && quote {
                out = out.above(literal("..") + blankline());
            }
            // Of several quotes in a row, pandoc separates only every other pair.
            absorbs = !(absorbs && quote)
                && !matches!(
                    b,
                    Block::Plain(_) | Block::Para(_) | Block::Header(..) | Block::HorizontalRule | Block::LineBlock(_)
                );
            out = out.above(self.block(b)?);
        }
        Ok(out)
    }

    fn block(&mut self, b: &Block) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) => self.inlines(i)?,
            Block::Para(i) if i.contains(&Inline::LineBreak) => {
                // Consecutive line breaks count as one; one at the end is dropped.
                let is_break = |x: &Inline| *x == Inline::LineBreak;
                let mut rest = &i[..];
                let mut lines = Vec::new();
                while !rest.is_empty() {
                    let end = rest.iter().position(is_break).unwrap_or(rest.len());
                    lines.push(rest[..end].to_vec());
                    let breaks = rest[end..].iter().take_while(|x| is_break(x)).count();
                    rest = &rest[end + breaks..];
                }
                self.line_block(&lines)?
            }
            Block::Para(i) => self.inlines(i)? + blankline(),
            Block::LineBlock(lines) => self.line_block(lines)?,
            Block::HorizontalRule => blankline() + "--------------" + blankline(),
            Block::Header(level, attr, title) => self.header(*level, attr, title)?,
            Block::CodeBlock(attr, code) => self.code_block(attr, code),
            Block::RawBlock(format, text) => match format.to_lowercase().as_str() {
                "rst" => literal(text),
                f => {
                    let f = if f == "tex" { "latex" } else { f };
                    let start = literal(&format!(".. raw:: {f}"));
                    blankline() + start + blankline() + nest(3, literal(text)) + blankline()
                }
            },
            Block::BlockQuote(bs) => {
                let body = self.nested(bs, Start::Plain)?;
                nest(3, body) + blankline()
            }
            Block::BulletList(items) => {
                let mut docs = Vec::with_capacity(items.len());
                for item in items {
                    docs.push(self.item("- ", item)?);
                }
                list(items, docs)
            }
            Block::OrderedList(attrs, items) => {
                let auto = *attrs == ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim);
                let markers: Vec<String> = if auto {
                    vec!["#.".into(); items.len()]
                } else {
                    list_markers(attrs).take(items.len()).collect()
                };
                let width = markers.iter().map(String::len).max().unwrap_or(0);
                let mut docs = Vec::with_capacity(items.len());
                for (marker, item) in markers.iter().zip(items) {
                    docs.push(self.item(&format!("{marker:width$} "), item)?);
                }
                list(items, docs)
            }
            Block::DefinitionList(items) => {
                let mut out = Doc::Empty;
                for (term, definitions) in items {
                    out += nowrap(self.inlines(term)?) + cr();
                    let mut body = Doc::Empty;
                    for (i, d) in definitions.iter().enumerate() {
                        body += self.nested(d, if i == 0 { Start::Comment } else { Start::Plain })? + cr();
                    }
                    out += nest(3, body.nestle());
                    out += if tight(definitions) { cr() } else { blankline() };
                }
                blankline() + out + blankline()
            }
            Block::Table(..) => match b.as_table() {
                Some(t) => self.table(&t)?,
                None => Doc::Empty,
            },
            Block::Figure(attr, Caption(_, caption), body) => self.figure(attr, caption, body)?,
            Block::Div(attr, body) => self.div(attr, body)?,
        })
    }

    fn item(&mut self, marker: &str, blocks: &[Block]) -> Result<Doc> {
        let body = self.nested(blocks, Start::Comment)?;
        Ok(hang(marker.len(), literal(marker), body) + cr())
    }

    fn line_block(&mut self, lines: &[Vec<Inline>]) -> Result<Doc> {
        let mut out = Vec::with_capacity(lines.len());
        for l in lines {
            out.push(hang(2, literal("| "), self.inlines(l)?));
        }
        Ok(vcat(out) + blankline())
    }

    fn header(&mut self, level: i64, attr: &Attr, title: &[Inline]) -> Result<Doc> {
        let text = nowrap(self.inlines(title)?);
        if self.top_level {
            let underline = usize::try_from(level - 1).ok().and_then(|i| UNDERLINES.get(i)).unwrap_or(&" ");
            let border = literal(&underline.repeat(text.offset()));
            let ascii = self.opts.has(ext::ASCII_IDENTIFIERS);
            let implicit = if self.opts.has(ext::GFM_AUTO_IDENTIFIERS) {
                util::gfm_identifier(title, ascii)
            } else {
                util::auto_identifier(title, ascii)
            };
            let anchor = if attr.0.is_empty() || attr.0 == implicit {
                Doc::Empty
            } else {
                // Two underscores would start an anonymous target.
                let label = if attr.0.starts_with('_') { format!("`{}`", attr.0).into() } else { quote_label(&attr.0) };
                literal(&format!(".. _{label}:")) + blankline()
            };
            Ok(anchor + text + cr() + border + blankline())
        } else {
            let mut options = Vec::new();
            if !attr.0.is_empty() {
                options.push(literal(&format!(":name: {}", attr.0)));
            }
            if !attr.1.is_empty() {
                options.push(literal(&format!(":class: {}", attr.1.join(" "))));
            }
            Ok(hang(3, literal(".. "), literal("rubric:: ") + text + cr() + vcat(options)) + blankline())
        }
    }

    fn code_block(&mut self, Attr(_, classes, kvs): &Attr, code: &str) -> Doc {
        let has = |c: &str| classes.iter().any(|x| x == c);
        if self.opts.has(ext::LITERATE_HASKELL) && has("haskell") && has("literate") {
            return blankline() + panoxide_layout::prefixed("> ", literal(code)) + blankline();
        }
        let is_lang = |c: &str| !["numberLines", "number-lines", "literate", "sourceCode", "example"].contains(&c);
        let start = match classes.iter().find(|c| is_lang(c)) {
            None => literal("::"),
            Some(lang) => {
                let number = kvs.iter().find(|(k, _)| k == "startFrom").map_or("", |(_, v)| v);
                let options = if has("numberLines") {
                    literal(format!(":number-lines: {number}").trim_end())
                } else {
                    Doc::Empty
                };
                blankline() + literal(&format!(".. code:: {lang}")) + cr() + nest(3, options)
            }
        };
        start + blankline() + nest(3, literal(code)) + blankline()
    }

    fn div(&mut self, Attr(id, classes, kvs): &Attr, body: &[Block]) -> Result<Doc> {
        if id.is_empty() && kvs.is_empty() && *classes == ["title"] {
            return Ok(Doc::Empty);
        }
        let name = classes.first().filter(|c| ADMONITIONS.contains(&c.as_str()));
        match name {
            Some(name) => self.container(literal(&format!(".. {name}::")), id, body, Start::Comment),
            None => {
                let classes = classes.iter().filter(|c| *c != "container");
                self.container(literal(".. container::") + space_before(classes), id, body, Start::Comment)
            }
        }
    }

    fn container(&mut self, name: Doc, id: &str, body: &[Block], start: Start) -> Result<Doc> {
        let id = if id.is_empty() { Doc::Empty } else { literal(&format!(":name: {id}")) };
        let body = self.nested(body, start)?;
        Ok(blankline() + name + cr() + nest(3, id) + blankline() + nest(3, body) + blankline())
    }

    fn figure(&mut self, attr: &Attr, caption: &[Block], body: &[Block]) -> Result<Doc> {
        let [Block::Plain(i) | Block::Para(i)] = body else { return self.float(attr, body) };
        let [Inline::Image(image, alt, Target(src, title))] = &i[..] else { return self.float(attr, body) };
        let alt = if alt.is_empty() && !title.is_empty() { &[Inline::Str(title.clone())] } else { &alt[..] };
        let mut options = Vec::new();
        if !attr.0.is_empty() {
            // Written without the initial colon, like in pandoc.
            options.push(literal("name:") + space() + literal(&attr.0));
        }
        if !alt.is_empty() {
            options.push(literal(":alt:") + space() + self.inlines(alt)?);
        }
        options.extend(image_options(image, "figclass", &["left", "center", "right"]));
        let caption = self.nested(caption, Start::Plain)?;
        let start = literal("figure::") + space() + literal(src) + cr() + vcat(options);
        Ok(hang(3, literal(".. "), start) + blankline() + nest(3, caption) + blankline())
    }

    fn float(&mut self, Attr(id, classes, _): &Attr, body: &[Block]) -> Result<Doc> {
        let name = literal(".. container:: float") + space_before(classes.iter());
        self.container(name, id, body, Start::Plain)
    }

    fn inlines(&mut self, inlines: &[Inline]) -> Result<Doc> {
        self.render(&normalize_inlines(inlines.to_vec()))
    }

    /// Writes inlines that have been normalized.
    fn render(&mut self, inlines: &[Inline]) -> Result<Doc> {
        let mut out = Doc::Empty;
        for i in inlines {
            out += self.inline(i)?;
        }
        Ok(out)
    }

    fn wrapped(&mut self, open: &str, inlines: &[Inline], close: &str) -> Result<Doc> {
        Ok(literal(open) + self.render(inlines)? + close)
    }

    fn inline(&mut self, i: &Inline) -> Result<Doc> {
        Ok(match i {
            Inline::Str(s) => {
                let mut text = String::with_capacity(s.len());
                escape(s, self.smart, &mut text);
                literal(&text)
            }
            Inline::Emph(x) | Inline::Underline(x) => self.wrapped("*", x, "*")?,
            Inline::Strong(x) => self.wrapped("**", x, "**")?,
            Inline::Strikeout(x) => self.wrapped("[STRIKEOUT:", x, "]")?,
            Inline::Superscript(x) => self.wrapped(":sup:`", x, "`")?,
            Inline::Subscript(x) => self.wrapped(":sub:`", x, "`")?,
            Inline::SmallCaps(x) | Inline::Cite(_, x) => self.render(x)?,
            Inline::Quoted(q, x) => {
                let (open, close) = match q {
                    QuoteType::SingleQuote if self.smart => ("'", "'"),
                    QuoteType::DoubleQuote if self.smart => ("\"", "\""),
                    QuoteType::SingleQuote => ("‘", "’"),
                    QuoteType::DoubleQuote => ("“", "”"),
                };
                self.wrapped(open, x, close)?
            }
            Inline::Span(attr, x) => match attr.2.iter().find(|(k, _)| k == "role") {
                Some((_, role)) => self.wrapped(&format!(":{role}:`"), x, "`")?,
                None if is_mark(attr) => self.wrapped(":mark:`", x, "`")?,
                None => self.render(x)?,
            },
            Inline::Code(Attr(id, classes, kvs), code) => match &kvs[..] {
                [(k, role)] if k == "role" && id.is_empty() && *classes == ["interpreted-text"] => {
                    literal(&format!(":{role}:`{code}`"))
                }
                _ if code.contains('`') => {
                    let mut text = String::from(":literal:`");
                    escape(code.trim_matches(is_ascii_space), false, &mut text);
                    text.push('`');
                    literal(&text)
                }
                _ => literal(&format!("``{}``", code.trim_matches(is_ascii_space))),
            },
            Inline::Space => space(),
            Inline::SoftBreak if self.opts.wrap == WrapOption::Preserve => cr(),
            Inline::SoftBreak => space(),
            Inline::LineBreak => cr(),
            Inline::Math(MathType::InlineMath, tex) => literal(&format!(":math:`{tex}`")),
            Inline::Math(MathType::DisplayMath, tex) => {
                let body = if tex.contains('\n') {
                    literal(".. math::") + blankline() + nest(3, literal(tex))
                } else {
                    literal(&format!(".. math:: {tex}"))
                };
                blankline() + body + blankline()
            }
            Inline::RawInline(format, text) => match format.as_str() {
                "rst" => literal(text),
                "latex" | "tex" => {
                    self.raw_tex = true;
                    literal(&format!(":raw-latex:`{text}`"))
                }
                _ => Doc::Empty,
            },
            Inline::Link(_, x, target) => self.link(x, target)?,
            Inline::Image(attr, alt, target) => self.image(attr, alt, target, None)?,
            Inline::Note(blocks) => {
                self.notes.push(blocks.clone());
                literal(&format!(" [{}]_", self.notes.len()))
            }
        })
    }

    fn link(&mut self, label: &[Inline], target: &Target) -> Result<Doc> {
        let src = target.0.as_str();
        match label {
            [Inline::Str(s)] if is_autolink(s, src) => {
                return Ok(literal(src.strip_prefix("mailto:").unwrap_or(src)));
            }
            [Inline::Image(attr, alt, target)] => return self.image(attr, alt, target, Some(src)),
            _ => {}
        }
        let text = self.render(label)?;
        if self.opts.reference_links {
            let same_text = self.link_index.entry(util::stringify(label)).or_default();
            let known = same_text.iter().map(|&i| &self.links[i]).find(|(l, _)| l == label).map(|(_, t)| t == target);
            if known.is_none() {
                same_text.push(self.links.len());
                self.links.push((label.to_vec(), target.clone()));
            }
            if known != Some(false) {
                return Ok(literal("`") + text + "`_");
            }
        }
        Ok(literal("`") + text + literal(&format!(" <{src}>`__")))
    }

    fn image(&mut self, attr: &Attr, alt: &[Inline], target: &Target, link: Option<&str>) -> Result<Doc> {
        let mut p = Picture {
            label: alt.to_vec(),
            attr: attr.clone(),
            target: target.clone(),
            link: link.map(str::to_string),
        };
        let same_text = self.picture_index.get(&util::stringify(alt)).into_iter().flatten();
        let same = same_text.map(|&i| &self.pictures[i]).find(|q| q.label == p.label);
        let known = same == Some(&p);
        if !known && (same.is_some() || p.label.is_empty()) {
            self.generated += 1;
            p.label = vec![Inline::Str(format!("image{}", self.generated))];
        }
        let label = self.render(&p.label)?;
        if !known {
            self.picture_index.entry(util::stringify(&p.label)).or_default().push(self.pictures.len());
            self.pictures.push(p);
        }
        Ok(literal("|") + label + "|")
    }
}

/// Joins list items; items of loose lists are separated by blank lines.
fn list(items: &[Vec<Block>], docs: Vec<Doc>) -> Doc {
    let tight = tight(items);
    let mut out = blankline();
    for (item, doc) in items.iter().zip(docs) {
        out += doc;
        let ends_tight = item.is_empty() || (matches!(item[0], Block::Plain(_)) && ends_tight(item));
        out += if tight && ends_tight { cr() } else { blankline() };
    }
    out + blankline()
}

/// Whether the last paragraph is not followed by a blank line.
fn ends_tight(blocks: &[Block]) -> bool {
    match blocks.last() {
        Some(Block::Plain(_)) => true,
        Some(Block::DefinitionList(items)) => {
            items.last().and_then(|(_, definitions)| definitions.last()).is_some_and(|d| ends_tight(d))
        }
        _ => false,
    }
}

/// Whether all items start with plain text or are tight lists.
fn tight(items: &[Vec<Block>]) -> bool {
    items.iter().all(|i| match &i[..] {
        [] | [Block::Plain(_), ..] => true,
        [Block::BulletList(x) | Block::OrderedList(_, x)] => tight(x),
        _ => false,
    })
}

/// Class names after a breakable space.
fn space_before<'a>(classes: impl Iterator<Item = &'a String>) -> Doc {
    let classes = classes.map(String::as_str).collect::<Vec<_>>().join(" ");
    space() + literal(&classes)
}

fn is_ascii_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// A reference name for use in a hyperlink target, where a colon would end it.
fn quote_label(label: &str) -> Cow<'_, str> {
    if label.contains(':') {
        format!("`{label}`").into()
    } else {
        label.into()
    }
}

fn is_autolink(text: &str, src: &str) -> bool {
    match src.strip_prefix("mailto:") {
        Some(address) => address == text,
        None => escape_uri(text) == src && is_absolute_uri(src),
    }
}

/// Options of an image directive. `class` names the one for the classes; a
/// single class such as `align-top` is an alignment, dropped unless listed in `aligns`.
fn image_options(attr: &Attr, class: &str, aligns: &[&str]) -> Vec<Doc> {
    let Attr(id, classes, _) = attr;
    let mut out = Vec::new();
    let align = match &classes[..] {
        [c] => c.strip_prefix("align-").filter(|a| ["top", "middle", "bottom", "left", "center", "right"].contains(a)),
        _ => None,
    };
    match align {
        Some(a) if aligns.contains(&a) => out.push(literal(&format!(":align: {a}"))),
        Some(_) => {}
        None if classes.is_empty() => {}
        None => out.push(literal(&format!(":{class}: {}", classes.join(" ")))),
    }
    if !id.is_empty() {
        out.push(literal(&format!(":name: {id}")));
    }
    if let Some(d) = Dimension::from_attr(attr, "width") {
        out.push(literal(&format!(":width: {}", show_dimension(&d))));
    }
    if let Some(d) = Dimension::from_attr(attr, "height").filter(|d| !matches!(d, Dimension::Percent(_))) {
        out.push(literal(&format!(":height: {}", show_dimension(&d))));
    }
    out
}
