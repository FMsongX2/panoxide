//! Org tables and grid tables.

use super::block::{Attributes, Context, Parsed};
use super::source::{indent, is_blank, Source};
use super::Reader;
use panoxide_core::ast::*;
use panoxide_core::{builder, gridtable};

impl Reader<'_> {
    /// The table at line `i`; nothing if tables are not exported.
    pub(super) fn table(
        &mut self,
        src: &Source,
        i: usize,
        end: usize,
        a: &Attributes,
    ) -> (Option<Block>, usize) {
        let mut alignments = Vec::new();
        let mut head = Vec::new();
        let mut ruled = false;
        let mut rows = Vec::new();
        let mut next = i;
        while next < end {
            let Some(line) = src.lines[next].trim().strip_prefix('|') else {
                break;
            };
            next += 1;
            if line.starts_with('-') {
                // Only a single row before the first rule is a header.
                if !ruled && rows.len() == 1 {
                    head = std::mem::take(&mut rows);
                }
                ruled |= !rows.is_empty() || !head.is_empty();
            } else if let Some(specs) = alignment_row(line) {
                alignments = specs;
            } else {
                let (row, after) = self.table_row(src, next - 1, end);
                rows.push(row);
                next = after;
            }
        }
        if !self.settings.tables {
            return (None, next);
        }
        let columns = head
            .iter()
            .chain(&rows)
            .map(|r| r.1.len())
            .next()
            .unwrap_or(0);
        alignments.resize(columns, (Alignment::AlignDefault, None));
        let widths = alignments.iter().any(|a| a.1.is_some());
        let total: usize = alignments.iter().map(|a| a.1.unwrap_or(1)).sum();
        let spec = |(alignment, width): (Alignment, Option<usize>)| {
            let width = match width {
                Some(n) if widths => ColWidth::ColWidth(n as f64 / total as f64),
                _ => ColWidth::ColWidthDefault,
            };
            ColSpec(alignment, width)
        };
        let caption = a.caption();
        let table = builder::table(
            Attr(a.id(), vec![], a.html.clone()),
            Caption(None, caption),
            alignments.into_iter().map(spec).collect(),
            TableHead(Attr::empty(), head),
            vec![TableBody(Attr::empty(), 0, vec![], rows)],
            TableFoot(Attr::empty(), vec![]),
        );
        (Some(table), next)
    }

    /// The row in line `i` and the index of the line after it.
    fn table_row(&mut self, src: &Source, i: usize, end: usize) -> (Row, usize) {
        let plain = |content: Vec<Inline>| {
            if content.is_empty() {
                vec![]
            } else {
                vec![Block::Plain(content)]
            }
        };
        let from = src.offset(i) + indent(src.lines[i]) + 1;
        let (cells, reached) = self.table_cells(&src.text[..src.offset(end)], from);
        let cells = cells
            .into_iter()
            .map(|c| builder::simple_cell(plain(c)))
            .collect();
        (Row(Attr::empty(), cells), src.line_at(reached, i) + 1)
    }

    pub(super) fn grid_table(
        &mut self,
        src: &Source,
        i: usize,
        end: usize,
        a: &Attributes,
    ) -> Parsed {
        let lines: Vec<&str> = src.lines[i..end]
            .iter()
            .take_while(|l| !is_blank(l))
            .copied()
            .collect();
        let (table, n) = gridtable::parse(&lines)?;
        let specs = table.col_specs(self.columns);
        let (head_rows, foot_start) = (table.head_rows, table.foot_start);
        let mut simple = true;
        let mut rows: Vec<Row> = Vec::new();
        for row in table.rows {
            let mut cells = Vec::new();
            for c in row {
                let blocks = self.blocks_of(&cell_text(&c.lines), Context::Normal);
                simple &= matches!(blocks.as_slice(), [] | [Block::Para(_) | Block::Plain(_)]);
                let (rows, columns) = (c.row_span as i64, c.col_span as i64);
                cells.push(Cell(
                    Attr::empty(),
                    Alignment::AlignDefault,
                    rows,
                    columns,
                    blocks,
                ));
            }
            rows.push(Row(Attr::empty(), cells));
        }
        if simple {
            for block in rows
                .iter_mut()
                .flat_map(|r| &mut r.1)
                .flat_map(|c| &mut c.4)
            {
                if let Block::Para(content) = block {
                    *block = Block::Plain(std::mem::take(content));
                }
            }
        }
        if !self.settings.tables {
            return Some((Vec::new(), i + n));
        }
        let foot = rows.split_off(foot_start.min(rows.len()));
        let body = rows.split_off(head_rows.min(rows.len()));
        let caption = a.caption();
        let table = builder::table(
            Attr(a.id(), vec![], a.html.clone()),
            Caption(None, caption),
            specs,
            TableHead(Attr::empty(), rows),
            vec![TableBody(Attr::empty(), 0, vec![], body)],
            TableFoot(Attr::empty(), foot),
        );
        Some((vec![table], i + n))
    }
}

/// The text of a cell without the space before each line.
fn cell_text(lines: &[&str]) -> String {
    let mut out = String::new();
    let spaced = lines
        .iter()
        .all(|l| l.trim_end().is_empty() || l.starts_with(' '));
    for line in lines {
        out.push_str(line[usize::from(spaced).min(line.len())..].trim_end());
        out.push('\n');
    }
    out
}

/// Alignments and widths from a row such as `| <l> | <r10> |`.
fn alignment_row(line: &str) -> Option<Vec<(Alignment, Option<usize>)>> {
    let line = line.trim_end();
    let cells = line.strip_suffix('|').unwrap_or(line).split('|');
    cells
        .map(|cell| {
            let spec = cell.trim().strip_prefix('<')?.strip_suffix('>')?;
            let (alignment, width) = match spec.as_bytes().first() {
                Some(b'l') => (Alignment::AlignLeft, &spec[1..]),
                Some(b'r') => (Alignment::AlignRight, &spec[1..]),
                Some(b'c') => (Alignment::AlignCenter, &spec[1..]),
                _ => (Alignment::AlignDefault, spec),
            };
            match width {
                "" => Some((alignment, None)),
                w if w.bytes().all(|b| b.is_ascii_digit()) => {
                    Some((alignment, Some(w.parse().ok()?)))
                }
                _ => None,
            }
        })
        .collect()
}
