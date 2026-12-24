//! Content of OpenDocument text documents.

use super::styles::{column_name, spaced_text, AutoStyles, Props, TextStyle};
use super::xml::{block, empty, inline, lines};
use panoxide_core::ast::*;
use panoxide_core::lang::{document_lang, Lang};
use panoxide_core::translations::{self, Term};
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::walk::Visitor;
use panoxide_core::{ext, CaptionPosition, Env, Highlighting, Result, WrapOption, WriterOptions};
use panoxide_native::value::show_string;
use panoxide_highlight::TokenType;
use panoxide_layout::{flush, hcat, literal, space, vcat, Doc};
use panoxide_writer::meta::math_warning;
use panoxide_template::{meta_context, Context};
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Dir {
    Ltr,
    Rtl,
}

/// What a link can refer to.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Referent {
    Heading,
    /// A numbered figure or table.
    Sequence,
}

pub struct Writer<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
    styles: AutoStyles,
    /// Formatting in effect for text.
    text: BTreeSet<TextStyle>,
    dir: Option<Dir>,
    /// Depth of directly nested block quotes.
    quote_depth: usize,
    /// Quotes in definition lists are indented by at least one step.
    in_definition: bool,
    /// The next paragraph follows something other than a paragraph.
    first_paragraph: bool,
    notes: usize,
    images: usize,
    tables: usize,
    table_captions: usize,
    figure_captions: usize,
    /// The document's language, for the words in captions.
    lang: Option<String>,
    referents: HashMap<String, Referent>,
}

/// Renders a document, returning the body and the fields for the template.
pub fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<(Doc, Context)> {
    let lang = document_lang(opts, &doc.meta);
    let parsed_lang = lang.as_deref().and_then(|l| Lang::parse_or_warn(l, env));
    // Left-to-right is the default and needs no style.
    let dir = match doc.meta.get("dir").and_then(|d| parse_dir(&panoxide_core::util::stringify_meta(d))) {
        Some(d) => Some(d),
        None => parsed_lang.filter(|l| l.is_rtl()).map(|_| Dir::Rtl),
    }
    .filter(|d| *d == Dir::Rtl);
    let mut w = Writer {
        opts,
        env,
        styles: AutoStyles::default(),
        text: BTreeSet::new(),
        dir,
        quote_depth: 0,
        in_definition: false,
        first_paragraph: false,
        notes: 0,
        images: 0,
        tables: 0,
        table_captions: 0,
        figure_captions: 0,
        lang,
        referents: HashMap::new(),
    };
    if opts.has(ext::XREFS_NAME) || opts.has(ext::XREFS_NUMBER) {
        w.referents = collect_referents(&doc.blocks);
    }

    let mut meta = doc.meta.clone();
    let abstract_ = match meta.remove("abstract") {
        Some(MetaValue::MetaBlocks(b)) => b,
        Some(MetaValue::MetaInlines(i)) => vec![Block::Para(i)],
        Some(MetaValue::MetaString(s)) => vec![Block::Para(vec![Inline::Str(s)])],
        _ => Vec::new(),
    };
    // In fragments only the abstract is rendered, which affects numbering.
    if !opts.standalone() {
        meta.clear();
    }
    let cell = std::cell::RefCell::new(&mut w);
    let mut context = meta_context(
        &meta,
        &mut |b| Ok(cell.borrow_mut().inlines(&blocks_to_inlines(b, &[Inline::LineBreak]))?.chomp()),
        &mut |i| Ok(cell.borrow_mut().inlines(i)?.chomp()),
    )?;
    if !abstract_.is_empty() {
        let abstract_ = w.styled_blocks("Abstract", &abstract_)?;
        context.set("abstract", abstract_);
    }
    let body = w.blocks(&doc.blocks)?;
    context.define("toc", opts.table_of_contents);
    context.define("toc-depth", opts.toc_depth.to_string());
    context.define("automatic-styles", w.styles.declarations());
    Ok((body, context))
}

fn parse_dir(s: &str) -> Option<Dir> {
    match s {
        "ltr" => Some(Dir::Ltr),
        "rtl" => Some(Dir::Rtl),
        _ => None,
    }
}

