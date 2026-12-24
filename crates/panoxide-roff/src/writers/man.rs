//! Writer for man pages, see groff_man(7).

use super::roff::{break_sentences, column_formats, token_style, tokenize, trim_end, Escape, Font};
use panoxide_core::ast::{Block, Caption, Inline, MathType, Pandoc, QuoteType, Table, Target};
use panoxide_core::uri::{escape_uri, is_absolute_uri};
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::{Env, Highlighting, Output, Result, WriterOptions};
use panoxide_layout::{after_break, cr, literal, nowrap, Doc};
use panoxide_template::Context;
use panoxide_writer::{list_markers, math_warning, meta_inlines, SimpleTable};
use std::cell::RefCell;

pub fn write_man(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let style = match &opts.highlighting {
        Highlighting::Style(name) => panoxide_highlight::style(name).ok(),
        _ => None,
    };
    let mut w = Man {
        warnings: Vec::new(),
        escape: Escape { hyphens: true, ascii: opts.ascii },
        style,
        font: Font::default(),
        notes: Vec::new(),
        has_tables: false,
    };
    // Notes in the title come first; those in other fields count only if they are printed.
    let title = w.inlines(&meta_inlines(doc.meta.get("title"))).render(None);
    let mut ctx = if opts.standalone() {
        let mut meta = doc.meta.clone();
        meta.remove("title");
        let cell = RefCell::new(&mut w);
        panoxide_template::meta_context(&meta, &mut |b| Ok(cell.borrow_mut().blocks(b)), &mut |i| {
            Ok(cell.borrow_mut().inlines(i).chomp())
        })?
    } else {
        Context::new()
    };
    let mut body = w.blocks(&doc.blocks);
    // Notes within notes get a number but are not printed.
    let notes = w.notes.clone();
    if !notes.is_empty() {
        body += cr() + ".SH NOTES" + cr();
        for (i, n) in notes.iter().enumerate() {
            body += literal(&format!(".SS [{}]", i + 1)) + cr();
            body += w.blocks(n);
        }
    }
    let (name, section, footer, header) = parse_title(&title);
    for (key, value) in [("title", name), ("section", section), ("footer", footer), ("header", header)] {
        if !value.is_empty() {
            ctx.define(key, value);
        }
    }
    ctx.define("has-tables", w.has_tables);
    env.warnings.append(&mut w.warnings);
    panoxide_template::finish(opts, env, trim_end(body), ctx)
}

/// Splits `NAME(1) footer | header` into name, section, footer and header.
fn parse_title(title: &str) -> (String, String, String, String) {
    let (first, rest) = title.split_once(|c: char| c.is_whitespace()).unwrap_or((title, ""));
    let Some((name, section)) = first.strip_suffix(')').and_then(|f| f.split_once('(')) else {
        return (title.to_string(), String::new(), String::new(), String::new());
    };
    let mut parts = rest.split('|');
    let footer = parts.next().unwrap_or("").trim().to_string();
    let header = parts.collect::<String>().trim().to_string();
    (name.to_string(), section.to_string(), footer, header)
}

struct Man {
    warnings: Vec<String>,
    escape: Escape,
    style: Option<panoxide_highlight::Style>,
    font: Font,
    notes: Vec<Vec<Block>>,
    has_tables: bool,
}

impl Man {
    fn blocks(&mut self, blocks: &[Block]) -> Doc {
        let mut out = Doc::Empty;
        for (i, b) in blocks.iter().enumerate() {
            out += match b {
                // A heading already starts a paragraph.
                Block::Para(x) if i > 0 && matches!(blocks[i - 1], Block::Header(..)) => self.paragraph(x),
                b => self.block(b),
            };
        }
        out
    }

    fn paragraph(&mut self, inlines: &[Inline]) -> Doc {
        break_sentences(self.inlines(inlines)) + cr()
    }

