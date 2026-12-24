//! Writer for the Rich Text Format, see the RTF Specification 1.9.1.

use panoxide_core::ast::{
    Alignment, Attr, Block, Caption, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, Pandoc,
    QuoteType, Table, Target,
};
use panoxide_core::image::{image_size, Dimension};
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::{resource, Env, Output, Result, WriterOptions};
use panoxide_layout::literal;
use panoxide_template::Context;
use panoxide_writer::toc::{toc_to_list, toc_tree};
use panoxide_writer::{has_title_block, list_marker, make_sections, math_warning, SectionOptions, SimpleTable};
use std::cell::RefCell;
use std::fmt::Write;

/// Writes `rtf`.
pub fn write_rtf(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Rtf { opts, env, font_size: 12, lists: Vec::new(), level: 0, plain_lists: false };
    let mut ctx = Context::new();
    if opts.standalone() {
        w.plain_lists = true;
        let cell = RefCell::new(&mut w);
        ctx = panoxide_template::meta_context(
            &doc.meta,
            &mut |b| {
                Ok(literal(&cell.borrow_mut().text_of(|w, out| match b {
                    [Block::Para(x)] => w.inlines(out, x),
                    b => w.blocks(out, b, 0, Alignment::AlignDefault),
                })))
            },
            &mut |i| Ok(literal(&cell.borrow_mut().text_of(|w, out| w.inlines(out, i)))),
        )?;
        w.plain_lists = false;
        if has_title_block(&doc.meta) {
            ctx.define("spacer", true);
        }
    }
    w.font_size = 24;
    let size = opts.variables.get("fontsize").and_then(|v| v.as_str()).map(str::to_string).or(ctx.text("fontsize"));
    if let (true, Some(size)) = (opts.standalone(), size) {
        w.font_size = half_points(&size).unwrap_or(24);
    }
    if opts.table_of_contents && opts.standalone() {
        let toc = w.table_of_contents(&doc.blocks);
        if !toc.is_empty() {
            ctx.define("table-of-contents", literal(&toc));
            ctx.define("toc", true);
        }
    }
    let mut body = w.text_of(|w, out| w.blocks(out, &doc.blocks, 0, Alignment::AlignDefault));
    if !opts.standalone() {
        if !body.ends_with('\n') {
            body.push('\n');
        }
        return Ok(Output::Text(body));
    }
    if !w.lists.is_empty() {
        ctx.define("listtable", list_table(&w.lists));
    }
    panoxide_template::finish(opts, w.env, literal(&body), ctx)
}

/// A font size like `10.5pt` in half points.
fn half_points(size: &str) -> Option<i64> {
    let n: f64 = size.trim().strip_suffix("pt")?.parse().ok()?;
    Some((2.0 * n).floor() as i64)
}

/// A list in the list table.
struct List {
    /// `\levelnfc`, the kind of numbers.
    numbers: u8,
    start: i64,
    level: usize,
}

struct Rtf<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
    /// Size of normal text in half points.
    font_size: i64,
    lists: Vec<List>,
    /// Number of enclosing lists that are in the list table.
    level: usize,
    /// Within notes, tables and the like, lists do not use the list table.
    plain_lists: bool,
}

/// Indentation of a list level in twips.
const LIST_INDENT: i64 = 360;
const QUOTE_INDENT: i64 = 720;

