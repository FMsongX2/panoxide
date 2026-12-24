//! AsciiDoc, for Asciidoctor and for the older asciidoc-py.

use super::common::*;
use panoxide_core::ast::*;
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::image::Dimension;
use panoxide_core::uri::is_absolute_uri;
use panoxide_core::util::{auto_identifier, blocks_to_inlines, heading_identifier, stringify, stringify_blocks};
use panoxide_core::{Env, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::{blankline, cr, flush, literal, nest, nowrap, space, vcat, vsep, Doc};

#[derive(Clone, Copy, PartialEq)]
enum Flavor {
    AsciiDoc,
    Legacy,
    Asciidoctor,
}

/// Writes `asciidoc`.
pub fn write_asciidoc(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Flavor::AsciiDoc)
}

/// Writes `asciidoc_legacy`.
pub fn write_asciidoc_legacy(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Flavor::Legacy)
}

/// Writes `asciidoctor`.
pub fn write_asciidoctor(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write(doc, opts, env, Flavor::Asciidoctor)
}

fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env, flavor: Flavor) -> Result<Output> {
    let mut w = Writer {
        opts,
        flavor,
        bullets: 0,
        numbers: 0,
        terms: 0,
        in_item: false,
        table: 0,
        math: false,
        label: false,
        ids: UsedIdentifiers::new(),
    };
    let body = w.blocks(&doc.blocks, env)?;
    if opts.template.is_none() {
        return finish_with(opts, env, body, Default::default(), true);
    }
    let given = |v: &MetaValue| match v {
        MetaValue::MetaString(_) => true,
        MetaValue::MetaInlines(i) => !i.is_empty(),
        MetaValue::MetaBlocks(bs) => matches!(&bs[..], [Block::Plain(i) | Block::Para(i)] if !i.is_empty()),
        _ => false,
    };
    let has_title = doc.meta.get("title").is_some_and(given)
        || doc.meta.get("date").is_some_and(given)
        || doc.meta.get("author").is_some_and(|v| match v {
            MetaValue::MetaList(l) => !l.is_empty(),
            v => given(v) || matches!(v, MetaValue::MetaInlines(_)),
        });
    let mut ctx = context(doc, opts, env, &mut w, Writer::blocks, |w, i, e| Ok(w.inlines(i, e)?.chomp()))?;
    if w.math && flavor != Flavor::Legacy {
        ctx.define("math", true);
    }
    ctx.define("titleblock", has_title);
    finish_with(opts, env, body, ctx, true)
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Head,
    Body,
    Foot,
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    flavor: Flavor,
    /// Nesting depth of bullet, ordered and definition lists.
    bullets: usize,
    numbers: usize,
    terms: usize,
    /// Directly inside a list item, where paragraphs do not end with a blank line.
    in_item: bool,
    /// Nesting depth of tables.
    table: usize,
    math: bool,
    /// Inside a link label, where commas are special.
    label: bool,
    ids: UsedIdentifiers,
}

const ADMONITIONS: &[&str] =
    &["attention", "caution", "danger", "error", "hint", "important", "note", "tip", "warning", "sidebar"];

