//! Writer for the ms macros, see groff_ms(7). Links, bookmarks and the table of
//! contents of PDF output use the pdfmark macros.

use super::roff::{break_sentences, column_formats, column_width, token_style, tokenize, trim_end, Escape, Font};
use panoxide_core::ast::{Attr, Block, Caption, Inline, MathType, Meta, MetaValue, Pandoc, QuoteType, Table, Target};
use panoxide_core::image::Dimension;
use panoxide_core::util::{blocks_to_inlines, stringify, stringify_meta};
use panoxide_core::{Env, Highlighting, Output, Result, WrapOption, WriterOptions};
use panoxide_highlight::{SourceLine, Style, TokenType};
use panoxide_layout::{cr, literal, nowrap, Doc};
use panoxide_template::Context;
use panoxide_writer::{list_markers, math_warning, meta_inlines, SimpleTable};
use std::cell::RefCell;
use std::fmt::Write;

/// Writes `ms`.
pub fn write_ms(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let style = match &opts.highlighting {
        Highlighting::Style(name) => panoxide_highlight::style(name).ok(),
        _ => None,
    };
    let engine = opts.variables.get("pdf-engine").and_then(|v| v.as_str());
    let mut w = Ms {
        opts,
        env,
        escape: Escape { hyphens: false, ascii: opts.ascii },
        style,
        pdf: engine.is_some(),
        groff: engine == Some("groff"),
        font: Font::default(),
        small_caps: false,
        first_paragraph: true,
        notes: Vec::new(),
        inline_math: false,
        highlighted: false,
    };
    let mut ctx = if opts.standalone() {
        let cell = RefCell::new(&mut w);
        let mut ctx = panoxide_template::meta_context(&doc.meta, &mut |b| cell.borrow_mut().blocks(b), &mut |i| {
            Ok(cell.borrow_mut().text(i)?.chomp())
        })?;
        if let Some(title @ MetaValue::MetaBlocks(_)) = doc.meta.get("title") {
            ctx.define("title", w.text(&meta_inlines(Some(title)))?);
        }
        ctx
    } else {
        Context::new()
    };
    let body = w.blocks(&doc.blocks)?;
    ctx.define("toc", opts.table_of_contents);
    ctx.define("title-meta", w.escape.text(&stringify(&meta_inlines(doc.meta.get("title")))));
    ctx.define("author-meta", w.escape.text(&authors(&doc.meta)));
    ctx.define("hyphenate", true);
    ctx.define("has-inline-math", w.inline_math);
    if let (true, Some(style)) = (w.highlighted, &w.style) {
        ctx.define("highlighting-macros", highlighting_macros(style));
    }
    panoxide_template::finish(opts, w.env, trim_end(body), ctx)
}

fn authors(meta: &Meta) -> String {
    match meta.get("author") {
        Some(MetaValue::MetaList(l)) => l.iter().map(stringify_meta).collect::<Vec<_>>().join("; "),
        Some(a) => stringify_meta(a),
        None => String::new(),
    }
}

struct Ms<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
    escape: Escape,
    style: Option<Style>,
    /// Emit links and bookmarks.
    pdf: bool,
    /// groff converts bookmark titles itself.
    groff: bool,
    font: Font,
    small_caps: bool,
    /// The next paragraph starts a run of paragraphs and is not indented.
    first_paragraph: bool,
    /// Footnotes whose reference has been written, waiting for the end of the word.
    notes: Vec<Vec<Block>>,
    inline_math: bool,
    highlighted: bool,
}

