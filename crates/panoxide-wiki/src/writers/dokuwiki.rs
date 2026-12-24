//! DokuWiki markup.

use super::common::*;
use panoxide_core::ast::*;
use panoxide_core::uri::escape_uri;
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::{ext, Env, Output, Result, WriterOptions};
use panoxide_layout::literal;
use panoxide_writer::SimpleTable;

/// Writes `dokuwiki`.
pub fn write_dokuwiki(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Writer { opts, level: 0, in_list: false, quote: 0, line: false, cell: false, list_cell: false };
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

struct Writer<'a> {
    opts: &'a WriterOptions,
    /// Number of enclosing lists.
    level: usize,
    /// Directly inside a list, where paragraphs do not end with a blank line.
    in_list: bool,
    /// Number of enclosing block quotes.
    quote: usize,
    /// Inside a heading or table cell, where line breaks are not possible.
    line: bool,
    /// Inside a table cell, where lists are indented less.
    cell: bool,
    /// Inside a table that belongs to a list item.
    list_cell: bool,
}

/// GeSHi names of languages known by another name in KDE syntax definitions.
fn geshi_name(lang: &str) -> &str {
    match lang {
        "coffee" => "cofeescript",
        "commonlisp" => "lisp",
        "cs" => "csharp",
        "gcc" => "c",
        "html" => "html5",
        "makefile" => "make",
        "objectivec" => "objc",
        "r" => "rsplus",
        "sci" => "scilab",
        "sqlmysql" => "mysql",
        "sqlpostgresql" => "postgresql",
        "xorg" => "xorgconf",
        l => l,
    }
}