impl Writer<'_> {
    fn blocks(&mut self, bs: &[Block], env: &mut Env) -> Result<Doc> {
        let mut out = Doc::Empty;
        for b in bs {
            out += self.block(b, env)?;
        }
        Ok(out)
    }

    fn block(&mut self, b: &Block, env: &mut Env) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) => self.inlines(i, env)?.nestle() + self.end(),
            Block::Para(i) => {
                let text = self.inlines(i, env)?.nestle();
                let guard = is_ambiguous(&text.render(None));
                (if guard { literal("{empty}") } else { Doc::Empty }) + text + self.end()
            }
            Block::LineBlock(lines) => {
                let mut text = Doc::Empty;
                for (i, l) in lines.iter().enumerate() {
                    if i > 0 {
                        text += cr();
                    }
                    text += if l.is_empty() { blankline() } else { nowrap(self.inlines(l, env)?) };
                }
                literal("[verse]") + cr() + literal("--") + cr() + text + cr() + literal("--") + blankline()
            }
            Block::RawBlock(f, s) if self.is_raw(f) => literal(s),
            Block::RawBlock(..) => Doc::Empty,
            Block::HorizontalRule => blankline() + literal("'''''") + blankline(),
            Block::Header(level, Attr(id, ..), i) => {
                let text = self.inlines(i, env)?;
                let auto = self.auto_id(i);
                let anchor =
                    if id.is_empty() || *id == auto { Doc::Empty } else { literal(&format!("[[{id}]]")) + cr() };
                anchor + literal(&("=".repeat((level + 1).max(0) as usize) + " ")) + nowrap(text) + blankline()
            }
            Block::CodeBlock(Attr(_, classes, _), code) => {
                if classes.is_empty() {
                    return Ok(flush(literal("....") + cr() + literal(code) + cr() + literal("....")) + blankline());
                }
                let lines = if classes.iter().any(|c| c == "numberLines") { "%linesnum" } else { "" };
                let langs: String = classes.iter().filter(|c| *c != "numberLines").map(|c| format!(",{c}")).collect();
                let fence = || cr() + literal("----");
                flush(literal(&format!("[source{lines}{langs}]")) + fence() + cr() + literal(code) + fence())
                    + blankline()
            }
            Block::BlockQuote(bs) => {
                let nested = bs.iter().any(|b| matches!(b, Block::BlockQuote(_)));
                let in_item = std::mem::replace(&mut self.in_item, false);
                let text = self.blocks(bs, env);
                self.in_item = in_item;
                let text = if nested { literal("--") + cr() + text? + cr() + literal("--") } else { text?.chomp() };
                literal("____") + cr() + text + cr() + literal("____") + blankline()
            }
            Block::Table(..) => self.table(&b.as_table().unwrap(), env)?,
            Block::BulletList(items) => {
                self.bullets += 1;
                let marker = "*".repeat(self.bullets) + " ";
                let list = self.items(&marker, items, env);
                self.bullets -= 1;
                list? + blankline()
            }
            Block::OrderedList(ListAttributes(start, style, _), items) => {
                self.numbers += 1;
                let marker = ".".repeat(self.numbers) + " ";
                let list = self.items(&marker, items, env);
                self.numbers -= 1;
                let mut attrs = Vec::new();
                match style {
                    ListNumberStyle::DefaultStyle | ListNumberStyle::Example => {}
                    ListNumberStyle::Decimal => attrs.push("arabic".to_string()),
                    ListNumberStyle::LowerAlpha => attrs.push("loweralpha".into()),
                    ListNumberStyle::UpperAlpha => attrs.push("upperalpha".into()),
                    ListNumberStyle::LowerRoman => attrs.push("lowerroman".into()),
                    ListNumberStyle::UpperRoman => attrs.push("upperroman".into()),
                }
                if *start != 1 {
                    attrs.push(format!("start={start}"));
                }
                let attrs =
                    if attrs.is_empty() { Doc::Empty } else { literal(&format!("[{}]", attrs.join(", "))) + cr() };
                attrs + list? + blankline()
            }
            Block::DefinitionList(items) => {
                self.terms += 1;
                let list = self.definitions(items, env);
                self.terms -= 1;
                list? + blankline()
            }
            Block::Figure(Attr(id, ..), Caption(_, caption), bs) => match &bs[..] {
                [Block::Plain(i)] if matches!(i[..], [Inline::Image(..)]) => {
                    let Inline::Image(attr, alt, target) = &i[0] else { unreachable!() };
                    let title = if caption.is_empty() {
                        Doc::Empty
                    } else {
                        let caption = blocks_to_inlines(caption, &[Inline::LineBreak]);
                        literal(".") + nowrap(self.inlines(&caption, env)?) + cr()
                    };
                    let anchor = if id.is_empty() { Doc::Empty } else { literal(&format!("[#{id}]")) + cr() };
                    title + anchor + literal("image::") + self.image(attr, alt, target, env)? + blankline()
                }
                _ => self.blocks(bs, env)?,
            },
            Block::Div(Attr(id, classes, _), bs) => {
                if let [Block::Header(level, Attr(own, ..), i), rest @ ..] = &bs[..] {
                    let admonition = classes.iter().any(|c| ADMONITIONS.contains(&&c[..]));
                    if !admonition && own.is_empty() || classes.iter().any(|c| c == "section") {
                        let id = if id.is_empty() { own } else { id };
                        let attr = Attr(id.clone(), Vec::new(), Vec::new());
                        return Ok(self.block(&Block::Header(*level, attr, i.clone()), env)? + self.blocks(rest, env)?);
                    }
                }
                let anchor = if id.is_empty() { Doc::Empty } else { literal(&format!("[[{id}]]")) + cr() };
                match classes.iter().find(|c| ADMONITIONS.contains(&&c[..])) {
                    Some(kind) => anchor + self.admonition(kind, bs, env)? + blankline(),
                    None if self.in_item => {
                        let mut out = anchor;
                        for b in bs {
                            out += self.block(b, env)?;
                            if matches!(b, Block::Plain(_) | Block::Para(_)) {
                                out += blankline();
                            }
                        }
                        out + blankline()
                    }
                    None => anchor + self.blocks(bs, env)? + blankline(),
                }
            }
        })
    }

    fn end(&self) -> Doc {
        if self.in_item {
            cr()
        } else {
            blankline()
        }
    }

    fn is_raw(&self, format: &str) -> bool {
        format == "asciidoc" || format == self.opts.format
    }

    fn auto_id(&mut self, i: &[Inline]) -> String {
        let base = if self.flavor == Flavor::AsciiDoc {
            heading_identifier(i, self.opts.extensions)
        } else {
            Some(auto_identifier(i, false))
        };
        base.map(|base| self.ids.unique(&base)).unwrap_or_default()
    }

    fn admonition(&mut self, kind: &str, bs: &[Block], env: &mut Env) -> Result<Doc> {
        let in_item = std::mem::replace(&mut self.in_item, false);
        let r = self.admonition_inner(kind, bs, env);
        self.in_item = in_item;
        r
    }

    fn admonition_inner(&mut self, kind: &str, bs: &[Block], env: &mut Env) -> Result<Doc> {
        let (title, rest) = match bs {
            [Block::Div(Attr(_, classes, _), title), rest @ ..] if classes.iter().any(|c| c == "title") => {
                (&title[..], rest)
            }
            _ => (&[][..], bs),
        };
        let title = if title.is_empty() || stringify_blocks(title).eq_ignore_ascii_case(kind) {
            Doc::Empty
        } else {
            literal(".") + self.blocks(title, env)?.chomp() + cr()
        };
        let fence = if kind == "sidebar" { "****" } else { "====" };
        let body = self.blocks(rest, env)?.chomp();
        Ok(literal(&format!("[{}]", kind.to_uppercase()))
            + cr()
            + title
            + literal(fence)
            + cr()
            + body
            + cr()
            + literal(fence))
    }

    fn items(&mut self, marker: &str, items: &[Vec<Block>], env: &mut Env) -> Result<Doc> {
        let mut out = Doc::Empty;
        let in_item = std::mem::replace(&mut self.in_item, true);
        for it in items {
            out += literal(marker) + self.item(it, marker.starts_with('*'), env)?.chomp() + cr();
        }
        self.in_item = in_item;
        Ok(out)
    }

    fn item(&mut self, item: &[Block], bullet: bool, env: &mut Env) -> Result<Doc> {
        let (mut out, rest) = match item {
            [first @ (Block::Plain(i) | Block::Para(i)), rest @ ..] if !is_display_math(i.first()) => {
                let task = match &i[..] {
                    [Inline::Str(s), Inline::Space, ..] if bullet && self.flavor != Flavor::Legacy => match &s[..] {
                        "☐" => Some("[ ]"),
                        "☒" => Some("[x]"),
                        _ => None,
                    },
                    _ => None,
                };
                let text = match task {
                    Some(mark) => literal(mark) + self.inlines(&i[1..], env)?,
                    None => self.block(first, env)?,
                };
                (text, rest)
            }
            _ => (literal("{blank}"), item),
        };
        // Whether the text would run into a list after it.
        let mut open = false;
        for b in rest {
            let text = self.block(b, env)?;
            if matches!(b, Block::BulletList(_) | Block::OrderedList(..)) {
                let plain = !matches!(b, Block::OrderedList(a, _) if has_list_attributes(a));
                out = out.chomp() + (if open && plain { blankline() } else { cr() }) + text.chomp();
                open = false;
            } else if matches!(b, Block::Plain(i) | Block::Para(i) if is_display_math(i.first())) {
                // Such formulas come with their own list continuation.
                out = out.chomp() + cr() + text;
                open = false;
            } else {
                out = out.chomp() + cr() + literal("+") + cr() + text;
                open = true;
            }
        }
        Ok(out)
    }

    fn definitions(&mut self, items: &[(Vec<Inline>, Vec<Vec<Block>>)], env: &mut Env) -> Result<Doc> {
        let mark = if self.terms % 2 == 1 { "::" } else { ";;" };
        let (in_item, bullets, numbers) = (self.in_item, self.bullets, self.numbers);
        self.in_item = true;
        (self.bullets, self.numbers) = (0, 0);
        let mut out = Doc::Empty;
        for (term, defs) in items {
            out += self.inlines(term, env)? + literal(mark) + cr();
            let mut text = Doc::Empty;
            for (i, d) in defs.iter().enumerate() {
                for (j, b) in d.iter().enumerate() {
                    if i + j > 0 {
                        text = text.chomp() + cr() + literal("+") + cr();
                    }
                    text += self.block(b, env)?;
                }
            }
            out += nest(2, text.chomp()) + cr();
        }
        (self.in_item, self.bullets, self.numbers) = (in_item, bullets, numbers);
        Ok(out)
    }

    fn table(&mut self, t: &Table, env: &mut Env) -> Result<Doc> {
        if self.table > 1 {
            return Ok(Doc::Empty);
        }
        let caption = if t.caption.1.is_empty() {
            Doc::Empty
        } else {
            literal(".") + self.inlines(&blocks_to_inlines(&t.caption.1, &[Inline::LineBreak]), env)? + cr()
        };
        self.table += 1;
        let outer = (self.in_item, self.bullets, self.numbers, self.terms);
        (self.in_item, self.bullets, self.numbers, self.terms) = (false, 0, 0, 0);
        let body = self.table_body(t, env);
        (self.in_item, self.bullets, self.numbers, self.terms) = outer;
        self.table -= 1;
        Ok(caption + body? + blankline())
    }

    fn table_body(&mut self, t: &Table, env: &mut Env) -> Result<Doc> {
        let widths: Vec<f64> =
            t.colspecs.iter().map(|c| if let ColWidth::ColWidth(w) = c.1 { w } else { 0.0 }).collect();
        let total: f64 = widths.iter().sum();
        let mut percents: Vec<i64> =
            widths.iter().map(|w| if total == 0.0 { 0 } else { (100.0 * (w / total)).floor() as i64 }).collect();
        if total > 0.0 {
            // What rounding leaves over goes to the first column.
            percents[0] += 100 - percents.iter().sum::<i64>();
        }
        let cols: Vec<String> = t
            .colspecs
            .iter()
            .zip(&percents)
            .map(|(c, p)| format!("{}{}", align_mark(c.0), if *p == 0 { String::new() } else { format!("{p}%") }))
            .collect();
        let mut attrs = String::from("[");
        if total > 0.0 {
            attrs.push_str(&format!("width=\"{}%\",", (100.0 * total).floor() as i64));
        }
        attrs.push_str(&format!("cols=\"{}\",", cols.join(",")));
        let mut options = Vec::new();
        let has_rows = |rows: &[Row]| rows.iter().flat_map(|r| &r.1).any(|c| !c.4.is_empty());
        if has_rows(&t.head.1) {
            options.push("header");
        }
        if has_rows(&t.foot.1) {
            options.push("footer");
        }
        if !options.is_empty() {
            attrs.push_str(&format!("options=\"{}\",", options.join(",")));
        }
        attrs.push(']');

        let bar = if self.table == 1 { "|" } else { "!" };
        let border = format!("{bar}===");
        let mut long = false;
        let n = t.colspecs.len();
        let mut section = |rows: &[Row], part| self.rows(rows, n, part, bar, &mut long, env);
        let (has_head, has_foot) = (has_rows(&t.head.1), has_rows(&t.foot.1));
        let mut lines = if has_head { section(&t.head.1, Part::Head)? } else { Vec::new() };
        for TableBody(_, _, head, rows) in t.bodies {
            lines.extend(section(head, Part::Body)?);
            lines.extend(section(rows, Part::Body)?);
        }
        if has_foot {
            lines.extend(section(&t.foot.1, Part::Foot)?);
        }
        // Rows between the header and the footer line are set apart if some row does not fit on a line.
        let last = if has_foot { lines.pop() } else { None };
        let first = if has_head && !lines.is_empty() { Some(lines.remove(0)) } else { None };
        let middle = if long && self.opts.wrap == WrapOption::Auto { vsep(lines) } else { vcat(lines) };
        let parts = [
            literal(&attrs),
            literal(&border),
            first.unwrap_or_default(),
            middle,
            last.unwrap_or_default(),
            literal(&border),
        ];
        Ok(vcat(parts))
    }

    /// Head and foot consist of a single row in AsciiDoc. A cell that spans
    /// from the first row of the head or into the last one of the foot is split there.
    fn rows(
        &mut self,
        rows: &[Row],
        columns: usize,
        part: Part,
        bar: &str,
        long: &mut bool,
        env: &mut Env,
    ) -> Result<Vec<Doc>> {
        struct Placed<'b> {
            column: usize,
            cols: i64,
            rows: usize,
            cell: Option<&'b Cell>,
        }
        let mut lines: Vec<Vec<Placed>> = Vec::with_capacity(rows.len());
        // The rows still covered by a cell from above, by column, and where that cell is.
        let mut covered = vec![(0usize, 0usize, 0usize); columns];
        for Row(_, cells) in rows {
            let mut line = Vec::with_capacity(cells.len());
            let mut column = 0;
            if cells.is_empty() {
                if covered.iter().any(|c| c.0 > 0) {
                    // A row without cells of its own is left out.
                    for i in 0..columns {
                        let (left, row, cell) = covered[i];
                        if left > 0 {
                            covered[i].0 -= 1;
                            if i == 0
                                || covered[i - 1].1 != row
                                || covered[i - 1].2 != cell
                                || lines[row][cell].column == i
                            {
                                lines[row][cell].rows -= 1;
                            }
                        }
                    }
                    continue;
                }
                line.extend((0..columns).map(|column| Placed { column, cols: 1, rows: 1, cell: None }));
            }
            for (n, c) in cells.iter().enumerate() {
                while column < columns && covered[column].0 > 0 {
                    covered[column].0 -= 1;
                    column += 1;
                }
                let (rows, cols) = (c.2.max(1) as usize, c.3.max(1));
                let end = columns.min(column + cols as usize);
                line.push(Placed { column, cols, rows, cell: Some(c) });
                if column < end {
                    covered[column..end].fill((rows - 1, lines.len(), n));
                }
                column = column.max(end);
            }
            for c in covered.iter_mut().skip(column) {
                c.0 = c.0.saturating_sub(1);
            }
            lines.push(line);
        }
        let last = lines.len().saturating_sub(1);
        if last > 0 && part != Part::Body {
            let from = if part == Part::Head { 0..1 } else { 0..last };
            let mut split = Vec::new();
            for (n, line) in lines[from].iter_mut().enumerate() {
                for c in line {
                    if part == Part::Head && c.rows > 1 {
                        split.push(Placed { rows: c.rows - 1, cell: None, ..*c });
                        c.rows = 1;
                    } else if part == Part::Foot && n + c.rows > last {
                        split.push(Placed { rows: 1, cell: None, ..*c });
                        c.rows -= 1;
                    }
                }
            }
            let line = &mut lines[if part == Part::Head { 1 } else { last }];
            line.extend(split);
            line.sort_by_key(|c| c.column);
        }
        let mut out = Vec::with_capacity(lines.len());
        for line in lines {
            let mut text = Doc::Empty;
            for (i, c) in line.iter().enumerate() {
                if i > 0 {
                    text += space();
                }
                let mut spec = match (c.cols, c.rows) {
                    (1, 1) => String::new(),
                    (c, 1) => format!("{c}+"),
                    (1, r) => format!(".{r}+"),
                    (c, r) => format!("{c}.{r}+"),
                };
                spec.push_str(c.cell.map_or("", |c| align_mark(c.1)));
                let blocks = c.cell.map_or(&[][..], |c| &c.4);
                text += match blocks {
                    [Block::Plain(i) | Block::Para(i)] => {
                        literal(&format!("{spec}{bar}")) + self.inlines(i, env)?.remove_final_newline()
                    }
                    // Tables cannot be nested deeper.
                    bs if bs.is_empty() || self.table > 1 => literal(&format!("{spec}{bar}")),
                    bs => literal(&format!("{spec}a{bar}")) + cr() + self.blocks(bs, env)?,
                };
            }
            *long |= text.offset() > self.opts.columns;
            out.push(text + cr());
        }
        Ok(out)
    }

    fn inlines(&mut self, inl: &[Inline], env: &mut Env) -> Result<Doc> {
        let mut out = Doc::Empty;
        let mut rest = inl;
        while let [i, tail @ ..] = rest {
            rest = tail;
            if let [next, tail @ ..] = tail {
                // The two sides of a boundary inside of a word are looked at together.
                if !separates(i, true) && (is_formatted(i) || is_formatted(next) && !separates(next, false)) {
                    let joined = !separates(next, false);
                    out += self.inline(i, joined, env)? + self.inline(next, joined, env)?;
                    rest = tail;
                    continue;
                }
            }
            out += self.inline(i, false, env)?;
        }
        Ok(out)
    }

    fn wrapped(&mut self, open: &str, x: &[Inline], close: &str, env: &mut Env) -> Result<Doc> {
        let (before, text, after) = split_space(self.inlines(x, env)?);
        Ok(before + literal(open) + text + literal(close) + after)
    }

    /// `joined`: next to something that makes single quotation marks fail.
    fn inline(&mut self, i: &Inline, joined: bool, env: &mut Env) -> Result<Doc> {
        let legacy = self.flavor == Flavor::Legacy;
        Ok(match i {
            Inline::Str(s) => {
                let s = escape(s, self.table > 0);
                literal(&if self.label { s.replace(',', "&#44;") } else { s })
            }
            Inline::Emph(x) => match &x[..] {
                [Inline::Strong(y)] => self.inline(&Inline::Strong(vec![Inline::Emph(y.clone())]), joined, env)?,
                _ => {
                    let mark = if joined { "__" } else { "_" };
                    self.wrapped(mark, x, mark, env)?
                }
            },
            Inline::Strong(x) => {
                let mark = if joined { "**" } else { "*" };
                self.wrapped(mark, x, mark, env)?
            }
            Inline::Underline(x) => self.wrapped("[.underline]#", x, "#", env)?,
            Inline::Strikeout(x) => self.wrapped("[line-through]#", x, "#", env)?,
            Inline::SmallCaps(x) => self.wrapped("[smallcaps]#", x, "#", env)?,
            Inline::Superscript(x) => self.wrapped("^", x, "^", env)?,
            Inline::Subscript(x) => self.wrapped("~", x, "~", env)?,
            Inline::Quoted(q, x) => {
                let (open, close) = match (q, legacy) {
                    (QuoteType::SingleQuote, true) => ("`", "'"),
                    (QuoteType::SingleQuote, false) => ("'`", "`'"),
                    (QuoteType::DoubleQuote, true) => ("``", "''"),
                    (QuoteType::DoubleQuote, false) => ("\"`", "`\""),
                };
                literal(open) + self.inlines(x, env)? + literal(close)
            }
            Inline::Cite(_, x) => self.inlines(x, env)?,
            Inline::Code(_, s) if legacy => literal(&format!("`{}`", s.replace('`', "\\'"))),
            Inline::Code(_, s) => literal(&format!("`{}`", escape(s, self.table > 0))),
            Inline::Space => space(),
            Inline::SoftBreak => soft_break_doc(self.opts),
            Inline::LineBreak => literal(" +") + cr(),
            Inline::Math(kind, s) => {
                self.math = true;
                match (kind, legacy) {
                    (MathType::InlineMath, true) => literal(&format!("latexmath:[${s}$]")),
                    (MathType::InlineMath, false) => literal(&format!("latexmath:[{s}]")),
                    (MathType::DisplayMath, _) => {
                        let s = if legacy { format!("\\[{s}\\]") } else { s.clone() };
                        let before = if self.in_item { cr() + literal("+") + cr() } else { blankline() };
                        before
                            + literal("[latexmath]")
                            + cr()
                            + literal("++++")
                            + cr()
                            + literal(&s)
                            + cr()
                            + literal("++++")
                            + cr()
                    }
                }
            }
            Inline::RawInline(f, s) if self.is_raw(f) => literal(s),
            Inline::RawInline(..) => Doc::Empty,
            Inline::Link(_, label, Target(src, _)) => {
                let text = stringify(label);
                let auto = matches!(&label[..], [Inline::Str(_)])
                    && match src.strip_prefix("mailto:") {
                        Some(address) => address == text,
                        None => *src == text,
                    };
                if auto && is_plain_target(src) && !src.contains("--") {
                    return Ok(literal(&text));
                }
                if auto && src.contains("--") {
                    return Ok(literal(&format!("link:++{text}++[]")));
                }
                let target = if src.contains("--") {
                    format!("link:++{src}++")
                } else if src.is_ascii() && has_macro(src) {
                    src.clone()
                } else {
                    format!("link:{src}")
                };
                let outer = std::mem::replace(&mut self.label, true);
                let label = self.inlines(label, env);
                self.label = outer;
                literal(&(target + "[")) + label? + literal("]")
            }
            Inline::Image(attr, alt, target) => literal("image:") + self.image(attr, alt, target, env)?,
            Inline::Note(bs) => match &bs[..] {
                [Block::Plain(i) | Block::Para(i)] => literal("footnote:[") + self.inlines(i, env)? + literal("]"),
                _ => literal("[multiblock footnote omitted]"),
            },
            Inline::Span(Attr(id, classes, _), x) => {
                if id.is_empty() && classes.is_empty() {
                    return self.inlines(x, env);
                }
                let mark = if joined { "##" } else { "#" };
                let mut attrs = Vec::new();
                if !id.is_empty() {
                    attrs.push(format!("#{id}"));
                }
                if !id.is_empty() || classes[..] != ["mark"] {
                    attrs.extend(classes.iter().map(|c| format!(".{c}")));
                }
                let attrs = if attrs.is_empty() { String::new() } else { format!("[{}]", attrs.join(" ")) };
                literal(&(attrs + mark)) + self.inlines(x, env)? + literal(mark)
            }
        })
    }

    /// `src[alt,title="…",width=…]`.
    fn image(&mut self, attr: &Attr, alt: &[Inline], Target(src, title): &Target, env: &mut Env) -> Result<Doc> {
        let alt = if stringify(alt).is_empty() {
            self.inlines(&[Inline::Str(without_extension(src).into())], env)?
        } else {
            self.inlines(alt, env)?
        };
        let mut params = String::new();
        if !title.is_empty() {
            params.push_str(&format!(",title=\"{title}\""));
        }
        for name in ["width", "height"] {
            match Dimension::from_attr(attr, name) {
                Some(Dimension::Percent(p)) => params.push_str(&format!(",scaledwidth={p:?}%")),
                Some(d) => params.push_str(&format!(",{name}={}", d.pixels(i64::from(self.opts.dpi)))),
                None => {}
            }
        }
        Ok(literal(&format!("{src}[")) + alt + literal(&params) + literal("]"))
    }
}

