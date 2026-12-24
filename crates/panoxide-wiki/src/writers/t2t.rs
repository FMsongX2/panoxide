//! Txt2tags markup.

use super::common::*;
use panoxide_core::ast::*;
use panoxide_core::uri::escape_uri;
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::{Env, Output, Result, WriterOptions};
use panoxide_layout::literal;
use panoxide_writer::SimpleTable;

/// Writes `t2t`.
pub fn write_t2t(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Writer { opts, level: 0, in_list: false, line: false, cell: false, list_cell: false };
    let body = w.blocks(&doc.blocks, env)?;
    standalone_text(
        doc,
        opts,
        env,
        &mut w,
        |w, b, e| Ok(literal(w.blocks(b, e)?.trim_end())),
        |w, i, e| Ok(literal(w.inlines(i, e)?.trim_end_matches([' ', '\n']))),
        body,
    )
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    /// Number of enclosing lists.
    level: usize,
    /// Directly inside a list, where paragraphs do not end with a blank line.
    in_list: bool,
    /// Inside a heading or table cell, where line breaks are not possible.
    line: bool,
    /// Inside a table cell, where lists are indented less.
    cell: bool,
    /// Inside a table that belongs to a list item.
    list_cell: bool,
}

impl Writer<'_> {
    fn blocks(&mut self, bs: &[Block], env: &mut Env) -> Result<String> {
        let mut out = String::new();
        for (i, b) in merge_raw(bs).iter().enumerate() {
            if i > 0 {
                out.push_str(if self.cell { "\\\\ \\\\ " } else { "\n" });
            }
            let text = self.block(b, env)?;
            if self.cell {
                out.push_str(&text.strip_suffix('\n').unwrap_or(&text).replace('\n', "\\\\ "));
            } else {
                out.push_str(&text);
            }
        }
        Ok(out)
    }

    /// The newline ending a block outside lists.
    fn end(&self) -> &'static str {
        if !self.in_list {
            "\n"
        } else {
            ""
        }
    }

    fn line_break(&self) -> &'static str {
        if self.line {
            "\\\\ "
        } else {
            "\\\\\n"
        }
    }

    fn block(&mut self, b: &Block, env: &mut Env) -> Result<String> {
        Ok(match b {
            Block::Plain(i) if self.cell => self.inlines(&without_final_break(i), env)?,
            Block::Plain(i) => self.inlines(i, env)?,
            Block::Para(i) if self.cell && (self.list_cell || self.in_list) => {
                self.inlines(&without_final_break(i), env)? + self.end()
            }
            Block::Para(i) => self.inlines(i, env)? + self.end(),
            Block::LineBlock(lines) => self.block(&Block::Para(joined_lines(lines)), env)?,
            Block::Div(_, bs) => self.blocks(bs, env)? + self.end(),
            Block::Figure(_, Caption(_, caption), bs) => {
                let mut s = self.blocks(bs, env)?;
                if !caption.is_empty() {
                    if !bs.is_empty() {
                        s.push_str(if self.cell { "\n\n" } else { "\n" });
                    }
                    s.push_str(&self.blocks(caption, env)?);
                    if !self.cell {
                        s.push_str(self.end());
                    }
                }
                s + self.end()
            }
            Block::RawBlock(f, s) if f == "html" => format!("\"\"\"\n{s}\n\"\"\"\n"),
            Block::RawBlock(..) => String::new(),
            Block::HorizontalRule => "\n--------------------\n".into(),
            Block::Header(level, _, i) => {
                let text = self.inlines(&[Inline::Str(plain_text(i, self.opts))], env)?;
                let eq = "=".repeat((*level).max(0) as usize);
                format!("{eq} {text} {eq}\n")
            }
            Block::CodeBlock(_, code) => {
                let nl = if code.ends_with('\n') { "" } else { "\n" };
                format!("```\n{code}{nl}```\n")
            }
            Block::BlockQuote(bs) => self.blocks(bs, env)?,
            Block::Table(..) => self.table(&b.as_table().unwrap(), env)?,
            Block::BulletList(_) | Block::OrderedList(..) | Block::DefinitionList(_) => {
                let outer = std::mem::replace(&mut self.in_list, true);
                self.level += 1;
                let list = self.list(b, env);
                self.level -= 1;
                self.in_list = outer;
                list? + self.end()
            }
        })
    }

    fn item(&mut self, item: &[Block], env: &mut Env) -> Result<String> {
        let mut out = Vec::with_capacity(item.len());
        for b in item {
            out.push(self.block(b, env)?.trim_end().to_string());
        }
        Ok(out.join("\n"))
    }

    fn list(&mut self, b: &Block, env: &mut Env) -> Result<String> {
        let indent = "  ".repeat(self.level - 1);
        let mut out = Vec::new();
        match b {
            Block::BulletList(items) => {
                for it in items {
                    out.push(format!("{indent}- {}", self.item(it, env)?));
                }
            }
            Block::OrderedList(_, items) => {
                for it in items {
                    out.push(format!("{indent}+ {}", self.item(it, env)?));
                }
            }
            Block::DefinitionList(items) => {
                for (term, defs) in items {
                    let term = self.inlines(term, env)?;
                    let defs = defs.iter().map(|d| Ok(format!("{indent}  {}", self.blocks(d, env)?.trim_end())));
                    out.push(format!("{indent}: **{term}**\n{}", defs.collect::<Result<Vec<_>>>()?.join("\n")));
                }
            }
            _ => unreachable!("not a list"),
        }
        Ok(out.join("\n"))
    }

    fn table(&mut self, t: &Table, env: &mut Env) -> Result<String> {
        let mut out = String::new();
        if !t.caption.1.is_empty() {
            out = self.inlines(&blocks_to_inlines(&t.caption.1, &[Inline::LineBreak]), env)?;
            out.push('\n');
        }
        let simple = SimpleTable::new(t);
        let mut rows = Vec::with_capacity(simple.rows.len() + 1);
        for r in simple.has_header().then_some(&simple.header).into_iter().chain(&simple.rows) {
            rows.push(r.iter().map(|c| self.cell(c, env)).collect::<Result<Vec<_>>>()?);
        }
        let widths = column_widths(&rows, &simple.alignments);
        for r in &rows {
            out.push('|');
            for ((c, w), a) in r.iter().zip(&widths).zip(&simple.alignments) {
                pad(&mut out, c, *w, *a);
                out.push('|');
            }
            out.push('\n');
        }
        Ok(out)
    }

    fn cell(&mut self, bs: &[Block], env: &mut Env) -> Result<String> {
        let outer = (self.in_list, self.line, self.cell, self.list_cell);
        self.list_cell |= self.in_list;
        (self.in_list, self.line, self.cell) = (false, true, true);
        let text = self.blocks(bs, env);
        (self.in_list, self.line, self.cell, self.list_cell) = outer;
        Ok(text?.replace('\n', "\\\\ "))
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
            Inline::Str(s) => push_quoted(out, s, &["//", "**", "__", "--", "``"], "%%"),
            Inline::Emph(x) => self.wrapped("//", x, "//", out, env)?,
            Inline::Strong(x) => self.wrapped("**", x, "**", out, env)?,
            Inline::Underline(x) => self.wrapped("__", x, "__", out, env)?,
            Inline::Strikeout(x) => self.wrapped("--", x, "--", out, env)?,
            Inline::Superscript(x) => self.wrapped("<sup>", x, "</sup>", out, env)?,
            Inline::Subscript(x) => self.wrapped("<sub>", x, "</sub>", out, env)?,
            Inline::SmallCaps(x) | Inline::Cite(_, x) | Inline::Span(_, x) => self.wrapped("", x, "", out, env)?,
            Inline::Quoted(QuoteType::SingleQuote, x) => self.wrapped("‘", x, "’", out, env)?,
            Inline::Quoted(QuoteType::DoubleQuote, x) => self.wrapped("“", x, "”", out, env)?,
            Inline::Code(_, s) => {
                out.push_str("``");
                out.push_str(s);
                out.push_str("``");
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
            Inline::RawInline(f, s) if f == "html" => {
                out.push_str("\"\"");
                out.push_str(s);
                out.push_str("\"\"");
            }
            Inline::RawInline(..) => {}
            Inline::Link(_, label, Target(src, _)) => match &label[..] {
                [Inline::Str(s)] if src.starts_with("mailto:") => out.push_str(&format!("<{s}>")),
                [Inline::Str(s)] if *src == escape_uri(s) => out.push_str(src),
                _ => {
                    let page = src.strip_prefix('/').unwrap_or(src);
                    self.wrapped("[", label, &format!(" {page}]"), out, env)?;
                }
            },
            Inline::Image(attr, alt, Target(src, title)) => {
                let text = if title.is_empty() { self.inlines(alt, env)? } else { title.clone() };
                let text = (!title.is_empty() || !alt.is_empty()).then_some(&text[..]);
                push_image(out, "[", attr, src, text, "]", self.opts);
            }
            Inline::Note(bs) => {
                out.push('(');
                out.push_str(self.blocks(bs, env)?.trim());
                out.push(')');
            }
        }
        Ok(())
    }
}