impl Ms<'_> {
    fn blocks(&mut self, blocks: &[Block]) -> Result<Doc> {
        blocks.iter().map(|b| self.block(b)).collect()
    }

    fn block(&mut self, block: &Block) -> Result<Doc> {
        Ok(match block {
            Block::Plain(x) => self.lines(x)?,
            Block::Para(x) => {
                let start = if self.first_paragraph { ".LP" } else { ".PP" };
                self.first_paragraph = false;
                literal(start) + cr() + self.lines(x)?
            }
            Block::LineBlock(lines) => {
                self.first_paragraph = true;
                self.block(&Block::Para(lines.join(&Inline::LineBreak)))?
            }
            Block::Div(attr, x) if attr.1.iter().any(|c| c == "csl-bib-body") => self.bibliography(attr, x)?,
            Block::Div(attr, x) if attr.1.iter().any(|c| c == "csl-entry") => {
                let mut out = literal(".CSLENTRY") + cr();
                for b in x {
                    out += if let Block::Para(p) = b { self.bibliography_entry(p)? } else { self.block(b)? };
                }
                out
            }
            Block::Div(attr, x) => {
                let anchor = self.anchor(&attr.0);
                self.first_paragraph = true;
                let body = self.blocks(x)?;
                self.first_paragraph = true;
                anchor + body
            }
            Block::Figure(attr, Caption(_, caption), x) => match &x[..] {
                [Block::Plain(p)] if matches!(p[..], [Inline::Image(..)]) => {
                    let Inline::Image(image, _, Target(url, _)) = &p[0] else { unreachable!() };
                    self.figure(&attr.0, caption, image, url)?
                }
                _ => self.block(&Block::Div(attr.clone(), x.clone()))?,
            },
            Block::RawBlock(f, s) if f == "ms" => literal(s) + cr(),
            Block::RawBlock(..) => Doc::Empty,
            Block::HorizontalRule => {
                self.first_paragraph = false;
                literal(".HLINE") + cr()
            }
            Block::Header(level, attr, x) => self.heading(*level, attr, x)?,
            Block::CodeBlock(attr, s) => {
                self.first_paragraph = true;
                let code = match self.highlight(attr, s) {
                    Some(lines) => self.highlighted_code(&lines),
                    None => self.escape.inline(s),
                };
                literal(".IP") + cr() + ".nf" + cr() + "\\f[C]" + cr() + code + cr() + "\\f[]" + cr() + ".fi" + cr()
            }
            Block::BlockQuote(x) => {
                self.first_paragraph = true;
                let body = self.blocks(x)?;
                self.first_paragraph = true;
                literal(".QS") + cr() + body + cr() + ".QE" + cr()
            }
            Block::Table(..) => self.table(&block.as_table().unwrap())?,
            Block::BulletList(items) => {
                let body = items.iter().map(|it| self.bullet_item(it)).collect::<Result<Doc>>()?;
                self.first_paragraph = true;
                body
            }
            Block::OrderedList(attrs, items) => {
                let markers: Vec<String> = list_markers(attrs).take(items.len()).collect();
                let width = 1 + markers.iter().map(String::len).max().unwrap_or(0);
                let items = items.iter().zip(&markers);
                let body = items
                    .map(|(it, m)| self.ordered_item(&format!("{m:>width$}"), width + 1, it))
                    .collect::<Result<Doc>>()?;
                self.first_paragraph = true;
                body
            }
            Block::DefinitionList(items) => {
                let body = items.iter().map(|(t, d)| self.definition(t, d)).collect::<Result<Doc>>()?;
                self.first_paragraph = true;
                body
            }
        })
    }

    /// A paragraph without its opening macro.
    fn lines(&mut self, x: &[Inline]) -> Result<Doc> {
        Ok(break_sentences(self.text(x)?) + cr())
    }

    fn anchor(&self, id: &str) -> Doc {
        if self.pdf && !id.is_empty() {
            literal(&format!(".pdfhref M \"{}\"", ascii_identifier(id))) + cr()
        } else {
            Doc::Empty
        }
    }

    /// Defines the macros used by the entries of a bibliography.
    fn bibliography(&mut self, attr: &Attr, entries: &[Block]) -> Result<Doc> {
        let spacing = attr.2.iter().find(|(k, _)| k == "entry-spacing").and_then(|(_, v)| v.parse::<i64>().ok());
        let hanging = attr.1.iter().any(|c| c == "hanging-indent");
        Ok(self.anchor(&attr.0)
            + literal(".nr PI 3n\n.de CSLENTRY\n")
            + if spacing.is_some_and(|n| n > 0) { ".sp\n" } else { "" }
            + literal("..\n.de CSLP\n")
            + if hanging { ".XP" } else { ".LP" }
            + "\n..\n"
            + self.blocks(entries)?)
    }

    fn bibliography_entry(&mut self, x: &[Inline]) -> Result<Doc> {
        let class = |i: Option<&Inline>, name: &str| matches!(i, Some(Inline::Span(attr, _)) if attr.1.iter().any(|c| c == name));
        let mut out = Doc::Empty;
        if !class(x.first(), "csl-left-margin") && !class(x.first(), "csl-block") {
            out += literal(".CSLP") + cr();
        }
        let mut i = 0;
        while i < x.len() {
            let text = self.inline(&x[i])?;
            if class(x.get(i), "csl-left-margin") && class(x.get(i + 1), "csl-right-inline") {
                i += 1;
                out += cr() + ".IP \"" + nowrap(text) + "\" 5" + cr() + self.inline(&x[i])?;
            } else if class(x.get(i), "csl-left-margin") || class(x.get(i), "csl-block") {
                out += cr() + ".LP" + cr() + text;
            } else {
                out += text;
            }
            i += 1;
        }
        Ok(out + cr())
    }

    fn figure(&mut self, id: &str, caption: &[Block], image: &Attr, url: &str) -> Result<Doc> {
        self.first_paragraph = true;
        let caption = self.anchor(id) + self.blocks(caption)?;
        self.first_paragraph = true;
        let include = match image_macro(url) {
            Some(m) => m.to_string(),
            None => "\\\" .IMAGE".to_string(),
        };
        // `.ce` centers a number of input lines. A last inline that ends its
        // line counts for one more.
        let ended = matches!(&caption, Doc::Concat(v) if v.ends_with(&[Doc::CarriageReturn, Doc::CarriageReturn]));
        let lines = caption.render(None).lines().count().max(1) + usize::from(ended);
        Ok(literal(&(include + &self.image_arguments(image, url)))
            + cr()
            + literal(&format!(".ce {lines}"))
            + cr()
            + caption
            + cr()
            + ".sp 1"
            + cr())
    }

    fn image_arguments(&self, attr: &Attr, url: &str) -> String {
        let size = |name| Some(Dimension::from_attr(attr, name)?.points(self.opts.dpi.into()) as i64);
        let mut s = format!(" \"{url}\"");
        if let Some(w) = size("width") {
            let _ = write!(s, " \"{w}p\"");
            if let Some(h) = size("height") {
                let _ = write!(s, " \"{h}p\"");
            }
        }
        s
    }

    fn heading(&mut self, level: i64, attr: &Attr, x: &[Inline]) -> Result<Doc> {
        let numbered = self.opts.number_sections && !attr.1.iter().any(|c| c == "unnumbered");
        let x = on_one_line(x);
        self.first_paragraph = true;
        self.font.heading = true;
        let text = self.text(&x);
        self.font.heading = false;
        let text = text?;
        let mut out =
            literal(&format!("{} {level}", if numbered { ".NH" } else { ".SH" })) + cr() + text.clone() + cr();
        if !self.pdf {
            return Ok(out);
        }
        let number = if numbered { "\\*[SN]  " } else { "" };
        out += literal(&format!(".pdfhref O {level} \"{number}{}\"", self.bookmark(&x)?)) + cr();
        out += self.anchor(&attr.0);
        if self.opts.table_of_contents && level <= self.opts.toc_depth {
            let tabs = "\t".repeat(level.max(0) as usize);
            let number = if numbered { "\\*[SN]\\~\\~" } else { "" };
            out += literal(".XS") + cr();
            out += literal(&format!(".pdfhref L -D \"{}\" \\", ascii_identifier(&attr.0))) + cr();
            out += literal(&format!(" -- \"{tabs}{number}")) + nowrap(text) + "\"" + cr() + ".XE" + cr();
        }
        Ok(out)
    }

    /// Plain text of a heading for the PDF outline.
    fn bookmark(&mut self, x: &[Inline]) -> Result<String> {
        let doc = Pandoc::new(Meta::new(), vec![Block::Plain(x.to_vec())]);
        let opts = WriterOptions { format: "plain".into(), wrap: WrapOption::None, ..Default::default() };
        let Output::Text(text) = panoxide_markdown_writer::write_plain(&doc, &opts, self.env)? else {
            unreachable!("plain output is text")
        };
        let text = text.trim_end();
        if self.groff || text.chars().all(|c| c.is_ascii() && !"\"()\\".contains(c)) {
            return Ok(text.to_string());
        }
        // A PDF string in UTF-16BE.
        let mut out = String::from("\\376\\377");
        for unit in text.encode_utf16() {
            for byte in unit.to_be_bytes() {
                match byte {
                    b'(' | b')' | b'\\' => _ = write!(out, "\\{byte:03o}"),
                    b if unit < 0x80 && b != 0 => out.push(b as char),
                    b => _ = write!(out, "\\{b:03o}"),
                }
            }
        }
        Ok(out)
    }

    fn indented(&mut self, by: usize, body: Doc) -> Doc {
        literal(&format!(".RS {by}")) + cr() + body + cr() + ".RE" + cr()
    }

    fn bullet_item(&mut self, item: &[Block]) -> Result<Doc> {
        Ok(match item {
            [] => Doc::Empty,
            [Block::Para(x) | Block::Plain(x), rest @ ..] => {
                let first = literal(".IP \\(bu 3") + cr() + self.lines(x)?;
                if rest.is_empty() {
                    return Ok(first);
                }
                let rest = self.blocks(rest)?;
                first + self.indented(3, rest)
            }
            [first, rest @ ..] => {
                let body = self.block(first)? + self.blocks(rest)?;
                literal("\\(bu ") + self.indented(3, body)
            }
        })
    }

    fn first_block(&mut self, b: &Block) -> Result<Doc> {
        match b {
            Block::Para(x) => self.lines(x),
            b => self.block(b),
        }
    }

    fn ordered_item(&mut self, marker: &str, indent: usize, item: &[Block]) -> Result<Doc> {
        let Some((first, rest)) = item.split_first() else { return Ok(Doc::Empty) };
        let out = literal(&format!(".IP \"{marker}\" {indent}")) + cr() + self.first_block(first)?;
        if rest.is_empty() {
            return Ok(out);
        }
        let rest = self.blocks(rest)?;
        Ok(out + self.indented(indent, rest))
    }

    fn definition(&mut self, term: &[Inline], definitions: &[Vec<Block>]) -> Result<Doc> {
        let term = self.with_font(|f| &mut f.bold, |w| w.text(&on_one_line(term)))?;
        let mut out = literal(".IP \"") + nowrap(term) + "\" 3" + cr();
        for d in definitions {
            let (first, rest) = match d.split_first() {
                Some((first, rest)) => {
                    let rest = self.blocks(rest)?;
                    (self.first_block(first)?, rest)
                }
                None => Default::default(),
            };
            out += first + self.indented(3, rest);
        }
        Ok(out)
    }

    fn table(&mut self, table: &Table) -> Result<Doc> {
        let caption = self.text(&blocks_to_inlines(&table.caption.1, &[Inline::LineBreak]))?;
        let t = SimpleTable::new(table);
        let widths = t.widths.iter().any(|w| *w > 0.0);
        let mut out = literal(".PP") + cr() + caption + cr() + ".na" + cr();
        if widths {
            out += literal(".nr LLold \\n[LL]") + cr();
        }
        out += literal(".TS") + cr() + "delim(@@) tab(\t);" + cr();
        out += column_formats(&t.alignments, &t.widths, false) + cr();
        if t.has_header() {
            out += self.row(&t.header, None)? + "_" + cr();
        }
        for r in &t.rows {
            out += self.row(r, widths.then_some(&t.widths))?;
        }
        out += literal(".TE") + cr();
        if widths {
            out += literal(".nr LL \\n[LLold]") + cr();
        }
        self.first_paragraph = true;
        Ok(out + ".ad" + cr())
    }

    fn row(&mut self, cells: &[Vec<Block>], widths: Option<&Vec<f64>>) -> Result<Doc> {
        let mut out = literal("T{") + cr();
        for (i, c) in cells.iter().enumerate() {
            if i > 0 {
                out += literal("T}\tT{") + cr();
            }
            if let Some(w) = widths {
                out += literal(&format!(".nr LL {}", column_width(w[i]))) + cr();
            }
            out += self.blocks(c)? + cr();
        }
        Ok(out + "T}" + cr())
    }

    fn highlight(&mut self, attr: &Attr, s: &str) -> Option<Vec<SourceLine>> {
        self.style.as_ref()?;
        let lines = tokenize(attr, s)?;
        self.highlighted = true;
        Some(lines)
    }

    fn highlighted_code(&self, lines: &[SourceLine]) -> Doc {
        let mut out = String::new();
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            } else if line.first().is_some_and(|(_, text)| text.starts_with('.')) {
                out.push_str("\\&");
            }
            for (kind, text) in line {
                let _ = write!(out, "\\*[{kind:?}Tok \"{}\"]", self.escape.text(text));
            }
        }
        literal(&out)
    }

    /// Inlines followed by their footnotes.
    fn text(&mut self, inlines: &[Inline]) -> Result<Doc> {
        Ok(self.inlines(inlines)? + self.footnotes()?)
    }

    fn footnotes(&mut self) -> Result<Doc> {
        let mut out = Doc::Empty;
        for note in std::mem::take(&mut self.notes).into_iter().rev() {
            let body = match note.split_first() {
                Some((first, rest)) => self.first_block(first)? + self.blocks(rest)?,
                None => Doc::Empty,
            };
            out += cr() + ".FS" + cr() + body + cr() + ".FE" + cr();
        }
        Ok(out)
    }

    fn inlines(&mut self, inlines: &[Inline]) -> Result<Doc> {
        inlines.iter().map(|i| self.inline(i)).collect()
    }

    /// Switches one font attribute for the text written by `f`.
    fn with_font(
        &mut self,
        toggle: fn(&mut Font) -> &mut bool,
        f: impl FnOnce(&mut Self) -> Result<Doc>,
    ) -> Result<Doc> {
        let flag = toggle(&mut self.font);
        *flag = !*flag;
        let open = literal(self.font.select());
        let text = f(self)?;
        let flag = toggle(&mut self.font);
        *flag = !*flag;
        Ok(open + text + self.font.select())
    }

    fn inline(&mut self, inline: &Inline) -> Result<Doc> {
        Ok(match inline {
            Inline::Str(s) if self.small_caps => self.small_capitals(s),
            Inline::Str(s) => self.escape.inline(s),
            Inline::Emph(x) | Inline::Underline(x) => self.with_font(|f| &mut f.italic, |w| w.inlines(x))?,
            Inline::Strong(x) => self.with_font(|f| &mut f.bold, |w| w.inlines(x))?,
            Inline::Code(attr, s) => self.with_font(
                |f| &mut f.code,
                |w| {
                    Ok(match w.highlight(attr, s) {
                        Some(lines) => w.highlighted_code(&lines),
                        None => w.escape.inline(s),
                    })
                },
            )?,
            Inline::Strikeout(x) => literal("\\m[strikecolor]") + self.inlines(x)? + "\\m[]",
            Inline::Superscript(x) => literal("\\*{") + self.inlines(x)? + "\\*}",
            Inline::Subscript(x) => literal("\\*<") + self.inlines(x)? + "\\*>",
            Inline::SmallCaps(x) => {
                self.small_caps = !self.small_caps;
                let text = self.inlines(x);
                self.small_caps = !self.small_caps;
                text?
            }
            Inline::Cite(_, x) | Inline::Span(_, x) => self.inlines(x)?,
            Inline::Quoted(QuoteType::SingleQuote, x) => literal("`") + self.inlines(x)? + "'",
            Inline::Quoted(QuoteType::DoubleQuote, x) => literal("\\(lq") + self.inlines(x)? + "\\(rq",
            Inline::Space | Inline::SoftBreak if !self.notes.is_empty() => self.footnotes()?,
            Inline::SoftBreak if self.opts.wrap == WrapOption::Preserve => cr(),
            Inline::Space | Inline::SoftBreak => Doc::BreakingSpace,
            Inline::LineBreak => cr() + ".br" + cr(),
            Inline::RawInline(f, s) if f == "ms" => literal(s),
            Inline::RawInline(..) => Doc::Empty,
            Inline::Math(kind, tex) => self.math(*kind, tex),
            Inline::Link(_, x, _) if !self.pdf => self.inlines(&on_one_line(x))?,
            Inline::Link(_, x, Target(url, _)) => {
                let target = match url.strip_prefix('#') {
                    Some(id) => format!("L -D \"{}\"", ascii_identifier(id)),
                    None => format!("W -D \"{}\"", percent_encode(url)),
                };
                literal("\\c")
                    + cr()
                    + literal(&format!(".pdfhref {target} -A \"\\c\" \\"))
                    + cr()
                    + " -- \""
                    + nowrap(self.text(&on_one_line(x))?)
                    + "\""
                    + cr()
                    + "\\&"
            }
            Inline::Image(attr, alt, Target(url, _)) => {
                let image = match image_macro(url) {
                    Some(m) => m.to_string() + &self.image_arguments(attr, url),
                    None => {
                        let alt = self.escape.text(&stringify(alt));
                        format!("[IMAGE: {alt}] \\\"{}", self.image_arguments(attr, url))
                    }
                };
                cr() + literal(&image) + cr()
            }
            Inline::Note(x) => {
                self.notes.push(x.clone());
                literal("\\**")
            }
        })
    }

    /// Lowercase letters become smaller capitals.
    fn small_capitals(&self, s: &str) -> Doc {
        let mut out = Doc::Empty;
        let mut rest = s;
        while let Some(c) = rest.chars().next() {
            let lower = c.is_lowercase();
            let (run, tail) = rest.split_at(rest.find(|c: char| c.is_lowercase() != lower).unwrap_or(rest.len()));
            out += if lower {
                literal("\\s-2") + self.escape.inline(&run.to_uppercase()) + "\\s0"
            } else {
                self.escape.inline(run)
            };
            rest = tail;
        }
        out
    }

    fn math(&mut self, kind: MathType, tex: &str) -> Doc {
        let eqn = panoxide_math::tex_to_eqn(kind, tex);
        if let Err(e) = &eqn {
            self.env.warn(math_warning(tex, e));
        }
        self.inline_math |= kind == MathType::InlineMath;
        match (kind, eqn) {
            (MathType::InlineMath, Ok(eqn)) => literal(&format!("@{eqn}@")),
            (MathType::DisplayMath, Ok(eqn)) => cr() + ".EQ" + cr() + literal(&eqn) + cr() + ".EN" + cr(),
            (MathType::InlineMath, Err(_)) => literal(&format!("${}$", self.escape.text(tex))),
            (MathType::DisplayMath, Err(_)) => {
                cr() + ".RS 3" + cr() + literal(&format!("$${}$$", self.escape.text(tex))) + cr() + ".RE"
            }
        }
    }
}