fn align_mark(a: Alignment) -> &'static str {
    match a {
        Alignment::AlignLeft => "<",
        Alignment::AlignCenter => "^",
        Alignment::AlignRight => ">",
        Alignment::AlignDefault => "",
    }
}

/// Whether constrained formatting works next to `i`, seen from after
/// (`before`: `i` precedes the formatted text) or from in front of it.
fn separates(i: &Inline, before: bool) -> bool {
    match i {
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => true,
        Inline::Str(s) => {
            let c = if before { s.chars().next_back() } else { s.chars().next() };
            c.is_some_and(|c| c.is_whitespace() || is_punctuation(c))
        }
        Inline::Link(..) | Inline::Image(..) => before,
        _ => false,
    }
}

fn is_punctuation(c: char) -> bool {
    use unicode_general_category::{get_general_category, GeneralCategory::*};
    matches!(
        get_general_category(c),
        ConnectorPunctuation
            | DashPunctuation
            | OpenPunctuation
            | ClosePunctuation
            | InitialPunctuation
            | FinalPunctuation
            | OtherPunctuation
    )
}

/// Whether a link target can stand without markup.
fn is_plain_target(src: &str) -> bool {
    panoxide_core::uri::escape_uri(src) == src
}

/// The path up to the last dot of the file name.
fn without_extension(src: &str) -> &str {
    let name = src.rfind('/').map_or(0, |i| i + 1);
    src[name..].rfind('.').map_or(src, |i| &src[..name + i])
}

