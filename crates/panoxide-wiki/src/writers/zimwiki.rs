//! Zim desktop wiki markup.

use super::common::*;
use panoxide_core::ast::*;
use panoxide_core::uri::escape_uri;
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::{Env, Output, Result, WriterOptions};
use panoxide_layout::literal;
use panoxide_writer::SimpleTable;

/// Writes `zimwiki`.
pub fn write_zimwiki(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Writer { opts, level: 0, cell: false };
    let body = w.blocks(&doc.blocks, env)?;
    standalone_text(
        doc,
        opts,
        env,
        &mut w,
        |w, b, e| Ok(literal(w.blocks(b, e)?.trim_end())),
        |w, i, e| Ok(literal(&w.inlines(i, e)?)),
        body,
    )
}

/// Markup escaped by enclosing it in `''`.
const MARKS: &[&str] = &["//", "**", "__", "~~"];

struct Writer<'a> {
    opts: &'a WriterOptions,
    /// Number of enclosing bullet and ordered lists.
    level: usize,
    cell: bool,
}

impl Writer<'_> {
    fn blocks(&mut self, bs: &[Block], env: &mut Env) -> Result<String> {
        let mut out = String::new();
        for (i, b) in bs.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&self.block(b, env)?);
        }
        Ok(out)
    }

    /// The newline ending a block outside lists.
    fn end(&self) -> &'static str {
        if self.level == 0 {
            "\n"
        } else {
            ""
        }
    }

    fn block(&mut self, b: &Block, env: &mut Env) -> Result<String> {
        Ok(match b {
            Block::Plain(i) => self.inlines(i, env)?,
            Block::Para(i) => self.inlines(i, env)? + self.end(),
            Block::LineBlock(lines) => self.block(&Block::Para(joined_lines(lines)), env)?,
            Block::Div(_, bs) => self.blocks(bs, env)? + "\n",
            Block::Figure(_, Caption(_, caption), bs) => {
                let mut s = self.blocks(bs, env)?;
                if !caption.is_empty() {
                    if !bs.is_empty() {
                        s.push('\n');
                    }
                    s.push_str(&self.blocks(caption, env)?);
                    s.push('\n');
                }
                s + "\n"
            }
            Block::RawBlock(f, s) if f == "zimwiki" => s.clone(),
            Block::RawBlock(f, s) => item_end(f, s).to_string(),
            Block::HorizontalRule => "\n----\n".into(),
            Block::Header(level, _, i) => {
                let eq = "=".repeat((7 - level).max(0) as usize);
                format!("{eq} {} {eq}\n", self.inlines(i, env)?)
            }
            Block::CodeBlock(Attr(_, classes, _), code) => match classes.first() {
                None => format!("'''\n{code}\n'''\n"),
                Some(lang) => {
                    let lang = match &lang[..] {
                        "bash" => "sh",
                        "javascript" => "js",
                        "winbatch" => "dosbatch",
                        l => l,
                    };
                    format!("{{{{{{code: lang=\"{lang}\" linenumbers=\"True\"\n{code}\n}}}}}}\n")
                }
            },
            Block::BlockQuote(bs) => {
                let inner = self.blocks(bs, env)?;
                inner.lines().map(|l| format!("> {l}\n")).collect()
            }
            Block::Table(..) => self.table(&b.as_table().unwrap(), env)?,
            Block::BulletList(items) => {
                let tabs = "\t".repeat(self.level);
                self.level += 1;
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(format!("{tabs}* {}", self.blocks(it, env)?));
                }
                self.level -= 1;
                out.join("\n") + self.end()
            }
            Block::OrderedList(_, items) => {
                let tabs = "\t".repeat(self.level);
                self.level += 1;
                let mut out = Vec::with_capacity(items.len());
                for (n, it) in items.iter().enumerate() {
                    out.push(format!("{tabs}{}. {}", n + 1, self.blocks(it, env)?));
                }
                self.level -= 1;
                out.join("\n") + self.end()
            }
            Block::DefinitionList(items) => {
                let tabs = "\t".repeat(self.level);
                let mut out = Vec::with_capacity(items.len());
                for (term, defs) in items {
                    let mut s = format!("{tabs}* **{}** ", self.inlines(term, env)?);
                    for d in defs {
                        s.push_str(&self.blocks(d, env)?);
                    }
                    out.push(s);
                }
                out.join("\n")
            }
        })
    }

    fn table(&mut self, t: &Table, env: &mut Env) -> Result<String> {
        let mut out = String::new();
        if !t.caption.1.is_empty() {
            out = self.inlines(&blocks_to_inlines(&t.caption.1, &[Inline::LineBreak]), env)?;
            if !out.is_empty() {
                out.push('\n');
            }
        }
        let simple = SimpleTable::new(t);
        let mut rows = Vec::with_capacity(simple.rows.len());
        for r in &simple.rows {
            rows.push(r.iter().map(|c| self.cell(c, env)).collect::<Result<Vec<_>>>()?);
        }
        if rows.is_empty() && !simple.has_header() {
            return Ok(out + "||\n");
        }
        let mut header = Vec::with_capacity(simple.header.len());
        for c in &simple.header {
            let mut text = String::new();
            let plain = match &c[..] {
                [Block::Plain(i) | Block::Para(i)] => plain_text(i, self.opts),
                c => inline_text(c),
            };
            push_quoted(&mut text, &plain, MARKS, "''");
            header.push(if self.cell { text.replace('|', "\\|") } else { text });
        }
        // Zim has no tables without a header, so the first row takes its place.
        if let (Some(first), true) = (rows.first(), !simple.has_header()) {
            header = first.clone();
        }
        let mut widths = if rows.is_empty() { vec![0; header.len()] } else { column_widths(&rows, &simple.alignments) };
        for (w, h) in widths.iter_mut().zip(&header) {
            *w = (*w).max(h.chars().count());
        }
        self.row(&mut out, &header, &widths, &simple.alignments);
        for (w, a) in widths.iter().zip(&simple.alignments) {
            out.push('|');
            let dashes = |n: usize| "-".repeat(w.saturating_sub(n));
            out.push_str(&match a {
                Alignment::AlignDefault => dashes(0),
                Alignment::AlignLeft => format!(":{}", dashes(1)),
                Alignment::AlignRight => format!("{}:", dashes(1)),
                Alignment::AlignCenter => format!(":{}:", dashes(2)),
            });
        }
        out.push_str("|\n");
        for r in &rows {
            self.row(&mut out, r, &widths, &simple.alignments);
        }
        Ok(out)
    }

    fn row(&self, out: &mut String, cells: &[String], widths: &[usize], aligns: &[Alignment]) {
        for ((c, w), a) in cells.iter().zip(widths).zip(aligns) {
            out.push('|');
            pad(out, c, *w, *a);
        }
        out.push_str("|\n");
    }

    fn cell(&mut self, bs: &[Block], env: &mut Env) -> Result<String> {
        self.cell = true;
        let text = self.blocks(bs, env);
        self.cell = false;
        text
    }

    fn line_break(&self) -> &'static str {
        if self.cell {
            "\\n"
        } else {
            "\n"
        }
    }

    fn inlines(&mut self, inl: &[Inline], env: &mut Env) -> Result<String> {
        let mut out = String::new();
        for i in inl {
            self.inline(i, &mut out, env)?;
        }
        Ok(out)
    }

    fn wrapped(&mut self, open: &str, i: &[Inline], close: &str, out: &mut String, env: &mut Env) -> Result<()> {
        out.push_str(open);
        for x in i {
            self.inline(x, out, env)?;
        }
        out.push_str(close);
        Ok(())
    }

    fn inline(&mut self, i: &Inline, out: &mut String, env: &mut Env) -> Result<()> {
        match i {
            Inline::Str(s) => {
                let start = out.len();
                push_quoted(out, s, MARKS, "''");
                if self.cell && s.contains('|') {
                    let escaped = out[start..].replace('|', "\\|");
                    out.truncate(start);
                    out.push_str(&escaped);
                }
            }
            Inline::Emph(x) => self.wrapped("//", x, "//", out, env)?,
            Inline::Strong(x) => self.wrapped("**", x, "**", out, env)?,
            Inline::Underline(x) => self.wrapped("__", x, "__", out, env)?,
            Inline::Strikeout(x) => self.wrapped("~~", x, "~~", out, env)?,
            Inline::Superscript(x) => self.wrapped("^{", x, "}", out, env)?,
            Inline::Subscript(x) => self.wrapped("_{", x, "}", out, env)?,
            Inline::SmallCaps(x) | Inline::Cite(_, x) | Inline::Span(_, x) => self.wrapped("", x, "", out, env)?,
            Inline::Quoted(QuoteType::SingleQuote, x) => self.wrapped("‘", x, "’", out, env)?,
            Inline::Quoted(QuoteType::DoubleQuote, x) => self.wrapped("“", x, "”", out, env)?,
            Inline::Code(_, s) => {
                out.push_str("''");
                out.push_str(s);
                out.push_str("''");
            }
            Inline::Space => out.push(' '),
            Inline::SoftBreak => out.push_str(soft_break(self.opts)),
            Inline::LineBreak => out.push_str(self.line_break()),
            Inline::Math(kind, s) => {
                let d = if *kind == MathType::DisplayMath { "$$" } else { "$" };
                out.push_str(d);
                out.push_str(s);
                out.push_str(d);
            }
            Inline::RawInline(f, s) if f == "zimwiki" => out.push_str(s),
            Inline::RawInline(f, s) => out.push_str(item_end(f, s)),
            Inline::Link(_, label, Target(src, _)) => match &label[..] {
                [Inline::Str(s)] if src.starts_with("mailto:") => out.push_str(&format!("<{s}>")),
                [Inline::Str(s)] if *src == escape_uri(s) => out.push_str(src),
                _ => {
                    let page = src.strip_prefix('/').unwrap_or(src);
                    if self.cell {
                        // The bar would end the cell.
                        out.push_str(&format!("[[{page}]]"));
                        return Ok(());
                    }
                    out.push_str(&format!("[[{page}|{}]]", plain_text(label, self.opts)));
                }
            },
            Inline::Image(attr, alt, Target(src, title)) => {
                let text = if self.cell {
                    String::new()
                } else if title.is_empty() {
                    self.inlines(alt, env)?
                } else {
                    title.clone()
                };
                let text = (!self.cell && (!title.is_empty() || !alt.is_empty())).then_some(&text[..]);
                push_image(out, "{{", attr, src, text, "}}", self.opts);
            }
            Inline::Note(bs) => {
                out.push_str(" **{Note:** ");
                out.push_str(self.blocks(bs, env)?.trim_ascii_end());
                out.push_str("**}**");
            }
        }
        Ok(())
    }
}

/// What is left of raw HTML: a line break for the end of a list item.
fn item_end(format: &str, s: &str) -> &'static str {
    if format == "html" && s.contains("</li>") && !s.contains("<li") {
        "\n"
    } else {
        ""
    }
}
