//! Writer for text with ANSI escape codes, for display in a terminal.

use super::roff::{token_style, tokenize};
use panoxide_core::ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, MathType, Pandoc, QuoteType, Row, Table, Target,
};
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::{Env, Highlighting, Output, Result, WrapOption, WriterOptions};
use panoxide_highlight::{first_line_number, Style, TokenStyle};
use panoxide_layout::{
    bg, blankline, bold, cblock, cr, fg, hsep, italic, lblock, link, literal, nest, prefixed, rblock, strikeout,
    underlined, vcat, vfill, vsep, Color, Doc,
};
use panoxide_template::{Context, Val};
use panoxide_writer::{list_markers, make_sections, math_warning, place_rows, SectionOptions};
use std::cell::RefCell;
use std::fmt::Write;

/// Writes `ansi`.
pub fn write_ansi(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let style = match &opts.highlighting {
        Highlighting::Style(name) => panoxide_highlight::style(name).ok(),
        _ => None,
    };
    let mut w = Ansi {
        opts,
        style,
        warnings: Vec::new(),
        notes: Vec::new(),
        in_figure: false,
        in_table: false,
        columns: opts.columns,
    };
    let mut ctx = Context::new();
    if opts.standalone() {
        let cell = RefCell::new(&mut w);
        ctx = panoxide_template::meta_context(&doc.meta, &mut |b| Ok(cell.borrow_mut().blocks(b)), &mut |i| {
            Ok(cell.borrow_mut().inlines(i))
        })?;
        if let Some(title) = w.title_block(&ctx) {
            ctx.define("titleblock", title);
        }
    }
    let body = if opts.number_sections {
        let sections = SectionOptions { number_sections: true, ..Default::default() };
        w.blocks(&make_sections(&sections, doc.blocks.clone()))
    } else {
        w.blocks(&doc.blocks)
    };
    let notes = w.footnotes();
    let body = if notes.is_empty() { body } else { body + blankline() + w.centered(rule()) + blankline() + notes };
    env.warnings.append(&mut w.warnings);
    let width = (opts.wrap == WrapOption::Auto).then_some(opts.columns);
    let mut text = panoxide_template::apply(opts, env, body, ctx)?.render_ansi(width);
    if !opts.standalone() {
        text.push('\n');
    }
    Ok(Output::Text(text))
}

struct Ansi<'a> {
    opts: &'a WriterOptions,
    style: Option<Style>,
    warnings: Vec<String>,
    notes: Vec<Vec<Block>>,
    in_figure: bool,
    in_table: bool,
    /// Width that quotes and lists leave for definition lists.
    columns: usize,
}

fn rule() -> Doc {
    literal(&"─".repeat(20))
}