    fn block(&mut self, block: &Block) -> Doc {
        match block {
            Block::Plain(x) => self.paragraph(x),
            Block::Para(x) => literal(".PP") + cr() + self.paragraph(x),
            Block::LineBlock(lines) => {
                let mut text = Doc::Empty;
                for (i, l) in lines.iter().enumerate() {
                    if i > 0 {
                        text += line_break();
                    }
                    text += self.inlines(l);
                }
                literal(".PP") + cr() + break_sentences(text) + cr()
            }
            Block::Div(_, x) => self.blocks(x),
            Block::Figure(_, Caption(_, caption), x) => self.blocks(x) + self.blocks(caption),
            Block::RawBlock(f, s) if f == "man" => literal(s) + cr(),
            Block::RawBlock(..) => Doc::Empty,
            Block::HorizontalRule => literal(".PP") + cr() + "   *   *   *   *   *" + cr(),
            Block::Header(level, _, x) => {
                literal(if *level == 1 { ".SH " } else { ".SS " }) + nowrap(self.inlines(x)) + cr()
            }
            Block::CodeBlock(attr, s) => {
                literal(".IP") + cr() + ".EX" + cr() + self.code(attr, s) + cr() + ".EE" + cr()
            }
            Block::BlockQuote(x) => literal(".RS") + cr() + self.blocks(x) + cr() + ".RE" + cr(),
            Block::Table(..) => self.table(&block.as_table().unwrap()),
            Block::BulletList(items) => items.iter().map(|it| self.bullet_item(it)).collect(),
            Block::OrderedList(attrs, items) => {
                let markers: Vec<String> = list_markers(attrs).take(items.len()).collect();
                let width = markers.iter().map(String::len).max().unwrap_or(0);
                items
                    .iter()
                    .zip(&markers)
                    .map(|(it, m)| self.ordered_item(&format!("{m:>width$}"), width + 1, it))
                    .collect()
            }
            Block::DefinitionList(items) => items.iter().map(|(t, d)| self.definition(t, d)).collect(),
        }
    }

    fn bullet_item(&mut self, item: &[Block]) -> Doc {
        let indented = |d: Doc| literal(".RS 2") + cr() + d + cr() + ".RE" + cr();
        match item {
            [] => Doc::Empty,
            [Block::Para(x) | Block::Plain(x), rest @ ..] => {
                let first = literal(".IP \\(bu 2") + cr() + self.paragraph(x);
                if rest.is_empty() {
                    first
                } else {
                    first + indented(self.blocks(rest))
                }
            }
            [first, rest @ ..] => literal("\\(bu ") + indented(self.block(first) + self.blocks(rest)),
        }
    }

    fn ordered_item(&mut self, marker: &str, indent: usize, item: &[Block]) -> Doc {
        let Some((first, rest)) = item.split_first() else { return Doc::Empty };
        let start = literal(&format!(".IP \"{marker}\" {indent}")) + cr();
        let first = match first {
            Block::Para(x) => self.paragraph(x),
            b => self.block(b),
        };
        if rest.is_empty() {
            start + first
        } else {
            start + first + ".RS 4" + cr() + self.blocks(rest) + cr() + ".RE" + cr()
        }
    }

    fn definition(&mut self, term: &[Inline], definitions: &[Vec<Block>]) -> Doc {
        let start = literal(".TP") + cr() + nowrap(self.inlines(term)) + cr();
        let mut parts = definitions.iter().filter(|d| !d.is_empty());
        let Some(definition) = parts.next() else { return start };
        let first = match &definition[0] {
            Block::Para(x) => self.paragraph(x),
            b => self.block(b),
        };
        let mut rest = self.blocks(&definition[1..]);
        for d in parts {
            rest += self.blocks(d);
        }
        if rest.is_empty() {
            start + first
        } else {
            start + first + ".RS" + cr() + rest + cr() + ".RE" + cr()
        }
    }

    fn table(&mut self, table: &Table) -> Doc {
        self.has_tables = true;
        let caption = self.inlines(&blocks_to_inlines(&table.caption.1, &[Inline::LineBreak]));
        let t = SimpleTable::new(table);
        let mut out = literal(".PP") + cr() + caption + cr() + ".TS" + cr() + "tab(@);" + cr();
        out += column_formats(&t.alignments, &t.widths, true) + cr();
        if t.has_header() {
            out += self.row(&t.header) + "_" + cr();
        }
        for r in &t.rows {
            out += self.row(r);
        }
        out + ".TE" + cr()
    }

    fn row(&mut self, cells: &[Vec<Block>]) -> Doc {
        let mut out = literal("T{") + cr();
        for (i, c) in cells.iter().enumerate() {
            if i > 0 {
                out += literal("T}@T{") + cr();
            }
            out += self.blocks(c) + cr();
        }
        out + "T}" + cr()
    }

    fn code(&mut self, attr: &panoxide_core::ast::Attr, s: &str) -> Doc {
        let highlighted = self.style.as_ref().and_then(|st| Some((st, tokenize(attr, s)?)));
        let Some((style, lines)) = highlighted else { return self.escape.inline(s) };
        let mut out = String::new();
        let mut blank = false;
        for line in lines {
            // Several empty lines become one.
            if line.iter().all(|t| t.1.is_empty()) {
                if !std::mem::replace(&mut blank, true) {
                    out.push('\n');
                }
                continue;
            }
            blank = false;
            if line.first().is_some_and(|t| t.1.starts_with('.')) {
                out.push_str("\\&");
            }
            for (kind, text) in &line {
                let text = self.escape.text(text);
                let font = token_style(style, *kind).map_or(Font::default(), |t| Font {
                    bold: t.bold,
                    italic: t.italic,
                    ..Font::default()
                });
                if font.bold || font.italic {
                    out.push_str(font.select());
                    out.push_str(&text);
                    out.push_str("\\f[R]");
                } else {
                    out.push_str(&text);
                }
            }
            out.push('\n');
        }
        literal(&out)
    }