impl Rtf<'_> {
    fn text_of(&mut self, f: impl FnOnce(&mut Self, &mut String)) -> String {
        let mut out = String::new();
        f(self, &mut out);
        out
    }

    fn table_of_contents(&mut self, blocks: &[Block]) -> String {
        let sections = SectionOptions {
            number_sections: self.opts.number_sections,
            number_offset: self.opts.number_offset.clone(),
            ..Default::default()
        };
        let tree = toc_tree(&make_sections(&sections, blocks.to_vec()));
        let list = toc_to_list(&tree, self.opts.toc_depth, self.opts.number_sections);
        self.plain_lists = true;
        let toc = self.text_of(|w, out| w.block(out, &list, 0, Alignment::AlignDefault));
        self.plain_lists = false;
        toc
    }

    /// Writes a paragraph with the given space after it.
    fn paragraph(
        &mut self,
        out: &mut String,
        space: i64,
        indent: i64,
        align: Alignment,
        f: impl FnOnce(&mut Self, &mut String),
    ) {
        let align = match align {
            Alignment::AlignLeft | Alignment::AlignDefault => 'l',
            Alignment::AlignRight => 'r',
            Alignment::AlignCenter => 'c',
        };
        let _ = write!(out, "{{\\pard \\q{align} \\f0 \\fs{} \\sa{space} \\li{indent} \\fi0 ", self.font_size);
        f(self, out);
        out.push_str("\\par}\n");
    }

    fn blocks(&mut self, out: &mut String, blocks: &[Block], indent: i64, align: Alignment) {
        for b in blocks {
            self.block(out, b, indent, align);
        }
    }

    fn block(&mut self, out: &mut String, block: &Block, indent: i64, align: Alignment) {
        match block {
            Block::Plain(x) => self.paragraph(out, 0, indent, align, |w, out| w.inlines(out, x)),
            Block::Para(x) => self.paragraph(out, 180, indent, align, |w, out| w.inlines(out, x)),
            Block::LineBlock(lines) => {
                self.block(out, &Block::Para(lines.join(&Inline::LineBreak)), indent, align);
            }
            Block::Div(_, x) => self.blocks(out, x, indent, align),
            Block::Figure(_, Caption(_, caption), x) => {
                self.blocks(out, x, indent, align);
                self.blocks(out, caption, indent, align);
            }
            Block::BlockQuote(x) => self.blocks(out, x, indent + QUOTE_INDENT, align),
            Block::CodeBlock(_, s) => self.paragraph(out, 180, indent, Alignment::AlignLeft, |w, out| {
                let _ = write!(out, "\\f1 \\fs{} ", w.font_size);
                code(out, s.strip_suffix('\n').unwrap_or(s));
            }),
            Block::RawBlock(f, s) if f == "rtf" => out.push_str(s),
            Block::RawBlock(..) => {}
            Block::HorizontalRule => self.paragraph(out, 180, indent, Alignment::AlignCenter, |_, out| {
                out.push_str("\\emdash\\emdash\\emdash\\emdash\\emdash")
            }),
            Block::Header(level, _, x) => self.paragraph(out, 180, indent, align, |w, out| {
                let _ = write!(out, "\\outlinelevel{} \\b \\fs{} ", level - 1, w.font_size + 12 - 2 * level);
                w.inlines(out, x);
            }),
            Block::BulletList(items) => {
                let marker = if indent % 720 == 0 { "\\bullet " } else { "\\endash " };
                self.list(out, items, indent, align, 23, 1, |_| marker.to_string());
            }
            Block::OrderedList(attrs, items) => {
                let &ListAttributes(start, style, delim) = attrs;
                let numbers = match style {
                    ListNumberStyle::UpperRoman => 1,
                    ListNumberStyle::LowerRoman => 2,
                    ListNumberStyle::UpperAlpha => 3,
                    ListNumberStyle::LowerAlpha => 4,
                    _ => 0,
                };
                // Numbers and letters alternate unless a style was chosen.
                let alternate = indent % 720 != 0 && delim == ListNumberDelim::DefaultDelim;
                let style = if alternate && style == ListNumberStyle::DefaultStyle {
                    ListNumberStyle::LowerAlpha
                } else {
                    style
                };
                self.list(out, items, indent, align, numbers, start, |i| list_marker(start + i, style, delim));
            }
            Block::DefinitionList(items) => {
                let start = out.len();
                let plain = std::mem::replace(&mut self.plain_lists, true);
                for (term, definitions) in items {
                    self.block(out, &Block::Plain(term.clone()), indent, align);
                    for d in definitions {
                        self.blocks(out, d, indent + LIST_INDENT, align);
                    }
                }
                self.plain_lists = plain;
                if !items.is_empty() {
                    space_at_end(out, start);
                }
            }
            Block::Table(_, Caption(_, caption), ..) => {
                self.table(out, &block.as_table().unwrap(), indent, align);
                let caption = blocks_to_inlines(caption, &[Inline::LineBreak]);
                self.block(out, &Block::Para(caption), indent, align);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn list(
        &mut self,
        out: &mut String,
        items: &[Vec<Block>],
        indent: i64,
        align: Alignment,
        numbers: u8,
        start: i64,
        marker: impl Fn(i64) -> String,
    ) {
        let from = out.len();
        let level = self.level;
        let mut id = 0;
        if !self.plain_lists {
            self.lists.push(List { numbers, start, level });
            id = self.lists.len();
            self.level += 1;
        }
        for (i, item) in items.iter().enumerate() {
            let marker = marker(i as i64);
            let reference = format!("\\ls{id}\\ilvl{level}");
            let first_line = if self.plain_lists {
                format!("\\fi-360 {marker}\\tx360\\tab")
            } else {
                format!("\\fi-360{reference}\\tx360 {{\\listtext\\tab {marker}\\tab}}")
            };
            if item.is_empty() {
                let marker = first_line.trim_start_matches("\\fi-360").trim_start();
                let space = if self.plain_lists { " " } else { "" };
                let (size, left) = (self.font_size, indent + LIST_INDENT);
                let _ = writeln!(out, "{{\\pard \\ql \\f0 \\fs{size} \\sa0 \\li{left} \\fi-360 {marker}{space}\\par}}");
            }
            for (k, b) in item.iter().enumerate() {
                let at = out.len();
                self.block(out, b, indent + LIST_INDENT, align);
                let Some(fi) = out[at..].find("\\fi").map(|p| at + p) else { continue };
                if k == 0 {
                    let number = &out[fi + 3..];
                    let digits = number.strip_prefix('-').unwrap_or(number);
                    let digits = digits.len() - digits.trim_start_matches(|c: char| c.is_ascii_digit()).len();
                    if digits > 0 {
                        let end = fi + 3 + usize::from(number.starts_with('-')) + digits;
                        out.replace_range(fi..end, &first_line);
                    }
                } else if !self.plain_lists && !matches!(b, Block::BulletList(_) | Block::OrderedList(..)) {
                    out.insert_str(fi, &reference);
                }
            }
        }
        self.level = level;
        if !items.is_empty() {
            space_at_end(out, from);
        }
    }

    fn table(&mut self, out: &mut String, table: &Table, indent: i64, align: Alignment) {
        let t = SimpleTable::new(table);
        let plain = std::mem::replace(&mut self.plain_lists, true);
        if t.has_header() {
            self.row(out, &t, &t.header, true, indent, align);
        }
        for r in &t.rows {
            self.row(out, &t, r, false, indent, align);
        }
        self.plain_lists = plain;
    }

    fn row(
        &mut self,
        out: &mut String,
        t: &SimpleTable,
        cells: &[Vec<Block>],
        header: bool,
        indent: i64,
        align: Alignment,
    ) {
        out.push_str("{\n\\trowd \\trgaph120\n");
        let specified = t.widths.iter().any(|w| *w > 0.0);
        let mut edge = 0;
        for w in &t.widths {
            edge += if specified { (w * 8640.0).floor() as i64 } else { 8640 / t.widths.len() as i64 };
            if header {
                out.push_str("\\clbrdrb\\brdrs");
            }
            let _ = write!(out, "\\cellx{edge}");
        }
        out.push_str("\n\\trkeep\\intbl\n{\n");
        for (cell, a) in cells.iter().zip(&t.alignments) {
            let a = if *a == Alignment::AlignDefault { align } else { *a };
            let text = self.text_of(|w, out| w.blocks(out, cell, indent, a));
            let _ = writeln!(out, "{{{}\\cell}}", text.replace("\\pard", "\\pard\\intbl"));
        }
        out.push_str("}\n\\intbl\\row}\n");
    }

    fn inlines(&mut self, out: &mut String, inlines: &[Inline]) {
        for i in inlines {
            self.inline(out, i);
        }
    }

    fn group(&mut self, out: &mut String, open: &str, x: &[Inline]) {
        out.push_str(open);
        self.inlines(out, x);
        out.push('}');
    }

    fn inline(&mut self, out: &mut String, inline: &Inline) {
        match inline {
            Inline::Str(s) => text(out, s),
            Inline::Emph(x) => self.group(out, "{\\i ", x),
            Inline::Underline(x) => self.group(out, "{\\ul ", x),
            Inline::Strong(x) => self.group(out, "{\\b ", x),
            Inline::Strikeout(x) => self.group(out, "{\\strike ", x),
            Inline::Superscript(x) => self.group(out, "{\\super ", x),
            Inline::Subscript(x) => self.group(out, "{\\sub ", x),
            Inline::SmallCaps(x) => self.group(out, "{\\scaps ", x),
            Inline::Cite(_, x) | Inline::Span(_, x) => self.inlines(out, x),
            Inline::Quoted(kind, x) => {
                let (open, close) = match kind {
                    QuoteType::SingleQuote => ("\\u8216'", "\\u8217'"),
                    QuoteType::DoubleQuote => ("\\u8220\"", "\\u8221\""),
                };
                out.push_str(open);
                self.inlines(out, x);
                out.push_str(close);
            }
            Inline::Code(_, s) => {
                let _ = write!(out, "{{\\f1 \\fs{} ", self.font_size);
                code(out, s);
                out.push('}');
            }
            Inline::Space | Inline::SoftBreak => out.push(' '),
            Inline::LineBreak => out.push_str("\\line "),
            Inline::RawInline(f, s) if f == "rtf" => out.push_str(s),
            Inline::RawInline(..) => {}
            Inline::Math(kind, tex) => match panoxide_math::tex_to_inlines(*kind, tex) {
                Ok(x) => self.inlines(out, &x),
                Err(e) => {
                    self.env.warn(math_warning(tex, &e));
                    let delimiter = if *kind == MathType::DisplayMath { "$$" } else { "$" };
                    out.push_str(delimiter);
                    text(out, tex);
                    out.push_str(delimiter);
                }
            },
            Inline::Link(_, x, Target(url, _)) => {
                out.push_str("{\\field{\\*\\fldinst{HYPERLINK \"");
                code(out, url);
                out.push_str("\"}}{\\fldrslt{\\ul\n");
                self.inlines(out, x);
                out.push_str("\n}}}\n");
            }
            Inline::Image(attr, _, Target(url, _)) => match self.picture(attr, url) {
                Some(picture) => out.push_str(&picture),
                None => {
                    out.push_str("{\\cf1 [image: ");
                    text(out, url);
                    out.push_str("]\\cf0}");
                }
            },
            Inline::Note(x) => {
                let plain = std::mem::replace(&mut self.plain_lists, true);
                out.push_str("{\\super\\chftn}{\\*\\footnote\\chftn\\~\\plain\\pard ");
                self.blocks(out, x, 0, Alignment::AlignDefault);
                out.push('}');
                self.plain_lists = plain;
            }
        }
    }

    /// An embedded PNG or JPEG image.
    fn picture(&mut self, attr: &Attr, url: &str) -> Option<String> {
        let (bytes, mime) = match resource::fetch(url, self.env) {
            Ok(r) => r,
            Err(e) => {
                let warning = e.image_warning(self.env);
                self.env.warn(warning);
                return None;
            }
        };
        let Some(mime) = mime else {
            self.env.warn(format!("Could not determine mime type for {url}"));
            return None;
        };
        let kind = match mime.split(';').next().unwrap_or("") {
            "image/png" => "\\pngblip",
            "image/jpeg" => "\\jpegblip",
            _ => {
                self.env.warn(format!("Could not fetch resource {url}: image is not a jpeg or png"));
                return None;
            }
        };
        let mut out = format!("{{\\pict{kind}");
        match image_size(&bytes, self.opts.dpi.into()) {
            Ok(size) => {
                let natural = size.points();
                let dpi = self.opts.dpi.into();
                let length = |name| match Dimension::from_attr(attr, name) {
                    Some(Dimension::Percent(_)) | None => None,
                    Some(d) => Some(d.points(dpi)),
                };
                let ratio = natural.0 / natural.1;
                let (width, height) = match (length("width"), length("height")) {
                    (Some(w), Some(h)) => (w, h),
                    (Some(w), None) => (w, w / ratio),
                    (None, Some(h)) => (h * ratio, h),
                    (None, None) => natural,
                };
                let twips = |points: f64| (points * 20.0).floor() as i64;
                let _ = write!(
                    out,
                    "\\picw{}\\pich{}\\picwgoal{}\\pichgoal{}",
                    size.width,
                    size.height,
                    twips(width),
                    twips(height)
                );
            }
            Err(e) => self.env.warn(format!("Could not determine image size for {url}: {e}")),
        }
        out.push(' ');
        out.reserve(2 * bytes.len() + 1);
        for b in bytes {
            let _ = write!(out, "{b:02x}");
        }
        out.push('}');
        Some(out)
    }
}

/// Adds space after the last paragraph written since `from`.
fn space_at_end(out: &mut String, from: usize) {
    if out[from..].ends_with("\\par}\n") {
        let at = out.len() - "\\par}\n".len();
        out.insert_str(at, "\\sa180");
    }
}

fn text(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '\\' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            '\t' => out.push_str("\\tab "),
            c if c.is_ascii() => out.push(c),
            c => {
                // What readers without support for Unicode show instead.
                let fallback = match c {
                    '‘' | '’' => "'",
                    '“' | '”' => "\"",
                    '–' | '—' => "-",
                    _ => " ?",
                };
                for unit in c.encode_utf16(&mut [0; 2]) {
                    let _ = write!(out, "\\u{unit}{fallback}");
                }
            }
        }
    }
}

