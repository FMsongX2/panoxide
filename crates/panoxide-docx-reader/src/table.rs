//! Tables: which rows form the head, and cells merged across rows.

use crate::dom::{Elem, Ns};
use crate::model::*;
use crate::parse::{unwrapped, Parser};
use crate::styles::on_off;
use panoxide_core::ast::Alignment;
use panoxide_core::Result;

/// More columns than Word allows in a table.
const MAX_COLUMNS: i64 = 64;

struct Row {
    header: bool,
    cells: Vec<Cell>,
}

struct Cell {
    /// The cell continues the one above it.
    merged: bool,
    col_span: i64,
    body: Vec<Body>,
}

impl Parser<'_> {
    pub fn table(&mut self, e: &Elem) -> Result<Option<TableSource>> {
        let props = e.child(Ns::W, "tblPr");
        let val = |n| props.and_then(|p| p.child(Ns::W, n)).and_then(|c| c.val());
        let grid: Vec<Option<i64>> = e
            .child(Ns::W, "tblGrid")
            .into_iter()
            .flat_map(|g| g.children().filter(|c| c.is(Ns::W, "gridCol")))
            .map(|c| c.attr(Ns::W, "w")?.parse().ok())
            .collect();
        let mut rows = Vec::new();
        for tr in unwrapped(e).into_iter().filter(|c| c.is(Ns::W, "tr")) {
            rows.push(self.row(tr)?);
        }
        let Some(first) = rows.first_mut() else { return Ok(None) };
        first.header |= props.and_then(|p| p.child(Ns::W, "tblLook")).is_some_and(has_first_row);
        let first_columns = match first.cells.first() {
            Some(c) => (cell_align(&c.body), usize::try_from(c.col_span).unwrap_or(usize::MAX)),
            None => (Alignment::AlignDefault, 0),
        };
        let columns = match grid.iter().flatten().count() {
            _ if first.cells.is_empty() => 0,
            0 => row_spans(&rows),
            n => n,
        };
        let (head, body) = split_head(rows);
        Ok(Some(TableSource {
            style: val("tblStyle").map(String::from),
            title: [val("tblCaption"), val("tblDescription")].into_iter().flatten().collect(),
            grid,
            columns,
            first_columns,
            head: merge_cells(head),
            body: merge_cells(body),
        }))
    }

    fn row(&mut self, tr: &Elem) -> Result<Row> {
        let trpr = tr.child(Ns::W, "trPr");
        let prop = |name| trpr.and_then(|p| p.child(Ns::W, name));
        let skipped = prop("gridBefore").and_then(|g| g.val()?.parse().ok()).unwrap_or(0).clamp(0, MAX_COLUMNS);
        let mut cells: Vec<Cell> =
            (0..skipped).map(|_| Cell { merged: false, col_span: 1, body: Vec::new() }).collect();
        for tc in unwrapped(tr).into_iter().filter(|c| c.is(Ns::W, "tc")) {
            let tcpr = tc.child(Ns::W, "tcPr");
            let prop = |name| tcpr.and_then(|p| p.child(Ns::W, name));
            cells.push(Cell {
                merged: prop("vMerge").is_some_and(|v| v.val() != Some("restart")),
                col_span: prop("gridSpan").and_then(|g| g.val()?.parse().ok()).unwrap_or(1).max(1),
                body: self.nested(tc)?,
            });
        }
        Ok(Row { header: prop("tblHeader").and_then(on_off) == Some(true), cells })
    }
}

/// Whether the table's style formats the first row specially.
fn has_first_row(look: &Elem) -> bool {
    match look.attr(Ns::W, "firstRow") {
        Some(v) => matches!(v, "1" | "true" | "on"),
        None => look.val().and_then(|v| u32::from_str_radix(v, 16).ok()).is_some_and(|v| v & 0x20 != 0),
    }
}

/// The head consists of the rows up to the first one marked as a header, all
/// other marked rows, and rows merged with one of these.
fn split_head(rows: Vec<Row>) -> (Vec<Row>, Vec<Row>) {
    let first = rows.iter().position(|r| r.header).unwrap_or(0);
    let (mut head, mut body) = (Vec::new(), Vec::new());
    let mut in_head = false;
    for (i, row) in rows.into_iter().enumerate() {
        in_head = row.header || i < first || in_head && row.cells.iter().any(|c| c.merged);
        if in_head { &mut head } else { &mut body }.push(row);
    }
    (head, body)
}

/// Sum of the row spans of the first row. Pandoc takes this for the number of
/// columns of a table without a grid.
fn row_spans(rows: &[Row]) -> usize {
    let mut above: Vec<i64> = Vec::new();
    let mut total = 0;
    for (n, row) in rows.iter().enumerate() {
        let mut current = Vec::new();
        let mut col: i64 = 0;
        for c in &row.cells {
            let end = col.saturating_add(c.col_span);
            if n == 0 && !c.merged {
                current.push(col);
            } else if c.merged {
                current.extend(above.iter().filter(|start| (col..end).contains(start)));
            }
            col = end;
        }
        if current.is_empty() {
            break;
        }
        total += current.len();
        above = current;
    }
    total
}

/// Extends cells over the merged cells below them, which are dropped.
fn merge_cells(rows: Vec<Row>) -> Vec<Vec<CellSource>> {
    let mut out: Vec<Vec<CellSource>> = Vec::with_capacity(rows.len());
    // For each cell of the previous row: its first column, and the row and
    // position of the cell that it belongs to.
    let mut above: Vec<(i64, usize, usize)> = Vec::new();
    for (n, row) in rows.into_iter().enumerate() {
        let mut cells = Vec::with_capacity(row.cells.len());
        let mut current = Vec::with_capacity(row.cells.len());
        let mut col: i64 = 0;
        for c in row.cells {
            let end = col.saturating_add(c.col_span);
            if c.merged {
                for &(start, r, i) in above.iter().filter(|(start, ..)| (col..end).contains(start)) {
                    out[r][i].row_span += 1;
                    current.push((start, r, i));
                }
            } else {
                current.push((col, n, cells.len()));
                cells.push(CellSource { row_span: 1, col_span: c.col_span, body: c.body });
            }
            col = end;
        }
        out.push(cells);
        above = current;
    }
    out
}