    fn inlines(&mut self, inlines: &[Inline]) -> Doc {
        let mut out = Doc::Empty;
        for i in inlines {
            out += self.inline(i);
        }
        out
    }

    /// Switches one font attribute for the text written by `f`.
    fn with_font(&mut self, toggle: fn(&mut Font) -> &mut bool, f: impl FnOnce(&mut Self) -> Doc) -> Doc {
        let flag = toggle(&mut self.font);
        *flag = !*flag;
        let open = literal(self.font.select());
        let text = f(self);
        let flag = toggle(&mut self.font);
        *flag = !*flag;
        open + text + self.font.select()
    }

    fn inline(&mut self, inline: &Inline) -> Doc {
        match inline {
            Inline::Str(s) => self.escape.inline(s),
            Inline::Emph(x) | Inline::Underline(x) => self.with_font(|f| &mut f.italic, |w| w.inlines(x)),
            Inline::Strong(x) => self.with_font(|f| &mut f.bold, |w| w.inlines(x)),
            Inline::Code(_, s) => self.with_font(|f| &mut f.code, |w| w.escape.inline(s)),
            Inline::Strikeout(x) => literal("[STRIKEOUT:") + self.inlines(x) + "]",
            Inline::Superscript(x) => literal("^") + self.inlines(x) + "^",
            Inline::Subscript(x) => literal("~") + self.inlines(x) + "~",
            Inline::SmallCaps(x) | Inline::Cite(_, x) | Inline::Span(_, x) => self.inlines(x),
            Inline::Quoted(QuoteType::SingleQuote, x) => literal("`") + self.inlines(x) + "'",
            Inline::Quoted(QuoteType::DoubleQuote, x) => literal("\\(lq") + self.inlines(x) + "\\(rq",
            Inline::Space | Inline::SoftBreak => space(),
            Inline::LineBreak => line_break(),
            Inline::RawInline(f, s) if f == "man" => literal(s),
            Inline::RawInline(..) => Doc::Empty,
            Inline::Math(kind, tex) => self.math(*kind, tex),
            Inline::Link(_, x, Target(url, _)) => self.link(x, url),
            Inline::Image(_, alt, Target(url, _)) => {
                let named = !alt.is_empty() && !matches!(&alt[..], [Inline::Str(s)] if s.is_empty() || s == url);
                let image = [Inline::Str("image".into())];
                literal("[IMAGE: ") + self.link(if named { alt } else { &image }, url) + "]"
            }
            Inline::Note(x) => {
                self.notes.push(x.clone());
                literal(&format!("[{}]", self.notes.len()))
            }
        }
    }

    fn math(&mut self, kind: MathType, tex: &str) -> Doc {
        let (text, delimiter) = match panoxide_math::tex_to_inlines(kind, tex) {
            Ok(x) => (self.inlines(&x), ""),
            Err(e) => {
                self.warnings.push(math_warning(tex, &e));
                (literal(&self.escape.text(tex)), if kind == MathType::DisplayMath { "$$" } else { "$" })
            }
        };
        let text = literal(delimiter) + text + delimiter;
        match kind {
            MathType::InlineMath => text,
            MathType::DisplayMath => cr() + ".RS" + cr() + text + cr() + ".RE",
        }
    }

    fn link(&mut self, text: &[Inline], url: &str) -> Doc {
        if !is_absolute_uri(url) {
            return self.inlines(text);
        }
        let address = url.strip_prefix("mailto:");
        let bare = matches!(text, [Inline::Str(s)] if escape_uri(s) == address.unwrap_or(url));
        let text = if bare { Doc::Empty } else { self.inlines(text) };
        let (open, target, close) = match address {
            Some(a) => (".MT", a, ".ME \\c"),
            None => (".UR", url, ".UE \\c"),
        };
        let target = if target.is_empty() { Doc::Empty } else { literal(" ") + target };
        literal("\\c") + cr() + open + target + cr() + text + cr() + close + cr()
    }
}

/// A space at the start of a line would break it, so it has to be escaped there.
fn space() -> Doc {
    after_break("\\") + Doc::BreakingSpace
}

fn line_break() -> Doc {
    cr() + ".PD 0" + cr() + ".P" + cr() + ".PD" + cr()
}