impl Ansi<'_> {
    /// Centers `d` between the margins, if there are any.
    fn centered(&self, d: Doc) -> Doc {
        if self.opts.wrap == WrapOption::Auto {
            cblock(self.opts.columns, d)
        } else {
            d
        }
    }

    fn title_block(&self, ctx: &Context) -> Option<Doc> {
        let simple = |v: Option<&Val>| if let Some(Val::Simple(d)) = v { d.clone() } else { Doc::Empty };
        let authors = match ctx.get("author") {
            Some(Val::List(l)) if l.iter().all(|a| matches!(a, Val::Simple(_))) => {
                vcat(l.iter().map(|a| simple(Some(a))))
            }
            a => simple(a),
        };
        let title = vcat([bold(simple(ctx.get("title"))), simple(ctx.get("subtitle"))]);
        let block = vsep([title, authors, italic(simple(ctx.get("date")))]);
        (!block.is_empty()).then(|| self.centered(block + blankline() + rule()))
    }

    /// Notes within notes get a number but are not printed.
    fn footnotes(&mut self) -> Doc {
        let notes = std::mem::take(&mut self.notes);
        let markers: Vec<String> = (1..=notes.len()).map(|n| format!("{n}.")).collect();
        nest(2, numbered(&markers, notes.iter().map(|n| self.blocks(n)).collect()))
    }

    fn blocks(&mut self, blocks: &[Block]) -> Doc {
        vsep(blocks.iter().map(|b| self.block(b)))
    }

    fn block(&mut self, block: &Block) -> Doc {
        match block {
            Block::Plain(x) | Block::Para(x) => self.inlines(x),
            Block::LineBlock(lines) => {
                let mut out = Doc::Empty;
                for (i, l) in lines.iter().enumerate() {
                    if i > 0 {
                        out += Doc::NewLine;
                    }
                    out += self.inlines(l);
                }
                out
            }
            Block::Div(_, x) => self.blocks(x),
            Block::Figure(_, Caption(_, caption), x) => {
                let old = std::mem::replace(&mut self.in_figure, true);
                let body = self.blocks(x);
                self.in_figure = old;
                let caption = self.caption(caption);
                vsep([body, caption])
            }
            Block::RawBlock(..) => Doc::Empty,
            Block::HorizontalRule => blankline() + rule() + blankline(),
            Block::Header(level, attr, x) => {
                let text = self.inlines(x);
                let format = |d: Doc| match level {
                    1 => bold(uppercase(d)),
                    2 => bold(d),
                    _ => italic(d),
                };
                let text = format(text);
                let heading = match attr.2.iter().find(|(k, _)| k == "number") {
                    Some((_, n)) if text.is_empty() => format(literal(n)),
                    Some((_, n)) => format(literal(n)) + " " + nest(n.len() + 1, text),
                    None => text,
                };
                heading + blankline()
            }
            Block::CodeBlock(attr, s) => {
                let style = self.style.as_ref().filter(|_| !self.in_table);
                let highlighted = style.and_then(|style| highlight(style, attr, s));
                let code = highlighted.unwrap_or_else(|| fg(Color::Red, literal(s)));
                nest(if self.in_table { 0 } else { 4 }, code)
            }
            Block::BlockQuote(x) => {
                let body = prefixed("│ ", self.narrower(2, |w| w.blocks(x)));
                if body.is_empty() {
                    body
                } else {
                    end_block(cr() + body)
                }
            }
            Block::BulletList(items) => {
                self.narrower(2, |w| vsep(items.iter().map(|it| literal("• ") + nest(2, w.blocks(it)))))
            }
            Block::OrderedList(attrs, items) => {
                let markers: Vec<String> = list_markers(attrs).take(items.len()).collect();
                let width = markers.iter().map(String::len).max().unwrap_or(0);
                let items = self.narrower(width, |w| items.iter().map(|it| w.blocks(it)).collect());
                let list = numbered(&markers, items);
                end_block(list)
            }
            Block::DefinitionList(items) => self.definitions(items),
            Block::Table(_, Caption(_, caption), ..) => {
                let caption = self.caption(caption);
                let table = self.table(&block.as_table().unwrap());
                vsep([table, caption])
            }
        }
    }

    fn narrower<T>(&mut self, by: usize, f: impl FnOnce(&mut Self) -> T) -> T {
        let old = self.columns;
        self.columns = old.saturating_sub(by);
        let result = f(self);
        self.columns = old;
        result
    }

    fn caption(&mut self, caption: &[Block]) -> Doc {
        nest(2, self.inlines(&blocks_to_inlines(caption, &[Inline::LineBreak])))
    }

    /// Terms are aligned right in a column, unless they need too much space.
    fn definitions(&mut self, items: &[(Vec<Inline>, Vec<Vec<Block>>)]) -> Doc {
        let terms: Vec<Doc> = items.iter().map(|(term, _)| bold(self.inlines(term))).collect();
        let width = terms.iter().map(Doc::offset).max().unwrap_or(0);
        let narrow = width * 10 <= self.columns * 3;
        let bodies: Vec<Doc> = self.narrower(if narrow { width } else { 4 }, |w| {
            items.iter().map(|(_, definitions)| vsep(definitions.iter().map(|d| w.blocks(d)))).collect()
        });
        let items =
            terms.into_iter().zip(bodies).map(|(term, body)| match (term.is_empty(), body.is_empty(), narrow) {
                (true, true, _) => Doc::Empty,
                (true, false, true) => nest(width + 1, body),
                (_, true, true) => rblock(width, term),
                (_, false, true) => rblock(width, term) + " " + nest(width + 1, body),
                (_, _, false) => vcat([term, nest(4, body)]),
            });
        end_block(vsep(items))
    }

    fn table(&mut self, table: &Table) -> Doc {
        let widths = self.column_widths(table.colspecs);
        let line = hsep(widths.iter().map(|w| literal(&"─".repeat(*w))));
        let old = std::mem::replace(&mut self.in_table, true);
        let head = self.rows(&table.head.1, &widths);
        let body = table.bodies.iter().map(|b| vcat([self.rows(&b.2, &widths), self.rows(&b.3, &widths)]));
        let body = vcat(body.collect::<Vec<_>>());
        let foot = self.rows(&table.foot.1, &widths);
        self.in_table = old;
        vcat([head, line.clone(), body, line, foot])
    }

    /// Columns without a width share the space the others leave.
    fn column_widths(&self, columns: &[ColSpec]) -> Vec<usize> {
        let space = (self.opts.columns + 1).saturating_sub(columns.len());
        let specified = |c: &ColSpec| match c.1 {
            ColWidth::ColWidth(w) => Some((w * space as f64).max(0.0) as usize),
            ColWidth::ColWidthDefault => None,
        };
        let total: usize = columns.iter().filter_map(specified).sum();
        let others = columns.iter().filter(|c| specified(c).is_none()).count();
        let default = space.saturating_sub(total) / others.max(1);
        columns.iter().map(|c| specified(c).unwrap_or(default)).collect()
    }

    fn rows(&mut self, rows: &[Row], widths: &[usize]) -> Doc {
        let mut lines = Vec::with_capacity(rows.len());
        for row in place_rows(rows, widths.len(), 0) {
            let mut line = Doc::Empty;
            let mut column = 0;
            for placed in row {
                // Covered columns matter only if a cell follows.
                let Some(Cell(_, align, _, _, body)) = placed.cell else { break };
                if column > 0 {
                    line += vfill(" ");
                }
                while column < placed.column {
                    line += lblock(widths[column], Doc::Empty) + vfill(" ");
                    column += 1;
                }
                column += placed.col_span;
                let width = widths[placed.column..column].iter().sum::<usize>() + (placed.col_span - 1);
                let body = self.blocks(body);
                line += match align {
                    Alignment::AlignRight => rblock(width, body),
                    Alignment::AlignCenter => cblock(width, body),
                    Alignment::AlignLeft | Alignment::AlignDefault => lblock(width, body),
                };
            }
            lines.push(line);
        }
        vcat(lines)
    }

    fn inlines(&mut self, inlines: &[Inline]) -> Doc {
        inlines.iter().map(|i| self.inline(i)).collect()
    }

    fn inline(&mut self, inline: &Inline) -> Doc {
        match inline {
            Inline::Str(s) => literal(s),
            Inline::Emph(x) => italic(self.inlines(x)),
            Inline::Underline(x) => underlined(self.inlines(x)),
            Inline::Strong(x) => bold(self.inlines(x)),
            Inline::Strikeout(x) => strikeout(self.inlines(x)),
            Inline::Superscript(x) => self.script(x, superscript),
            Inline::Subscript(x) => self.script(x, subscript),
            Inline::SmallCaps(x) | Inline::Cite(_, x) | Inline::Span(_, x) => self.inlines(x),
            Inline::Quoted(QuoteType::SingleQuote, x) => literal("‘") + self.inlines(x) + "’",
            Inline::Quoted(QuoteType::DoubleQuote, x) => literal("“") + self.inlines(x) + "”",
            Inline::Code(_, s) => {
                let words = hsep(s.split_whitespace().map(literal));
                fg(Color::Red, bg(Color::White, literal(" ") + words + " "))
            }
            Inline::Space | Inline::SoftBreak => Doc::BreakingSpace,
            Inline::LineBreak => cr(),
            Inline::RawInline(..) => Doc::Empty,
            Inline::Math(kind, tex) => match panoxide_math::tex_to_inlines(*kind, tex) {
                Ok(x) => self.inlines(&x),
                Err(e) => {
                    self.warnings.push(math_warning(tex, &e));
                    let delimiter = if *kind == MathType::DisplayMath { "$$" } else { "$" };
                    literal(delimiter) + tex.as_str() + delimiter
                }
            },
            Inline::Link(_, x, Target(url, _)) => {
                let text = self.inlines(x);
                if text.is_empty() {
                    text
                } else {
                    link(url, fg(Color::Cyan, underlined(text)))
                }
            }
            Inline::Image(..) if self.in_figure => literal("[image]"),
            Inline::Image(_, alt, _) => literal("[image: ") + self.inlines(alt) + "]",
            Inline::Note(x) => {
                self.notes.push(x.clone());
                literal(&self.notes.len().to_string().chars().filter_map(superscript).collect::<String>())
            }
        }
    }

    /// Uses the Unicode characters if there is one for all of the text.
    fn script(&mut self, x: &[Inline], convert: fn(char) -> Option<char>) -> Doc {
        match self.converted(x, convert) {
            Some(d) => d,
            None => literal("(") + self.inlines(x) + ")",
        }
    }

    fn converted(&mut self, x: &[Inline], convert: fn(char) -> Option<char>) -> Option<Doc> {
        x.iter()
            .map(|i| match i {
                Inline::Str(s) => Some(literal(&s.chars().map(convert).collect::<Option<String>>()?)),
                Inline::Span(_, x) => self.converted(x, convert),
                Inline::Space | Inline::SoftBreak | Inline::LineBreak => Some(self.inline(i)),
                _ => None,
            })
            .sum()
    }
}