impl Writer<'_> {
    fn blocks(&mut self, bs: &[Block], env: &mut Env) -> Result<String> {
        let mut out = String::new();
        for (i, b) in merge_raw(bs).iter().enumerate() {
            if i > 0 {
                out.push_str(if self.cell { "\\\\ \\\\ " } else { "\n" });
            }
            let text = match b {
                Block::Plain(x) if self.cell => self.inlines(&without_final_break(x), env)?,
                Block::Para(x) if self.cell && (self.list_cell || self.in_list) => {
                    self.block(&Block::Para(without_final_break(x).into_owned()), env)?
                }
                Block::LineBlock(lines) if self.cell && (self.list_cell || self.in_list) => {
                    self.block(&Block::Para(without_final_break(&joined_lines(lines)).into_owned()), env)?
                }
                _ => self.block(b, env)?,
            };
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

    fn quote_prefix(&self) -> String {
        if self.quote == 0 {
            String::new()
        } else {
            ">".repeat(self.quote) + " "
        }
    }

    fn block(&mut self, b: &Block, env: &mut Env) -> Result<String> {
        Ok(match b {
            Block::Plain(i) => self.inlines(i, env)?,
            Block::Para(i) => format!("{}{}{}", self.quote_prefix(), self.inlines(i, env)?, self.end()),
            Block::LineBlock(lines) => self.block(&Block::Para(joined_lines(lines)), env)?,
            Block::Div(_, bs) => self.blocks(bs, env)? + self.end(),
            Block::Figure(_, Caption(_, caption), bs) => {
                let mut s = self.blocks(bs, env)?;
                if !caption.is_empty() {
                    if !bs.is_empty() {
                        s.push_str(if self.cell { "\\\\ \\\\ " } else { "\n" });
                    }
                    s.push_str(&self.blocks(caption, env)?);
                    if !self.cell {
                        s.push_str(self.end());
                    }
                }
                s + self.end()
            }
            Block::RawBlock(f, s) if f == "dokuwiki" => s.clone(),
            Block::RawBlock(f, s) if f == "html" && self.opts.has(ext::RAW_HTML) => format!("<HTML>\n{s}\n</HTML>"),
            Block::RawBlock(..) => String::new(),
            Block::HorizontalRule => "\n----\n".into(),
            Block::Header(level, _, i) => {
                let outer = std::mem::replace(&mut self.line, true);
                let text = self.inlines(&[Inline::Str(plain_text(i, self.opts))], env);
                self.line = outer;
                let eq = "=".repeat((7 - level).max(0) as usize);
                format!("{eq} {} {eq}\n", text?)
            }
            Block::CodeBlock(Attr(_, classes, _), code) => {
                let lang = classes.first().map_or(String::new(), |c| format!(" {}", geshi_name(c)));
                let nl = if code.ends_with('\n') { "" } else { "\n" };
                format!("{}<code{lang}>\n{code}{nl}</code>\n", self.quote_prefix())
            }
            Block::BlockQuote(bs) => {
                self.quote += 1;
                let r = self.blocks(bs, env);
                self.quote -= 1;
                r?
            }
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

    fn list(&mut self, b: &Block, env: &mut Env) -> Result<String> {
        let mut out = Vec::new();
        match b {
            Block::BulletList(items) => {
                let lead = format!("{}{}* ", self.quote_prefix(), "  ".repeat(self.level - usize::from(self.cell)));
                for it in items {
                    let text = match &it[..] {
                        [first, code @ Block::CodeBlock(..)] => self.block(first, env)? + &self.block(code, env)?,
                        _ => it.iter().map(|b| self.block(b, env)).collect::<Result<Vec<_>>>()?.join("\n"),
                    };
                    out.push(lead.clone() + &wrap(is_simple_item(it), text));
                }
            }
            Block::OrderedList(_, items) => {
                let lead = format!("{}{}- ", self.quote_prefix(), "  ".repeat(self.level - usize::from(self.cell)));
                let quote = std::mem::take(&mut self.quote);
                for it in items {
                    out.push(lead.clone() + &wrap(is_simple_item(it), self.blocks(it, env)?));
                }
                self.quote = quote;
            }
            Block::DefinitionList(items) => {
                let lead = format!("{}{}* ", self.quote_prefix(), "  ".repeat(self.level - usize::from(self.cell)));
                let quote = std::mem::take(&mut self.quote);
                for (term, defs) in items {
                    let term = self.inlines(term, env)?;
                    let simple = defs.iter().all(|d| is_simple_item(d));
                    let defs = defs.iter().map(|d| self.blocks(d, env)).collect::<Result<Vec<_>>>()?;
                    let text = wrap(simple, defs.join(if simple { "; " } else { "\n" }));
                    out.push(format!("{lead}**{term}** {text}"));
                }
                self.quote = quote;
            }
            _ => unreachable!("not a list"),
        }
        Ok(out.join("\n"))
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
        let mut rows = Vec::with_capacity(simple.rows.len() + 1);
        for r in simple.has_header().then_some(&simple.header).into_iter().chain(&simple.rows) {
            rows.push(r.iter().map(|c| self.cell(c, env)).collect::<Result<Vec<_>>>()?);
        }
        let widths = column_widths(&rows, &simple.alignments);
        for (i, r) in rows.iter().enumerate() {
            let sep = if i == 0 && simple.has_header() { '^' } else { '|' };
            out.push(sep);
            for ((c, w), a) in r.iter().zip(&widths).zip(&simple.alignments) {
                pad(&mut out, c, *w, *a);
                out.push(sep);
            }
            out.push('\n');
        }
        Ok(out)
    }

    fn cell(&mut self, bs: &[Block], env: &mut Env) -> Result<String> {
        let outer = (self.in_list, self.quote, self.line, self.cell, self.list_cell);
        self.list_cell |= self.in_list;
        (self.in_list, self.quote, self.line, self.cell) = (false, 0, true, true);
        let text = self.blocks(bs, env);
        (self.in_list, self.quote, self.line, self.cell, self.list_cell) = outer;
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
            Inline::Str(s) => push_quoted(out, s, &["//", "**", "__"], "%%"),
            Inline::Emph(x) => self.wrapped("//", x, "//", out, env)?,
            Inline::Strong(x) => self.wrapped("**", x, "**", out, env)?,
            Inline::Underline(x) => self.wrapped("__", x, "__", out, env)?,
            Inline::Strikeout(x) => self.wrapped("<del>", x, "</del>", out, env)?,
            Inline::Superscript(x) => self.wrapped("<sup>", x, "</sup>", out, env)?,
            Inline::Subscript(x) => self.wrapped("<sub>", x, "</sub>", out, env)?,
            Inline::SmallCaps(x) | Inline::Cite(_, x) | Inline::Span(_, x) => self.wrapped("", x, "", out, env)?,
            Inline::Quoted(QuoteType::SingleQuote, x) => self.wrapped("‘", x, "’", out, env)?,
            Inline::Quoted(QuoteType::DoubleQuote, x) => self.wrapped("“", x, "”", out, env)?,
            Inline::Code(_, s) => {
                out.push_str("''%%");
                out.push_str(s);
                out.push_str("%%''");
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
            Inline::RawInline(f, s) if f == "dokuwiki" => out.push_str(s),
            Inline::RawInline(f, s) if f == "html" && self.opts.has(ext::RAW_HTML) => {
                out.push_str("<html>");
                out.push_str(s);
                out.push_str("</html>");
            }
            Inline::RawInline(..) => {}
            Inline::Link(_, label, Target(src, _)) => match &label[..] {
                [Inline::Str(s)] if src.starts_with("mailto:") => out.push_str(&format!("<{s}>")),
                [Inline::Str(s)] if *src == escape_uri(s) => out.push_str(src),
                _ => {
                    let page = src.strip_prefix('/').unwrap_or(src);
                    self.wrapped(&format!("[[{page}|"), label, "]]", out, env)?;
                }
            },
            Inline::Image(attr, alt, Target(src, title)) => {
                let text = if title.is_empty() { self.inlines(alt, env)? } else { title.clone() };
                let text = (!title.is_empty() || !alt.is_empty()).then_some(&text[..]);
                push_image(out, "{{", attr, src, text, "}}", self.opts);
            }
            Inline::Note(bs) => {
                let quote = std::mem::take(&mut self.quote);
                let text = self.blocks(bs, env);
                self.quote = quote;
                let text = text?;
                out.push_str("((");
                out.push_str(&text);
                out.push_str("))");
            }
        }
        Ok(())
    }
}

fn wrap(simple: bool, text: String) -> String {
    if simple {
        text
    } else {
        format!("<WRAP>\n{text}\n</WRAP>")
    }
}

/// Whether an item needs no `<WRAP>` tags.
fn is_simple_item(item: &[Block]) -> bool {
    match item {
        [] => true,
        [Block::Div(_, bs)] => is_simple_item(bs),
        [b, Block::CodeBlock(..)] => is_text(b),
        [b, rest @ ..] => is_text(b) && rest.iter().all(is_simple_list),
    }
}

fn is_simple_list(b: &Block) -> bool {
    match b {
        Block::BulletList(items) => items.iter().all(|i| is_simple_item(i)),
        Block::OrderedList(ListAttributes(start, ..), items) => *start == 1 && items.iter().all(|i| is_simple_item(i)),
        Block::DefinitionList(items) => items.iter().all(|(_, defs)| defs.iter().all(|d| is_simple_item(d))),
        _ => false,
    }
}

fn is_text(b: &Block) -> bool {
    match b {
        Block::Plain(_) | Block::Para(_) => true,
        Block::Div(_, bs) => matches!(&bs[..], [b] if is_text(b)),
        _ => false,
    }
}