/// Text in which line ends are kept.
fn code(out: &mut String, s: &str) {
    for (i, line) in s.split('\n').enumerate() {
        if i > 0 {
            out.push_str("\\line\n");
        }
        text(out, line);
    }
}

fn list_table(lists: &[List]) -> String {
    let mut out = String::from("{\\*\\listtable");
    for (i, l) in lists.iter().enumerate() {
        let id = i + 1;
        let _ = write!(out, "{{\\list\\listtemplateid{id}");
        for level in 1..=l.level as i64 + 1 {
            let (numbers, start, indent) = (l.numbers, l.start, level * LIST_INDENT);
            let _ = write!(
                out,
                "{{\\listlevel\\levelnfc{numbers}\\levelnfcn{numbers}\\leveljc0\\leveljcn0\\levelfollow0\
                 \\levelstartat{start}\\levelindent0{{\\leveltext\\'01\\u8226 ?;}}{{\\levelnumbers;}}\
                 \\fi-360\\li{indent}\\lin{indent} }}"
            );
        }
        let _ = writeln!(out, "{{\\listname ;}}\\listid{id}}}");
    }
    out.push_str("}\n{\\*\\listoverridetable");
    for id in 1..=lists.len() {
        let _ = write!(out, "{{\\listoverride\\listid{id}\\listoverridecount0\\ls{id}}}");
    }
    out.push('}');
    out
}