fn superscript(c: char) -> Option<char> {
    Some(match c {
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '0'..='9' => char::from_u32(0x2070 + (c as u32 - '0' as u32))?,
        '+' => '⁺',
        '-' | '−' => '⁻',
        '=' => '⁼',
        '(' => '⁽',
        ')' => '⁾',
        c if c.is_whitespace() => c,
        _ => return None,
    })
}

fn subscript(c: char) -> Option<char> {
    Some(match c {
        '0'..='9' => char::from_u32(0x2080 + (c as u32 - '0' as u32))?,
        '+' => '₊',
        '-' | '−' => '₋',
        '=' => '₌',
        '(' => '₍',
        ')' => '₎',
        c if c.is_whitespace() => c,
        _ => return None,
    })
}

fn end_block(d: Doc) -> Doc {
    if d.is_empty() {
        d
    } else {
        d + blankline()
    }
}

/// List items with their markers aligned right.
fn numbered(markers: &[String], items: Vec<Doc>) -> Doc {
    let width = markers.iter().map(String::len).max().unwrap_or(0);
    vsep(markers.iter().zip(items).map(|(m, item)| {
        let marker = literal(&format!("{m:>width$}"));
        if item.is_empty() {
            marker
        } else {
            marker + " " + nest(width + 1, item)
        }
    }))
}

