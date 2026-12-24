//! XWiki syntax 2.0.

use super::common::*;
use super::pygments::known_language;
use panoxide_core::ast::*;
use panoxide_core::uri::is_absolute_uri;
use panoxide_core::{Env, Output, Result, WriterOptions};
use panoxide_layout::literal;
use panoxide_writer::SimpleTable;

/// Writes `xwiki`.
pub fn write_xwiki(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Writer { prefix: String::new() };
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

struct Writer {
    /// Markers of the enclosing lists, e.g. `*1`.
    prefix: String,
}

fn anchor(id: &str) -> String {
    if id.is_empty() {
        String::new()
    } else {
        format!("{{{{id name=\"{id}\" /}}}}")
    }
}

impl Writer {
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

    /// The newline ending an outermost list.
    fn end(&self) -> &'static str {
        if self.prefix.is_empty() {
            "\n"
        } else {
            ""
        }
    }

    fn block(&mut self, b: &Block, env: &mut Env) -> Result<String> {
        Ok(match b {
            Block::Plain(i) => self.inlines(i, env)?,
            Block::Para(i) => self.inlines(i, env)? + "\n",
            Block::LineBlock(lines) => {
                let lines = lines.iter().map(|l| self.inlines(l, env)).collect::<Result<Vec<_>>>()?;
                lines.join("\\\\") + "\n"
            }
            Block::Div(Attr(id, ..), bs) => anchor(id) + &self.blocks(bs, env)?,
            Block::Figure(Attr(id, ..), _, bs) => format!("(((\n{}{}\n)))", anchor(id), self.blocks(bs, env)?),
            Block::RawBlock(f, s) if f == "xwiki" => s.clone(),
            Block::RawBlock(..) => String::new(),
            Block::HorizontalRule => "\n----\n".into(),
            Block::Header(level, Attr(id, ..), i) => {
                let eq = "=".repeat((*level).max(0) as usize);
                format!("{eq} {} {}{eq}\n", self.inlines(i, env)?, anchor(id))
            }
            Block::CodeBlock(attr, code) => format!("\n{}\n{code}\n{{{{/code}}}}\n", open_code(attr)),
            Block::BlockQuote(bs) => {
                let inner = self.blocks(bs, env)?;
                let lines: Vec<_> = inner.split('\n').map(|l| format!(">{l}")).collect();
                lines.join("\n")
            }
            Block::Table(..) => self.table(&b.as_table().unwrap(), env)?,
            Block::BulletList(items) => self.list('*', items, env)?,
            Block::OrderedList(_, items) => self.list('1', items, env)?,
            Block::DefinitionList(items) => {
                let prefix = self.prefix.clone();
                let mut out = Vec::new();
                for (term, defs) in items {
                    let term = self.inlines(term, env)?;
                    self.prefix.push(';');
                    let defs = defs
                        .iter()
                        .map(|d| Ok(format!("{prefix}: {}", self.blocks(d, env)?)))
                        .collect::<Result<Vec<_>>>();
                    self.prefix.pop();
                    out.push(format!("{prefix}; {term}\n{}", defs?.join("\n")));
                }
                out.join("\n") + self.end()
            }
        })
    }

    fn list(&mut self, mark: char, items: &[Vec<Block>], env: &mut Env) -> Result<String> {
        self.prefix.push(mark);
        let mut out = Vec::with_capacity(items.len());
        for it in items {
            let text = self.blocks(it, env)?;
            out.push(format!("{}. {}", self.prefix, text.trim()));
        }
        self.prefix.pop();
        Ok(out.join("\n") + self.end())
    }

    fn table(&mut self, t: &Table, env: &mut Env) -> Result<String> {
        let simple = SimpleTable::new(t);
        let mut out = String::new();
        if !simple.header.is_empty() {
            self.row(&mut out, "|=", &simple.header, env)?;
        }
        for r in &simple.rows {
            self.row(&mut out, "|", r, env)?;
        }
        Ok(out)
    }

    fn row(&mut self, out: &mut String, mark: &str, cells: &[Vec<Block>], env: &mut Env) -> Result<()> {
        for (i, c) in cells.iter().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            out.push_str(mark);
            let text = self.blocks(c, env)?;
            if text.contains('\n') {
                out.push_str(&format!("((({text})))"));
            } else {
                out.push_str(&text);
            }
        }
        out.push('\n');
        Ok(())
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
            Inline::Str(s) => push_escaped(out, s),
            Inline::Emph(x) => self.wrapped("//", x, "//", out, env)?,
            Inline::Strong(x) => self.wrapped("**", x, "**", out, env)?,
            Inline::Underline(x) => self.wrapped("__", x, "__", out, env)?,
            Inline::Strikeout(x) => self.wrapped("--", x, "--", out, env)?,
            Inline::Superscript(x) => self.wrapped("^^", x, "^^", out, env)?,
            Inline::Subscript(x) => self.wrapped(",,", x, ",,", out, env)?,
            Inline::SmallCaps(x) | Inline::Cite(_, x) => self.wrapped("", x, "", out, env)?,
            Inline::Span(Attr(id, ..), x) => self.wrapped(&anchor(id), x, "", out, env)?,
            Inline::Quoted(QuoteType::SingleQuote, x) => self.wrapped("‘", x, "’", out, env)?,
            Inline::Quoted(QuoteType::DoubleQuote, x) => self.wrapped("“", x, "”", out, env)?,
            Inline::Code(attr, s) => {
                out.push_str(&open_code(attr));
                out.push_str(s);
                out.push_str("{{/code}}");
            }
            Inline::Space => out.push(' '),
            Inline::SoftBreak => out.push(' '),
            Inline::LineBreak => out.push_str("\\\\"),
            Inline::Math(_, s) => {
                out.push_str("{{formula}}");
                out.push_str(s);
                out.push_str("{{/formula}}");
            }
            Inline::RawInline(f, s) if f == "xwiki" => out.push_str(s),
            Inline::RawInline(..) => {}
            Inline::Link(Attr(id, ..), label, Target(src, _)) => {
                match &label[..] {
                    [Inline::Str(s)] if s == src && is_absolute_uri(src) => out.push_str(src),
                    _ => self.wrapped("[[", label, &format!(">>{src}]]"), out, env)?,
                }
                out.push_str(&anchor(id));
            }
            Inline::Image(_, alt, Target(src, title)) => {
                let alt = self.inlines(alt, env)?;
                let mut params = Vec::new();
                if !alt.is_empty() {
                    params.push(format!("alt=\"{alt}\""));
                }
                if !title.is_empty() {
                    params.push(format!("title=\"{title}\""));
                }
                let sep = if params.is_empty() { "" } else { "||" };
                out.push_str(&format!("[[image:{src}{sep}{}]]", params.join(" ")));
            }
            Inline::Note(bs) => {
                out.push_str("{{footnote}}");
                out.push_str(self.blocks(bs, env)?.trim());
                out.push_str("{{/footnote}}");
            }
        }
        Ok(())
    }
}

fn open_code(Attr(_, classes, _): &Attr) -> String {
    match known_language(classes) {
        Some(lang) => format!("{{{{code language=\"{lang}\"}}}}"),
        None => "{{code}}".into(),
    }
}

/// Escapes `~` and doubled markup characters with `~`.
fn push_escaped(out: &mut String, s: &str) {
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '~' {
            out.push_str("~~");
        } else if "*,-/^".contains(c) && chars.peek() == Some(&c) {
            chars.next();
            out.extend(['~', c, '~', c]);
        } else {
            out.push(c);
        }
    }
}
