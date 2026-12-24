//! Tables.

use crate::attributes::breakable_attributes;
use crate::inlines::has_line_break;
use crate::writer::{Variant, Writer};
use panoxide_core::ast::{Alignment, Block, Inline, Table};
use panoxide_core::ext::*;
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::{Result, WrapOption};
use panoxide_layout::{blankline, cblock, cr, hcat, lblock, literal, nest, rblock, space, vcat, vsep, Doc};
use panoxide_writer::{grid_table, SimpleTable};

impl Writer<'_> {
    pub fn table(&mut self, block: &Block) -> Result<Doc> {
        let Some(t) = block.as_table() else { return Ok(Doc::Empty) };
        let plain_syntax = matches!(self.variant, Variant::Plain | Variant::Markdown);
        let s = SimpleTable::new(&t);
        let flat = !has_spans(&t) && t.foot.1.is_empty();
        let cells = || s.header.iter().chain(s.rows.iter().flatten());
        let one_line =
            cells().all(|c| matches!(c.as_slice(), [] | [Block::Plain(_) | Block::Para(_)]) && !cell_breaks(c));
        let plain_cells = cells().all(|c| matches!(c.as_slice(), [] | [Block::Plain(_)]));
        let widths = s.widths.iter().any(|&w| w > 0.0);
        let pipes = self.has(PIPE_TABLES) || self.variant == Variant::Markua;

        // Notes in the caption are numbered first.
        let caption = blocks_to_inlines(&t.caption.1, &[Inline::LineBreak]);
        let caption = self.inlines(&caption)?;
        let mut indented = true;
        let doc = if plain_syntax && self.has(SIMPLE_TABLES) && flat && one_line && !widths {
            self.simple_table(&s, false)?
        } else if pipes && flat && one_line && !widths {
            indented = false;
            self.pipe_table(&s)?
        } else if plain_syntax && self.has(MULTILINE_TABLES) && flat && plain_cells && !s.rows.is_empty() {
            self.simple_table(&s, true)?
        } else if plain_syntax
            && self.has(GRID_TABLES)
            && (has_spans(&t) || !t.foot.1.is_empty() || 8 * s.alignments.len() <= self.opts.columns)
        {
            indented = false;
            let opts = self.opts;
            let doc = grid_table(opts, &t, true, &mut |bs| self.table_cell(bs))?;
            doc + cr()
        } else if pipes && one_line && (!has_spans(&t) || !self.raw_html()) {
            indented = false;
            self.pipe_table(&s)?
        } else if self.raw_html() {
            return self.html_block(vec![block.clone()]);
        } else {
            literal("[TABLE]") + cr()
        };
        Ok(doc + blankline() + self.table_caption(&t, caption, indented) + blankline())
    }

    fn table_caption(&self, t: &Table, mut contents: Doc, indented: bool) -> Doc {
        if contents.is_empty() {
            return contents;
        }
        if !t.attr.is_empty() {
            contents += space() + breakable_attributes(&self.opts.identifier_prefix, t.attr);
        }
        match (self.has(TABLE_CAPTIONS), indented) {
            (true, true) => nest(2, literal(": ") + contents),
            (true, false) => literal(": ") + contents,
            _ => contents,
        }
    }

    fn table_cell(&mut self, bs: &[Block]) -> Result<Doc> {
        self.blocks(bs)
    }

    fn row(&mut self, cells: &[Vec<Block>]) -> Result<Vec<Doc>> {
        cells.iter().map(|c| self.table_cell(c)).collect()
    }

    fn rows(&mut self, s: &SimpleTable) -> Result<(Vec<Doc>, Vec<Vec<Doc>>)> {
        Ok((self.row(&s.header)?, s.rows.iter().map(|r| self.row(r)).collect::<Result<_>>()?))
    }

    /// A simple or multiline table.
    fn simple_table(&mut self, s: &SimpleTable, multiline: bool) -> Result<Doc> {
        let (header, rows) = self.rows(s)?;
        if header.is_empty() {
            return Ok(Doc::Empty);
        }
        let has_header = s.has_header();
        let reflow = multiline && self.opts.wrap == WrapOption::Auto && s.widths.iter().any(|&w| w > 0.0);
        let mut widths = vec![0; header.len()];
        for row in rows.iter().chain([&header]) {
            for (w, d) in widths.iter_mut().zip(row) {
                let n = if reflow { d.min_offset() } else { d.offset() };
                *w = (n + 2).max(*w);
            }
        }
        if multiline {
            for (w, relative) in widths.iter_mut().zip(&s.widths) {
                *w = ((relative * (self.opts.columns.max(1) - 1) as f64).floor() as usize).max(*w);
            }
        }
        let line = |row: Vec<Doc>| {
            hcat(row.into_iter().enumerate().flat_map(|(i, d)| {
                let cell = match s.alignments[i] {
                    Alignment::AlignRight => rblock(widths[i], d),
                    Alignment::AlignCenter => cblock(widths[i], d),
                    _ => lblock(widths[i], d),
                };
                let separator = if i > 0 { lblock(1, literal(" ")) } else { Doc::Empty };
                [separator, cell]
            }))
        };
        let border = widths.iter().map(|&w| "-".repeat(w)).collect::<Vec<_>>().join(" ");
        let full = "-".repeat(border.len());
        let count = rows.len();
        let body: Vec<Doc> = rows.into_iter().map(line).collect();
        let body = if multiline { vsep(body) } else { vcat(body) };
        let mut out = if has_header {
            (if multiline { literal(&full) } else { Doc::Empty }) + cr() + line(header) + cr() + literal(&border)
        } else {
            literal(&border)
        };
        out += cr() + body;
        if multiline {
            // A blank line after a single row tells the table from a simple one.
            out += if count == 1 { blankline() } else { cr() };
            out += literal(if has_header { &full } else { &border });
        } else if !has_header {
            out += cr() + literal(&border);
        }
        Ok(nest(2, out) + cr())
    }

    fn pipe_table(&mut self, s: &SimpleTable) -> Result<Doc> {
        let (header, rows) = self.rows(s)?;
        let texts = |row: Vec<Doc>| row.into_iter().map(cell_text).collect::<Vec<_>>();
        let header = texts(header);
        let rows: Vec<Vec<String>> = rows.into_iter().map(texts).collect();
        let mut widths = vec![3; header.len()];
        for row in rows.iter().chain([&header]) {
            for (w, text) in widths.iter_mut().zip(row) {
                *w = text.split('\n').map(panoxide_layout::real_length).max().unwrap_or(0).max(*w);
            }
        }
        let total = widths.iter().sum::<usize>();
        let padded = total <= self.opts.columns;
        // Readers take relative widths from the separator line if a row is too long.
        let relative = total + widths.len() + 1 > self.opts.columns
            && self.variant == Variant::Markdown
            && s.widths.iter().any(|&w| w > 0.0);
        let line = |row: &[String]| {
            let mut out = String::from("|");
            let mut column = 1;
            for (i, cell) in row.iter().enumerate() {
                let width = if padded { widths[i] + 2 } else { 0 };
                let cell = if padded { cell } else { cell.trim_end_matches(' ') };
                // The spaces around the text belong to its first and last line.
                for (k, text) in format!(" {cell} ").split('\n').enumerate() {
                    if k > 0 {
                        out.push('\n');
                        out.extend(std::iter::repeat_n(' ', if padded { column } else { 0 }));
                    }
                    let n = width.saturating_sub(panoxide_layout::real_length(text));
                    let left = match s.alignments[i] {
                        Alignment::AlignRight => n,
                        Alignment::AlignCenter => n / 2,
                        _ => 0,
                    };
                    out.extend(std::iter::repeat_n(' ', left));
                    out.push_str(text);
                    out.extend(std::iter::repeat_n(' ', n - left));
                }
                out.push('|');
                column += width + 1;
            }
            if row.is_empty() {
                out.push('|');
            }
            literal(&out)
        };
        let mut separator = String::from("|");
        for (i, (w, alignment)) in widths.iter().zip(&s.alignments).enumerate() {
            let n = if relative {
                (s.widths[i] * self.opts.columns.saturating_sub(widths.len() + 1) as f64).floor() as usize
            } else if padded {
                *w
            } else {
                2
            };
            let (left, right) = match alignment {
                Alignment::AlignLeft => (":", "-"),
                Alignment::AlignRight => ("-", ":"),
                Alignment::AlignCenter => (":", ":"),
                Alignment::AlignDefault => ("-", "-"),
            };
            separator.push_str(left);
            separator.extend(std::iter::repeat_n('-', n));
            separator.push_str(right);
            separator.push('|');
        }
        if widths.is_empty() {
            separator.push('|');
        }
        let mut out = line(&header) + cr() + literal(&separator) + cr();
        for row in &rows {
            out += line(row) + cr();
        }
        Ok(out)
    }
}

/// The text of a cell, with spaces at its start and end but without newlines there.
fn cell_text(doc: Doc) -> String {
    let mut parts = match doc {
        Doc::Concat(parts) => parts,
        doc => vec![doc],
    };
    while matches!(parts.last(), Some(Doc::NewLine | Doc::CarriageReturn | Doc::BlankLines(_))) {
        parts.pop();
    }
    // Rendering drops spaces at the edges of lines.
    let mut text = (literal("|") + hcat(parts) + "|").render(None).split_off(1);
    text.pop();
    text
}

fn has_spans(t: &Table) -> bool {
    let bodies = t.bodies.iter().flat_map(|b| b.2.iter().chain(&b.3));
    t.head.1.iter().chain(bodies).chain(&t.foot.1).flat_map(|r| &r.1).any(|c| c.2 > 1 || c.3 > 1)
}

fn cell_breaks(cell: &[Block]) -> bool {
    matches!(cell, [Block::Plain(v) | Block::Para(v)] if has_line_break(v))
}