fn uppercase(d: Doc) -> Doc {
    let inner = |d: Box<Doc>| Box::new(uppercase(*d));
    match d {
        Doc::Text(_, s) => literal(&s.to_uppercase()),
        Doc::Styled(s, d) => Doc::Styled(s, inner(d)),
        Doc::Linked(l, d) => Doc::Linked(l, inner(d)),
        Doc::Concat(v) => v.into_iter().map(uppercase).sum(),
        d => d,
    }
}

/// Highlighted code with its escape codes as part of the text.
fn highlight(style: &Style, attr: &Attr, code: &str) -> Option<Doc> {
    let lines = tokenize(attr, code)?;
    let base = escape(&TokenStyle {
        color: style.default_color.clone(),
        background: style.background.clone(),
        ..Default::default()
    });
    let number_style = escape(&TokenStyle {
        color: style.line_number_color.clone().or(style.default_color.clone()),
        background: style.line_number_background.clone().or(style.background.clone()),
        ..Default::default()
    });
    let first = first_line_number(attr);
    let mut out = format!("\x1b[0m{base}");
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if let Some(first) = first {
            let _ = write!(out, "{number_style}{}{base}\t", first + i as i64);
        }
        for (kind, text) in line {
            let mut t = token_style(style, *kind).cloned().unwrap_or_default();
            t.color = t.color.or_else(|| style.default_color.clone());
            t.background = t.background.or_else(|| style.background.clone());
            let _ = write!(out, "{}{text}{base}", escape(&t));
        }
    }
    Some(literal(&(out + "\x1b[0m")))
}

/// Escape code that selects the closest terminal colors.
fn escape(t: &TokenStyle) -> String {
    let mut codes = Vec::new();
    codes.extend(t.color.as_deref().and_then(|c| closest_color(c, 30)));
    codes.extend(t.background.as_deref().and_then(|c| closest_color(c, 40)));
    let reset = if codes.is_empty() { "\x1b[0m" } else { "" };
    codes.push(if t.bold { 1 } else { 22 });
    codes.push(if t.italic { 3 } else { 23 });
    codes.push(if t.underline { 4 } else { 24 });
    let codes: Vec<String> = codes.iter().map(u8::to_string).collect();
    format!("{reset}\x1b[{}m", codes.join(";"))
}

/// The nearest of the 16 standard colors, as a code relative to `base`.
fn closest_color(color: &str, base: u8) -> Option<u8> {
    let rgb = u32::from_str_radix(color.trim_start_matches('#'), 16).ok()?;
    let channels = [rgb >> 16 & 255, rgb >> 8 & 255, rgb & 255];
    (0..16u8)
        .min_by_key(|&i| {
            let level = |bit: u8| match (i, i >> bit & 1) {
                (7, _) => 192,
                (8, _) => 128,
                (0..=6, 1) => 128,
                (_, 1) => 255,
                _ => 0,
            };
            channels.iter().enumerate().map(|(bit, &c)| c.abs_diff(level(bit as u8))).sum::<u32>()
        })
        .map(|i| if i < 8 { base + i } else { base + 60 + i - 8 })
}