/// Encloses special characters in `++`, which AsciiDoc passes through unchanged.
fn escape(s: &str, in_table: bool) -> String {
    let special = |c: char| "#*<>[\\]_`{|".contains(c) && !(in_table && c == '|');
    let mut out = String::with_capacity(s.len());
    let mut open = false;
    for c in s.chars() {
        if special(c) != open {
            out.push_str("++");
            open = !open;
        }
        match c {
            '+' => out.push_str("{plus}"),
            '|' if in_table => out.push_str("{vbar}"),
            c => out.push(c),
        }
    }
    if open {
        out.push_str("++");
    }
    out
}

/// Whether a paragraph would be read as block attributes or the item of an ordered list.
fn is_ambiguous(s: &str) -> bool {
    s.starts_with('[') && s.ends_with(']') || starts_with_marker(s)
}

fn starts_with_marker(s: &str) -> bool {
    let s = s.trim_start();
    let Some(end) = s.find([' ', '\n']) else { return false };
    let (word, rest) = s.split_at(end);
    let (number, period) = if let Some(n) = word.strip_prefix('(') {
        let Some(n) = n.strip_suffix(')') else { return false };
        (n, false)
    } else if let Some(n) = word.strip_suffix('.') {
        (n, true)
    } else if let Some(n) = word.strip_suffix(')') {
        (n, false)
    } else {
        return false;
    };
    // A capital letter with a period may be an initial.
    if period && number.len() == 1 && number.starts_with(|c: char| c.is_ascii_uppercase()) && !rest.starts_with("  ") {
        return false;
    }
    !number.is_empty()
        && (number.bytes().all(|b| b.is_ascii_digit())
            || number.len() == 1 && number.bytes().all(|b| b.is_ascii_alphabetic())
            || is_roman(number)
            || number.strip_prefix('@').is_some_and(|l| l.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')))
}

fn is_roman(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    if s != lower && s != s.to_ascii_uppercase() {
        return false;
    }
    let mut rest = lower.trim_start_matches('m');
    for [one, five, ten] in [["c", "d", "m"], ["x", "l", "c"], ["i", "v", "x"]] {
        let (nine, four) = (format!("{one}{ten}"), format!("{one}{five}"));
        if let Some(r) = rest.strip_prefix(&nine[..]).or_else(|| rest.strip_prefix(&four[..])) {
            rest = r;
            continue;
        }
        rest = rest.strip_prefix(five).unwrap_or(rest);
        for _ in 0..4 {
            rest = rest.strip_prefix(one).unwrap_or(rest);
        }
    }
    rest.is_empty()
}

/// Whether AsciiDoc recognizes a link by its scheme.
fn has_macro(src: &str) -> bool {
    ["http:", "https:", "ftp:", "irc:", "mailto:"].iter().any(|s| src.starts_with(s)) && is_absolute_uri(src)
}

fn is_display_math(i: Option<&Inline>) -> bool {
    matches!(i, Some(Inline::Math(MathType::DisplayMath, _)))
}

/// Whether a line with attributes comes before the list.
fn has_list_attributes(ListAttributes(start, style, _): &ListAttributes) -> bool {
    *start != 1 || !matches!(style, ListNumberStyle::DefaultStyle | ListNumberStyle::Example)
}

fn is_formatted(i: &Inline) -> bool {
    !matches!(i, Inline::Str(_) | Inline::Space | Inline::SoftBreak | Inline::LineBreak)
}