fn attribute<'a>(attr: &'a Attr, key: &str) -> Option<&'a str> {
    attr.2.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// Finds what links in the document can refer to, notes included.
fn collect_referents(blocks: &[Block]) -> HashMap<String, Referent> {
    struct Collector(HashMap<String, Referent>);
    impl Visitor for Collector {
        fn block(&mut self, b: &mut Block) {
            let (id, referent) = match b {
                Block::Header(_, attr, _) => (&mut attr.0, Referent::Heading),
                Block::Figure(attr, ..) | Block::Table(attr, ..) => (&mut attr.0, Referent::Sequence),
                _ => return,
            };
            self.0.insert(std::mem::take(id), referent);
        }
    }
    let mut c = Collector(HashMap::new());
    c.blocks(&mut blocks.to_vec());
    c.0
}

fn alignment(a: Alignment) -> Option<Props> {
    let value = match a {
        Alignment::AlignRight => "end",
        Alignment::AlignCenter => "center",
        Alignment::AlignLeft | Alignment::AlignDefault => return None,
    };
    Some(vec![("fo:text-align", value.into()), ("style:justify-single-word", "false".into())])
}

/// Lists are tight when they begin with a `Plain` block.
fn is_tight(items: &[Vec<Block>]) -> bool {
    matches!(items.first().and_then(|i| i.first()), Some(Block::Plain(_)))
}

