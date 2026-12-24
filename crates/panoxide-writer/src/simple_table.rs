//! Tables reduced to one header row and plain rows, for formats without spans.

use crate::rows::{place_rows, PlacedCell};
use panoxide_core::ast::{Alignment, Block, ColWidth, Row, Table, TableBody};

#[derive(Debug, Clone, PartialEq)]
pub struct SimpleTable {
    pub alignments: Vec<Alignment>,
    /// Relative column widths; 0 when unspecified.
    pub widths: Vec<f64>,
    /// Contents of the first header row; all empty when there is no header.
    pub header: Vec<Vec<Block>>,
    pub rows: Vec<Vec<Vec<Block>>>,
}

impl SimpleTable {
    /// Flattens a table: further header rows, all bodies and the footer become
    /// ordinary rows, and cells covered by a span become empty.
    pub fn new(t: &Table) -> SimpleTable {
        let n = t.colspecs.len();
        let mut rows = expand(&t.head.1, n, 0);
        let header = if rows.is_empty() { vec![Vec::new(); n] } else { rows.remove(0) };
        for TableBody(_, head_columns, head, body) in t.bodies {
            rows.extend(expand(head, n, 0));
            rows.extend(expand(body, n, (*head_columns).max(0) as usize));
        }
        rows.extend(expand(&t.foot.1, n, 0));
        SimpleTable {
            alignments: t.colspecs.iter().map(|c| c.0).collect(),
            widths: t.colspecs.iter().map(|c| if let ColWidth::ColWidth(w) = c.1 { w } else { 0.0 }).collect(),
            header,
            rows,
        }
    }

    pub fn has_header(&self) -> bool {
        self.header.iter().any(|c| !c.is_empty())
    }
}

/// Contents of the cells of a table section on an `n` column grid.
fn expand(rows: &[Row], n: usize, head_columns: usize) -> Vec<Vec<Vec<Block>>> {
    let place = |cells: Vec<PlacedCell>| {
        let mut line = vec![Vec::new(); n];
        for c in cells {
            if let Some(cell) = c.cell {
                line[c.column] = cell.4.clone();
            }
        }
        line
    };
    place_rows(rows, n, head_columns).into_iter().map(place).collect()
}