/// The macro that includes an image of this type.
fn image_macro(url: &str) -> Option<&'static str> {
    match url.rsplit_once('.')?.1 {
        "ps" | "eps" => Some(".PSPIC"),
        "pdf" => Some(".PDFPIC"),
        _ => None,
    }
}

/// PDF destination names are ASCII.
fn ascii_identifier(id: &str) -> String {
    let mut out = String::new();
    for c in id.chars() {
        let folded =
            if c.is_ascii() { c.to_string() } else { panoxide_core::util::to_ascii_identifier(&c.to_string()) };
        if folded.is_empty() || c == '/' {
            let _ = write!(out, "_u{}_", c as u32);
        } else {
            out.push_str(&folded);
        }
    }
    out
}

fn percent_encode(url: &str) -> String {
    let mut out = String::new();
    for b in url.bytes() {
        if b <= b' ' || b >= 0x7f || b"\"<>@\\^`{|}".contains(&b) {
            let _ = write!(out, "%{b:02X}");
        } else {
            out.push(b as char);
        }
    }
    out
}

/// Colors and one string definition per token class.
fn highlighting_macros(style: &Style) -> String {
    let mut colors: Vec<&str> = Vec::new();
    let general = [&style.default_color, &style.background, &style.line_number_color, &style.line_number_background];
    let tokens = style.tokens.iter().flat_map(|(_, t)| [&t.color, &t.background]);
    for c in general.into_iter().chain(tokens).flatten() {
        let c = c.trim_start_matches('#');
        if !colors.contains(&c) {
            colors.push(c);
        }
    }
    let mut out = String::new();
    for c in colors {
        let _ = writeln!(out, ".defcolor {c} rgb #{c}");
    }
    for kind in TOKEN_TYPES {
        let t = token_style(style, kind).cloned().unwrap_or_default();
        let font = match (t.bold, t.italic) {
            (true, true) => "CBI",
            (true, false) => "CB",
            (false, true) => "CI",
            (false, false) => "",
        };
        let (mut open, mut close) = (String::new(), String::new());
        if let Some(c) = t.color.as_ref().or(style.default_color.as_ref()) {
            open = format!("\\\\m[{}]", c.trim_start_matches('#'));
            close = "\\\\m[]".into();
        }
        if !font.is_empty() {
            open += &format!("\\\\f[{font}]");
            close = "\\\\f[C]".to_string() + &close;
        }
        let _ = writeln!(out, ".ds {kind:?}Tok \\&{open}\\\\$1{close}");
    }
    out.truncate(out.trim_end().len());
    out
}

/// `x` with its own line breaks, though not nested ones, as spaces.
fn on_one_line(x: &[Inline]) -> Vec<Inline> {
    let space = |i: &Inline| match i {
        Inline::LineBreak | Inline::SoftBreak => Inline::Space,
        i => i.clone(),
    };
    x.iter().map(space).collect()
}

const TOKEN_TYPES: [TokenType; 31] = {
    use TokenType::*;
    [
        Keyword,
        DataType,
        DecVal,
        BaseN,
        Float,
        Constant,
        Char,
        SpecialChar,
        String,
        VerbatimString,
        SpecialString,
        Import,
        Comment,
        Documentation,
        Annotation,
        CommentVar,
        Other,
        Function,
        Variable,
        ControlFlow,
        Operator,
        BuiltIn,
        Extension,
        Preprocessor,
        Attribute,
        RegionMarker,
        Information,
        Warning,
        Alert,
        Error,
        Normal,
    ]
};