impl Writer<'_> {
    // ------------------------------------------------------------ blocks

    fn blocks(&mut self, blocks: &[Block]) -> Result<Doc> {
        let docs = blocks.iter().map(|b| self.block(b)).collect::<Result<Vec<_>>>()?;
        Ok(vcat(docs))
    }

    /// Blocks whose paragraphs all get the given style.
    fn styled_blocks(&mut self, style: &str, blocks: &[Block]) -> Result<Doc> {
        self.styled(style, &[], blocks).map(hcat)
    }

    fn styled(&mut self, style: &str, props: &[(&'static str, String)], blocks: &[Block]) -> Result<Vec<Doc>> {
        // The style is declared even if no paragraph turns out to use it.
        let style = self.paragraph_style(style, props);
        blocks
            .iter()
            .map(|b| match b {
                Block::Plain(i) | Block::Para(i) => self.paragraph(&style, i),
                b => self.block(b),
            })
            .collect()
    }

    /// A paragraph with an already declared style.
    fn paragraph(&mut self, style: &str, inlines: &[Inline]) -> Result<Doc> {
        Ok(inline("text:p", &[("text:style-name", style)], self.inlines(inlines)?))
    }

    /// Name of the style with extra properties and the current text direction.
    fn paragraph_style(&mut self, parent: &str, props: &[(&'static str, String)]) -> String {
        let mut props = props.to_vec();
        match self.dir {
            Some(Dir::Rtl) => props.extend([("style:writing-mode", "rl-tb".into()), ("fo:text-align", "right".into())]),
            Some(Dir::Ltr) => props.extend([("style:writing-mode", "lr-tb".into()), ("fo:text-align", "left".into())]),
            None => {}
        }
        self.styles.paragraph(parent, props)
    }

    fn block(&mut self, b: &Block) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) | Block::Para(i) => {
                let keep_empty = matches!(b, Block::Para(_)) && self.opts.has(ext::EMPTY_PARAGRAPHS);
                if i.is_empty() && !keep_empty {
                    return Ok(Doc::Empty);
                }
                // Notes in the paragraph may change what counts as first.
                let contents = self.inlines(i)?;
                let style = if self.first_paragraph { "First_20_paragraph" } else { "Text_20_body" };
                self.first_paragraph = false;
                let style = self.paragraph_style(style, &[]);
                inline("text:p", &[("text:style-name", &style)], contents)
            }
            Block::LineBlock(ls) => {
                let para = ls.join(&Inline::LineBreak);
                return self.block(&Block::Para(para));
            }
            Block::RawBlock(f, s) => {
                if f == "opendocument" {
                    literal(s)
                } else {
                    self.env.info(format!("Not rendering RawBlock (Format \"{f}\") {}", show_string(s)));
                    Doc::Empty
                }
            }
            Block::Div(attr, bs) => self.div(attr, bs)?,
            Block::Header(level, attr, inlines) => {
                self.first_paragraph = true;
                let contents = self.inlines(inlines)?;
                let contents = bookmark(&attr.0, contents);
                let style = self.paragraph_style(&format!("Heading_20_{level}"), &[]);
                inline("text:h", &[("text:style-name", &style), ("text:outline-level", &level.to_string())], contents)
            }
            Block::BlockQuote(bs) => {
                self.first_paragraph = true;
                self.quote(bs)?
            }
            Block::CodeBlock(attr, s) => {
                self.first_paragraph = true;
                self.code_block(attr, s)
            }
            Block::HorizontalRule => {
                self.first_paragraph = true;
                empty("text:p", &[("text:style-name", "Horizontal_20_Line")])
            }
            Block::BulletList(items) => {
                self.first_paragraph = true;
                let style = if is_tight(items) { "List_20_Bullet_20_Tight" } else { "List_20_Bullet" };
                let mut docs = Vec::with_capacity(items.len());
                for item in items {
                    docs.push(block("text:list-item", &[], self.styled_blocks(style, item)?));
                }
                block("text:list", &[("text:style-name", "List_20_1")], vcat(docs))
            }
            Block::OrderedList(ListAttributes(start, num, delim), items) => {
                self.first_paragraph = true;
                let list_style = self.styles.list(*num, *delim);
                let style = if is_tight(items) { "List_20_Number_20_Tight" } else { "List_20_Number" };
                let mut docs = Vec::with_capacity(items.len());
                for item in items {
                    let mut parts = Vec::with_capacity(item.len());
                    for b in item {
                        parts.push(match b {
                            Block::Plain(i) | Block::Para(i) => {
                                let style = self.paragraph_style(style, &[]);
                                self.paragraph(&style, i)?
                            }
                            b => self.block(b)?,
                        });
                    }
                    docs.push(block("text:list-item", &[], vcat(parts)));
                }
                let start = start.to_string();
                let mut attrs = vec![("text:style-name", list_style.as_str())];
                if start != "1" {
                    attrs.push(("text:start-value", &start));
                }
                block("text:list", &attrs, vcat(docs))
            }
            Block::DefinitionList(items) => {
                self.first_paragraph = true;
                self.in_definition = true;
                let mut docs = Vec::new();
                for (term, defs) in items {
                    let tight = if is_tight(defs) { "_20_Tight" } else { "" };
                    let style = self.paragraph_style(&format!("Definition_20_Term{tight}"), &[]);
                    let contents = self.inlines(term)?;
                    docs.push(inline("text:p", &[("text:style-name", &style)], contents));
                    for def in defs {
                        docs.push(self.styled_blocks(&format!("Definition_20_Definition{tight}"), def)?);
                    }
                }
                // Not restored: after a nested list, quotes are no longer indented.
                self.in_definition = false;
                vcat(docs)
            }
            Block::Table(..) => {
                self.first_paragraph = true;
                self.table(b)?
            }
            Block::Figure(attr, caption, bs) => self.figure(attr, caption, bs)?,
        })
    }

    fn div(&mut self, attr: &Attr, bs: &[Block]) -> Result<Doc> {
        let dir = self.dir;
        if let Some(d) = attribute(attr, "dir").and_then(parse_dir) {
            self.dir = Some(d);
        }
        let contents = self.with_lang(attr, |w| match attribute(attr, "custom-style") {
            Some(style) => w.styled_blocks(style, bs),
            None => w.blocks(bs),
        })?;
        self.dir = dir;
        Ok(if attr.0.is_empty() {
            contents
        } else {
            inline("text:section", &[("text:name", &attr.0)], contents)
        })
    }

    fn quote(&mut self, bs: &[Block]) -> Result<Doc> {
        let indent = self.quote_depth.max(usize::from(self.in_definition));
        let props: Props = if indent == 0 {
            Vec::new()
        } else {
            vec![
                ("fo:margin-left", format!("{:?}in", indent as f64 * 0.5)),
                ("fo:margin-right", "0in".into()),
                ("fo:text-indent", "0in".into()),
                ("style:auto-text-indent", "false".into()),
            ]
        };
        let style = self.paragraph_style("Quotations", &props);
        let mut docs = Vec::with_capacity(bs.len());
        for b in bs {
            docs.push(match b {
                Block::BlockQuote(inner) => {
                    self.quote_depth += 1;
                    let d = self.quote(inner)?;
                    self.quote_depth -= 1;
                    d
                }
                Block::Plain(i) | Block::Para(i) => self.paragraph(&style, i)?,
                b => self.block(b)?,
            });
        }
        Ok(vcat(docs))
    }

    fn code_block(&mut self, attr: &Attr, s: &str) -> Doc {
        let attrs = [("text:style-name", "Preformatted_20_Text")];
        flush(match self.highlight(attr, s) {
            Some(ls) => vcat(ls.into_iter().map(|l| lines("text:p", &attrs, l))),
            None => vcat(code_lines(s).map(|l| inline("text:p", &attrs, spaced_text(l)))),
        })
    }

    /// Highlighted lines of code, if the language is known or the lines are numbered.
    fn highlight(&mut self, attr: &Attr, s: &str) -> Option<Vec<Doc>> {
        if self.opts.highlighting == Highlighting::None {
            return None;
        }
        let token = |t: TokenType, s: &str| {
            inline("text:span", &[("text:style-name", &format!("{t:?}Tok"))], spaced_text(s))
        };
        match panoxide_highlight::try_tokenize(attr, s) {
            Ok(Some(ls)) => Some(ls.iter().map(|l| hcat(l.iter().map(|(t, s)| token(*t, s)))).collect()),
            Ok(None) => panoxide_highlight::first_line_number(attr)
                .map(|_| code_lines(s).map(|l| token(TokenType::Normal, l)).collect()),
            Err(e) => {
                self.env.warn(format!("Could not highlight code block:\n{e}"));
                None
            }
        }
    }

    // ------------------------------------------------------------ captions

    /// A caption paragraph, numbered with `native_numbering`.
    fn caption(&mut self, style: &str, id: &str, caption: &[Inline]) -> Result<Doc> {
        let figure = style == "FigureCaption";
        let contents = self.inlines(caption)?;
        let contents = if self.opts.has(ext::NATIVE_NUMBERING) {
            let term = translations::term(self.env, self.lang.as_deref(), if figure { Term::Figure } else { Term::Table });
            let count = if figure { &mut self.figure_captions } else { &mut self.table_captions };
            *count += 1;
            let sequence = if figure { "Illustration" } else { "Table" };
            let name = if id.is_empty() { format!("ref{sequence}{}", *count - 1) } else { id.to_string() };
            literal(term)
                + " "
                + inline(
                    "text:sequence",
                    &[
                        ("text:ref-name", &name),
                        ("text:name", sequence),
                        ("text:formula", &format!("ooow:{sequence}+1")),
                        ("style:num-format", "1"),
                    ],
                    literal(&count.to_string()),
                )
                + ": "
                + contents
        } else {
            contents
        };
        let style = self.paragraph_style(style, &[]);
        Ok(inline("text:p", &[("text:style-name", &style)], contents))
    }

    fn figure(&mut self, attr: &Attr, caption: &Caption, bs: &[Block]) -> Result<Doc> {
        let caption = blocks_to_inlines(&caption.1, &[Inline::LineBreak]);
        if caption.is_empty() {
            return self.styled_blocks("Figure", bs);
        }
        let contents = self.styled_blocks("FigureWithCaption", bs)?;
        let caption = self.caption("FigureCaption", &attr.0, &caption)?;
        Ok(match self.opts.figure_caption_position {
            CaptionPosition::Above => caption.above(contents),
            CaptionPosition::Below => contents.above(caption),
        })
    }

    // ------------------------------------------------------------ tables

    fn table(&mut self, table: &Block) -> Result<Doc> {
        let Block::Table(attr, caption, specs, head, bodies, foot) = table.clone() else { return Ok(Doc::Empty) };
        let table = panoxide_core::builder::table(attr, caption, specs, head, bodies, foot);
        let Some(t) = table.as_table() else { return Ok(Doc::Empty) };
        self.tables += 1;
        let name = format!("Table{}", self.tables);
        let widths: Vec<f64> =
            t.colspecs.iter().map(|c| if let ColWidth::ColWidth(w) = c.1 { w } else { 0.0 }).collect();
        self.styles.table(&name, &widths);
        let columns = (0..widths.len())
            .map(|i| empty("table:table-column", &[("table:style-name", &format!("{name}.{}", column_name(i)))]));
        let columns = vcat(columns);

        let mut column_styles = |parent: &str| -> Vec<String> {
            let style = |c: &ColSpec| match alignment(c.0) {
                Some(props) => self.styles.new_paragraph(parent, props),
                None => parent.to_string(),
            };
            t.colspecs.iter().map(style).collect()
        };
        let heading = column_styles("Table_20_Heading");
        let contents = column_styles("Table_20_Contents");

        let caption = if t.caption.1.is_empty() {
            Doc::Empty
        } else {
            let caption = blocks_to_inlines(&t.caption.1, &[Inline::LineBreak]);
            self.caption("TableCaption", &t.attr.0, &caption)?
        };

        let mut parts = vec![columns];
        if !t.head.1.is_empty() {
            let rows = self.rows(&t.head.1, "TableHeaderRowCell", &heading, &heading, 0)?;
            parts.push(block("table:table-header-rows", &[], vcat(rows)));
        }
        for TableBody(_, row_head, h, b) in t.bodies {
            parts.extend(self.rows(h, "TableRowCell", &heading, &heading, 0)?);
            parts.extend(self.rows(b, "TableRowCell", &heading, &contents, *row_head as usize)?);
        }
        parts.extend(self.rows(&t.foot.1, "TableRowCell", &heading, &contents, 0)?);
        let table = block("table:table", &[("table:name", &name), ("table:style-name", &name)], vcat(parts));
        Ok(match self.opts.table_caption_position {
            CaptionPosition::Above => caption.above(table),
            CaptionPosition::Below => table.above(caption),
        })
    }

    /// Rows of a table section. The first `row_head` columns use the heading
    /// styles. A cell gets the style at its position in the row, which is not
    /// its column when cells before it span several columns or rows.
    fn rows(
        &mut self,
        rows: &[Row],
        cell_style: &str,
        heading: &[String],
        contents: &[String],
        row_head: usize,
    ) -> Result<Vec<Doc>> {
        // Rows still covered in each column by cells from above.
        let mut covered = vec![0i64; contents.len()];
        let mut out = Vec::with_capacity(rows.len());
        for Row(_, cells) in rows {
            let mut col = 0;
            let mut docs = Vec::with_capacity(cells.len());
            let skip = |col: &mut usize, covered: &mut [i64]| {
                while *col < covered.len() && covered[*col] > 0 {
                    covered[*col] -= 1;
                    *col += 1;
                }
            };
            for (i, Cell(_, align, row_span, col_span, bs)) in cells.iter().enumerate() {
                skip(&mut col, &mut covered);
                let styles = if col < row_head { heading } else { contents };
                let mut attrs = vec![("table:style-name", cell_style), ("office:value-type", "string")];
                let (cs, rs) = (col_span.to_string(), row_span.to_string());
                if *col_span > 1 {
                    attrs.push(("table:number-columns-spanned", &cs));
                }
                if *row_span > 1 {
                    attrs.push(("table:number-rows-spanned", &rs));
                }
                let props = alignment(*align).unwrap_or_default();
                let style = styles.get(i).map_or("Table_20_Contents", String::as_str);
                let contents = hcat(self.styled(style, &props, bs)?);
                docs.push(block("table:table-cell", &attrs, contents));
                for _ in 0..*col_span {
                    if col < covered.len() {
                        covered[col] = row_span - 1;
                        col += 1;
                    }
                }
            }
            skip(&mut col, &mut covered);
            out.push(block("table:table-row", &[], vcat(docs)));
        }
        Ok(out)
    }

    // ------------------------------------------------------------ inlines

    fn with_style<T>(&mut self, style: TextStyle, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let added = self.text.insert(style.clone());
        let r = f(self);
        if added {
            self.text.remove(&style);
        }
        r
    }

    fn with_lang<T>(&mut self, attr: &Attr, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        match attribute(attr, "lang").and_then(|l| Lang::parse_or_warn(l, self.env)) {
            Some(l) => self.with_style(TextStyle::Lang(l), f),
            None => f(self),
        }
    }

    /// Text with the formatting in effect.
    fn formatted(&mut self, text: Doc) -> Doc {
        if self.text.is_empty() {
            return text;
        }
        let style = self.styles.text(&self.text);
        inline("text:span", &[("text:style-name", &style)], text)
    }

    fn inlines(&mut self, v: &[Inline]) -> Result<Doc> {
        let mut out = Doc::Empty;
        let mut i = 0;
        while i < v.len() {
            let start = i;
            let mut text = Doc::Empty;
            while let Some(d) = v.get(i).and_then(|x| self.plain_text(x)) {
                text += d;
                i += 1;
            }
            if i > start {
                out += self.formatted(text);
            } else {
                out += self.inline(&v[i])?;
                i += 1;
            }
        }
        Ok(out)
    }

    /// Inlines that are just text; runs of them share one span.
    fn plain_text(&self, i: &Inline) -> Option<Doc> {
        Some(match i {
            Inline::Str(s) => spaced_text(s),
            Inline::Space => space(),
            Inline::SoftBreak if self.opts.wrap == WrapOption::Preserve => Doc::NewLine,
            Inline::SoftBreak => space(),
            _ => return None,
        })
    }

    fn inline(&mut self, i: &Inline) -> Result<Doc> {
        match i {
            Inline::Str(_) | Inline::Space | Inline::SoftBreak => self.inlines(std::slice::from_ref(i)),
            Inline::LineBreak => Ok(empty("text:line-break", &[])),
            Inline::Emph(v) => self.with_style(TextStyle::Italic, |w| w.inlines(v)),
            Inline::Strong(v) => self.with_style(TextStyle::Bold, |w| w.inlines(v)),
            Inline::Underline(v) => self.with_style(TextStyle::Underline, |w| w.inlines(v)),
            Inline::Strikeout(v) => self.with_style(TextStyle::Strikeout, |w| w.inlines(v)),
            Inline::Superscript(v) => self.with_style(TextStyle::Superscript, |w| w.inlines(v)),
            Inline::Subscript(v) => self.with_style(TextStyle::Subscript, |w| w.inlines(v)),
            Inline::SmallCaps(v) => self.with_style(TextStyle::SmallCaps, |w| w.inlines(v)),
            Inline::Quoted(q, v) => {
                let (open, close) = match q {
                    QuoteType::SingleQuote => ("‘", "’"),
                    QuoteType::DoubleQuote => ("“", "”"),
                };
                Ok(literal(open) + self.inlines(v)? + close)
            }
            Inline::Cite(_, v) => self.inlines(v),
            Inline::Code(attr, s) => {
                let contents = match self.highlight(attr, s) {
                    Some(ls) => hcat(ls),
                    None => spaced_text(s),
                };
                Ok(inline("text:span", &[("text:style-name", "Source_20_Text")], contents))
            }
            Inline::Math(kind, tex) => match panoxide_math::tex_to_inlines(*kind, tex) {
                Ok(v) => self.inlines(&v),
                Err(e) => {
                    self.env.warn(math_warning(tex, &e));
                    let d = if *kind == MathType::DisplayMath { "$$" } else { "$" };
                    self.inlines(&[Inline::Str(format!("{d}{tex}{d}"))])
                }
            },
            Inline::RawInline(f, s) => Ok(if f == "opendocument" {
                literal(s)
            } else {
                self.env.info(format!("Not rendering RawInline (Format \"{f}\") {}", show_string(s)));
                Doc::Empty
            }),
            Inline::Link(_, v, Target(url, title)) => self.link(v, url, title),
            Inline::Image(attr, _, Target(url, _)) => Ok(self.image(attr, url)),
            Inline::Note(bs) => self.note(bs),
            Inline::Span(attr, v) => self.span(attr, v),
        }
    }

    fn span(&mut self, attr: &Attr, v: &[Inline]) -> Result<Doc> {
        let style = match attribute(attr, "custom-style") {
            Some(s) => Some(s),
            None if attr.0.is_empty() && attr.1 == ["mark"] && attr.2.is_empty() => Some("Highlighted"),
            None => None,
        };
        let contents = self.with_lang(attr, |w| w.inlines(v))?;
        let contents = match style {
            Some(s) => inline("text:span", &[("text:style-name", s)], contents),
            None => contents,
        };
        if contents.is_empty() && !attr.0.is_empty() {
            return Ok(empty("text:bookmark", &[("text:name", &attr.0)]));
        }
        Ok(bookmark(&attr.0, contents))
    }

    fn link(&mut self, v: &[Inline], url: &str, title: &str) -> Result<Doc> {
        let contents = self.inlines(v)?;
        if let Some((id, referent)) = url.strip_prefix('#').and_then(|id| Some((id, *self.referents.get(id)?))) {
            let (tag, name, number) = match referent {
                Referent::Heading => ("text:bookmark-ref", "text", "number"),
                Referent::Sequence => ("text:sequence-ref", "caption", "value"),
            };
            let reference =
                |format, d| inline(tag, &[("text:reference-format", format), ("text:ref-name", id)], d);
            let number = self.opts.has(ext::XREFS_NUMBER).then(|| reference(number, Doc::Empty));
            let name = self.opts.has(ext::XREFS_NAME).then(|| reference(name, contents));
            return Ok(match (number, name) {
                (Some(a), Some(b)) => a + empty("text:s", &[]) + b,
                (a, b) => a.or(b).unwrap_or_default(),
            });
        }
        let contents = inline("text:span", &[("text:style-name", "Definition")], contents);
        Ok(inline("text:a", &[("xlink:type", "simple"), ("xlink:href", url), ("office:name", title)], contents))
    }

    fn image(&mut self, attr: &Attr, url: &str) -> Doc {
        self.images += 1;
        let name = format!("img{}", self.images);
        let mut attrs = vec![("draw:name", name.as_str()), ("text:anchor-type", "as-char")];
        for (key, value) in &attr.2 {
            let name = match key.as_str() {
                "width" => "svg:width",
                "height" => "svg:height",
                "rel-width" => "style:rel-width",
                "rel-height" => "style:rel-height",
                _ => continue,
            };
            attrs.push((name, value));
        }
        let image = empty(
            "draw:image",
            &[
                ("xlink:href", url),
                ("xlink:type", "simple"),
                ("xlink:show", "embed"),
                ("xlink:actuate", "onLoad"),
            ],
        );
        inline("draw:frame", &attrs, image)
    }

    fn note(&mut self, bs: &[Block]) -> Result<Doc> {
        let n = self.notes;
        self.notes += 1;
        let text = std::mem::take(&mut self.text);
        let contents = self.styled_blocks("Footnote", bs)?;
        self.text = text;
        Ok(inline(
            "text:note",
            &[("text:id", &format!("ftn{n}")), ("text:note-class", "footnote")],
            inline("text:note-citation", &[], literal(&(n + 1).to_string())) + inline("text:note-body", &[], contents),
        ))
    }
}

/// Encloses contents in a bookmark unless the name is empty.
fn bookmark(name: &str, contents: Doc) -> Doc {
    if name.is_empty() {
        return contents;
    }
    let attrs = [("text:name", name)];
    empty("text:bookmark-start", &attrs) + contents + empty("text:bookmark-end", &attrs)
}

/// Lines of a code block; a final newline does not start another line.
fn code_lines(s: &str) -> impl Iterator<Item = &str> {
    let count = if s.is_empty() { 0 } else { usize::MAX };
    s.strip_suffix('\n').unwrap_or(s).split('\n').take(count)
}
