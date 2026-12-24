//! Vim help files.

use super::common::*;
use panoxide_core::ast::*;
use panoxide_core::uri::escape_uri;
use panoxide_core::util::{stringify, stringify_meta};
use panoxide_core::{Env, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::{
    blankline, cblock, cr, flush, hang, lblock, literal, nest, nowrap, rblock, real_length, space, vcat, vsep, Doc,
};
use panoxide_writer::{list_markers, make_sections, toc_tree, SectionOptions, SimpleTable, TocEntry};

/// Writes `vimdoc`.
pub fn write_vimdoc(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let text = |k: &str| doc.meta.get(k).map(stringify_meta);
    let mut w = Writer {
        opts,
        prefix: text("vimdoc-prefix"),
        shift: text("shiftwidth").and_then(|s| s.trim().parse().ok()).unwrap_or(4),
        notes: Vec::new(),
        upper: false,
        at_start: true,
    };
    let mut body = w.blocks(&doc.blocks, env)?;
    if body.render(None).trim_matches('\n').is_empty() {
        body = blankline();
    }
    if !w.notes.is_empty() {
        body += blankline() + w.rule() + blankline();
        for (n, note) in std::mem::take(&mut w.notes) {
            body += w.right(&format!("*footnote{n}*")) + cr() + note + blankline();
        }
    }
    // Lines are always filled.
    let wrapped = WriterOptions { wrap: WrapOption::Auto, ..opts.clone() };
    if opts.template.is_none() {
        return finish_with(&wrapped, env, body, Default::default(), true);
    }
    let mut ctx = context(doc, opts, env, &mut w, Writer::blocks, Writer::inlines)?;
    // The title is centred, and names of authors are not broken.
    let inlines = |v: &MetaValue| match v {
        MetaValue::MetaString(s) => vec![Inline::Str(s.clone())],
        MetaValue::MetaInlines(i) => i.clone(),
        MetaValue::MetaBlocks(bs) => match &bs[..] {
            [Block::Plain(i) | Block::Para(i)] => i.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    let title = w.inlines(&doc.meta.get("title").map(inlines).unwrap_or_default(), env)?;
    let mut authors = match doc.meta.get("author") {
        Some(MetaValue::MetaList(l)) => l.iter().map(stringify_meta).collect(),
        Some(m) => vec![stringify_meta(m)],
        None => Vec::new(),
    };
    authors.retain(|a| !a.is_empty());
    let mut by = Doc::Empty;
    for (i, a) in authors.iter().enumerate() {
        by += literal(if i == 0 { "by" } else { "," }) + space() + literal(a);
    }
    let combined = title.beside(by);
    if !combined.is_empty() {
        ctx.set("combined-title", cblock(opts.columns, combined));
    }
    let reminder = "Type |gO| to see the table of contents.";
    let indent = opts.columns.saturating_sub(real_length(reminder));
    ctx.define("toc-reminder", literal(&(" ".repeat(indent) + reminder)));
    ctx.define("modeline", format!("vim:tw={}:sw={}:ts={}:ft=help:norl:et:", opts.columns, w.shift, w.shift));
    if opts.table_of_contents {
        let sections = SectionOptions { number_sections: opts.number_sections, ..Default::default() };
        let sections = make_sections(&sections, doc.blocks.clone());
        let mut lines = Vec::new();
        w.toc(&toc_tree(&sections), 0, &mut lines);
        ctx.set("toc", vcat(lines));
    }
    finish_with(&wrapped, env, body, ctx, true)
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    /// Prepended to tags that are not commands.
    prefix: Option<String>,
    shift: usize,
    notes: Vec<(usize, Doc)>,
    /// Inside a heading written in capitals.
    upper: bool,
    /// Nothing has been written yet.
    at_start: bool,
}

impl Writer<'_> {
    fn tag(&self, id: &str) -> String {
        match &self.prefix {
            Some(p) if !id.is_empty() && !id.starts_with(':') => format!("{p}-{id}"),
            _ => id.to_string(),
        }
    }

    /// Text flush with the right margin; Vim hides the asterisks of a tag.
    fn right(&self, tag: &str) -> Doc {
        literal(&(" ".repeat((self.opts.columns + 2).saturating_sub(real_length(tag))) + tag))
    }

    /// A line with `tag` at the right margin.
    fn tagged(&self, text: Doc, tag: &str) -> Doc {
        let used = text.render(None).chars().count() + tag.chars().count();
        let gap = (self.opts.columns + 2).saturating_sub(used).max(1);
        text + literal(&(" ".repeat(gap) + tag))
    }

    fn rule(&self) -> Doc {
        literal(&" *".repeat(self.opts.columns / 2))
    }

    fn toc(&self, entries: &[TocEntry], indent: usize, out: &mut Vec<Doc>) {
        for e in entries.iter().filter(|e| e.level <= self.opts.toc_depth) {
            let (mut line, step) = match e.number.as_deref().filter(|_| self.opts.number_sections) {
                Some(n) => (format!("{n}{} ", if n.contains('.') { "" } else { "." }), n.len() + 1),
                None => (String::new(), 2),
            };
            let reference = format!("|{}|", self.tag(&e.id));
            let room = (self.opts.columns + 2).saturating_sub(indent + line.len() + real_length(&reference) + 1);
            let title = escape(&stringify(&without_notes(&e.title)));
            if real_length(&title) + 2 <= room {
                line.push_str(&title);
                line.push(' ');
            } else {
                let cut: String = title.chars().take(room.saturating_sub(3)).collect();
                line.push_str(cut.trim_end());
                line.push_str("...");
            }
            let end = (self.opts.columns + 1).saturating_sub(indent + real_length(&reference));
            let dots = end.saturating_sub(real_length(&line));
            line.push_str(&".".repeat(dots));
            let reference = if e.id.is_empty() { "" } else { &reference };
            out.push(literal(&format!("{}{line} {reference}", " ".repeat(indent))));
            self.toc(&e.children, indent + step, out);
        }
    }

    fn blocks(&mut self, bs: &[Block], env: &mut Env) -> Result<Doc> {
        let mut out = Doc::Empty;
        for b in bs {
            out += self.block(b, env)?;
        }
        Ok(out)
    }

    fn block(&mut self, b: &Block, env: &mut Env) -> Result<Doc> {
        let before = if std::mem::replace(&mut self.at_start, false) { Doc::Empty } else { blankline() };
        Ok(match b {
            Block::Plain(i) => self.inlines(i, env)? + cr(),
            Block::Para(i) => self.inlines(i, env)? + blankline(),
            Block::LineBlock(lines) => {
                let mut out = Doc::Empty;
                for l in lines {
                    out += self.inlines(l, env)? + cr();
                }
                out
            }
            Block::CodeBlock(Attr(_, classes, _), code) => {
                let lang = classes.first().map_or("", |c| c);
                literal(&format!(">{lang}"))
                    + cr()
                    + nest(self.shift, literal(code))
                    + cr()
                    + flush(literal("<"))
                    + cr()
            }
            Block::RawBlock(f, s) if f == "vimdoc" => literal(s) + cr(),
            Block::RawBlock(..) => Doc::Empty,
            Block::BlockQuote(bs) => match self.blocks(bs, env)? {
                Doc::Empty | Doc::CarriageReturn => blankline(),
                text => nest(2, text) + blankline(),
            },
            Block::BulletList(items) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(self.item(literal("- "), 2, it, env)?);
                }
                join_items(items, out)
            }
            Block::OrderedList(attrs, items) => {
                let mut out = Vec::with_capacity(items.len());
                for (it, m) in items.iter().zip(list_markers(attrs)) {
                    out.push(self.item(literal(&m) + space(), real_length(&m) + 1, it, env)?);
                }
                join_items(items, out)
            }
            Block::DefinitionList(items) => {
                let mut out = Doc::Empty;
                let end = if items.iter().all(|(_, defs)| is_compact(defs)) { cr() } else { blankline() };
                for (term, defs) in items {
                    out += self.term(term, env)? + cr();
                    for d in defs {
                        out += nest(self.shift, self.blocks(d, env)?) + end.clone();
                    }
                }
                out + blankline()
            }
            Block::Header(level, Attr(id, ..), i) => {
                let rule = match level {
                    1 => literal(&"=".repeat(self.opts.columns)) + cr(),
                    2 => literal(&"-".repeat(self.opts.columns)) + cr(),
                    _ => Doc::Empty,
                };
                let outer = std::mem::replace(&mut self.upper, !matches!(level, 1 | 2 | 4..));
                let title = self.inlines(i, env);
                self.upper = outer;
                let tag = if id.is_empty() { String::new() } else { format!("*{}*", self.tag(id)) };
                blankline() + rule + self.tagged(literal(&title?.render(None)), &tag) + blankline()
            }
            Block::HorizontalRule => self.rule() + blankline(),
            Block::Figure(_, _, bs) | Block::Div(_, bs) => self.blocks(bs, env)?,
            Block::Table(..) => self.table(before, &b.as_table().unwrap(), env)?,
        })
    }

    fn item(&mut self, marker: Doc, width: usize, item: &[Block], env: &mut Env) -> Result<Doc> {
        let text = match self.blocks(item, env)? {
            // Empty text at the start does not take up a line.
            Doc::Concat(mut v) if matches!(v[0], Doc::CarriageReturn) => {
                v.remove(0);
                Doc::Concat(v)
            }
            text => text,
        };
        let text = if ends_with_tight_list(item) { text.chomp() } else { text };
        if matches!(text, Doc::Empty | Doc::CarriageReturn) {
            return Ok(marker + cr());
        }
        Ok(hang(width, marker, text) + cr())
    }

    /// Spaces around a term are kept.
    fn term_text(&mut self, term: &[Inline], env: &mut Env) -> Result<Doc> {
        let (before, text, after) = split_space(self.inlines(term, env)?);
        Ok(nowrap(before) + text + nowrap(after))
    }

    /// A definition term, with the tag of its only element at the right margin.
    fn term(&mut self, term: &[Inline], env: &mut Env) -> Result<Doc> {
        let (id, text) = match term {
            [Inline::Code(Attr(id, ..), s)] if s.starts_with(':') => (id, literal(s)),
            [Inline::Code(Attr(id, ..), _) | Inline::Span(Attr(id, ..), _)] if !id.is_empty() => {
                (id, self.term_text(term, env)?)
            }
            _ => return self.term_text(term, env),
        };
        let tag = format!("*{}*", self.tag(id));
        if real_length(&text.render(None)) + real_length(&tag) > self.opts.columns {
            Ok(self.right(&tag) + cr() + text)
        } else {
            Ok(self.tagged(literal(&text.render(None)), &tag))
        }
    }

    fn table(&mut self, before: Doc, t: &Table, env: &mut Env) -> Result<Doc> {
        let spans = |r: &Row| r.1.iter().any(|c| c.2 > 1 || c.3 > 1);
        let rows = || t.head.1.iter().chain(t.bodies.iter().flat_map(|b| b.2.iter().chain(&b.3))).chain(&t.foot.1);
        let simple = SimpleTable::new(t);
        let caption = self.blocks(&t.caption.1, env)?;
        let caption = if caption.is_empty() { caption } else { blankline() + caption };
        let header = simple.has_header();
        let relative = simple.widths.iter().any(|w| *w != 0.0);
        let one_line = !relative && rows().flat_map(|r| &r.1).all(|c| is_line(&c.4));
        let plain = rows().flat_map(|r| &r.1).all(|c| matches!(c.4[..], [] | [Block::Plain(_)]));
        let mut cells = Vec::with_capacity(simple.rows.len() + 1);
        for r in header.then_some(&simple.header).into_iter().chain(&simple.rows) {
            cells.push(r.iter().map(|c| self.blocks(c, env)).collect::<Result<Vec<_>>>()?);
        }
        if rows().any(spans) || !one_line && !plain {
            return Ok(literal("[TABLE]") + caption + blankline());
        }
        let total = self.opts.columns.saturating_sub(self.shift + 3 * simple.widths.len()) as f64;
        let mut widths = vec![0; simple.alignments.len()];
        for r in &cells {
            for ((w, c), part) in widths.iter_mut().zip(r).zip(&simple.widths) {
                let content = if relative && self.opts.wrap == WrapOption::Auto { c.min_offset() } else { c.offset() };
                *w = (*w).max(content + 2).max((total * part) as usize);
            }
        }
        let mut lines = Vec::with_capacity(cells.len());
        for (n, r) in cells.into_iter().enumerate() {
            let mut line = Doc::Empty;
            for (i, c) in r.into_iter().enumerate() {
                if i > 0 {
                    line += lblock(1, literal(" "));
                }
                let c = c.chomp();
                line += match simple.alignments[i] {
                    Alignment::AlignRight => rblock(widths[i], c),
                    Alignment::AlignCenter => cblock(widths[i], c),
                    _ => lblock(widths[i], c),
                };
            }
            lines.push(if n == 0 && header { literal(&(line.render(None) + " ~")) } else { line });
        }
        let body = if one_line { vcat(lines) } else { vsep(lines) };
        Ok(before + nest(self.shift, body + caption) + blankline())
    }

    fn inlines(&mut self, inl: &[Inline], env: &mut Env) -> Result<Doc> {
        let mut out = Doc::Empty;
        for i in inl {
            out += self.inline(i, env)?;
        }
        Ok(out)
    }

    fn inline(&mut self, i: &Inline, env: &mut Env) -> Result<Doc> {
        Ok(match i {
            Inline::Str(s) => {
                let s = escape(s);
                literal(&if self.upper { s.to_uppercase() } else { s })
            }
            Inline::Emph(x)
            | Inline::Strong(x)
            | Inline::Underline(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::SmallCaps(x)
            | Inline::Cite(_, x)
            | Inline::Span(_, x) => self.inlines(x, env)?,
            Inline::Quoted(QuoteType::SingleQuote, x) => literal("'") + self.inlines(x, env)? + literal("'"),
            Inline::Quoted(QuoteType::DoubleQuote, x) => literal("\"") + self.inlines(x, env)? + literal("\""),
            Inline::Code(_, s) => literal(&match help_topic(s) {
                Some(topic) => format!("|{topic}|"),
                None => format!("`{s}`"),
            }),
            Inline::Space => space(),
            Inline::SoftBreak => match self.opts.wrap {
                WrapOption::Auto => space(),
                WrapOption::None => literal(" "),
                WrapOption::Preserve => literal("\n"),
            },
            Inline::LineBreak => literal("\n"),
            Inline::Math(_, s) => literal(&format!("`${s}$`")),
            Inline::RawInline(f, s) if f == "vimdoc" => literal(s),
            Inline::RawInline(..) | Inline::Image(..) => Doc::Empty,
            Inline::Link(_, label, Target(src, _)) => {
                let target = match help_link(src) {
                    Some(topic) => format!("|{topic}|"),
                    None => src.strip_prefix("mailto:").unwrap_or(src).to_string(),
                };
                let auto = matches!(&label[..], [Inline::Str(s)]
                    if escape_uri(s) == *src || src.strip_prefix("mailto:") == Some(&s[..]));
                if auto && panoxide_core::uri::is_absolute_uri(src) {
                    literal(&target)
                } else {
                    let (before, label, after) = split_space(self.inlines(label, env)?);
                    before + literal(label.render(None).trim_end()) + after + space() + literal(&target)
                }
            }
            Inline::Note(bs) => {
                let n = self.notes.len() + 1;
                let text = self.blocks(bs, env)?;
                self.notes.push((n, text));
                space() + literal(&format!("|footnote{n}|"))
            }
        })
    }
}

fn join_items(items: &[Vec<Block>], docs: Vec<Doc>) -> Doc {
    (if is_compact(items) { vcat(docs) } else { vsep(docs) }) + blankline()
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '’' => out.push('\''),
            '—' => out.push_str("---"),
            '–' => out.push_str("--"),
            '…' => out.push_str("..."),
            // Soft hyphen.
            '\u{ad}' => {}
            c => out.push(c),
        }
    }
    out
}

/// The topic of code like `:h topic`.
fn help_topic(s: &str) -> Option<&str> {
    let mut words = s.split_whitespace();
    let command = words.next()?;
    let topic = words.next()?;
    (matches!(command, ":h" | ":help") && words.next().is_none()).then_some(topic)
}

/// The topic of a link to one of the web versions of the Vim or Neovim documentation.
fn help_link(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let path = ["vimhelp.org/", "neo.vimhelp.org/", "neovim.io/doc/user/"].iter().find_map(|p| rest.strip_prefix(p))?;
    let (file, topic) = path.split_once('#').unwrap_or((path, ""));
    if file.is_empty() {
        return None;
    }
    if !topic.is_empty() {
        return Some(topic.to_string());
    }
    let name = file.strip_suffix(".html").unwrap_or(file);
    Some(format!("{}.txt", name.strip_suffix(".txt").unwrap_or(name)))
}
