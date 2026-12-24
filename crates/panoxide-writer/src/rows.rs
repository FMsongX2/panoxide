//! Table rows with every cell at its column.

use panoxide_core::ast::{Cell, Row};

/// A cell or, where the row is too short, a gap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedCell<'a> {
    pub cell: Option<&'a Cell>,
    /// First column, counted from 0.
    pub column: usize,
    /// Spans, limited to the free columns and the rows of the section.
    pub row_span: usize,
    pub col_span: usize,
    /// Part of the row head.
    pub is_head: bool,
}

/// Places the cells of a table section (head, body part or foot) on its
/// `columns`; the first `head_columns` form the row head, which cells do not
/// span out of. Columns covered from above are skipped, superfluous cells
/// dropped and missing ones filled with gaps.
pub fn place_rows(rows: &[Row], columns: usize, head_columns: usize) -> Vec<Vec<PlacedCell<'_>>> {
    let head_columns = head_columns.min(columns);
    // Number of further rows each column is still covered by a cell above.
    let mut covered = vec![0usize; columns];
    let mut out = Vec::with_capacity(rows.len());
    for (i, Row(_, cells)) in rows.iter().enumerate() {
        let mut cells = cells.iter();
        let mut line = Vec::with_capacity(cells.len());
        let mut column = 0;
        while column < columns {
            if covered[column] > 0 {
                covered[column] -= 1;
                column += 1;
                continue;
            }
            let is_head = column < head_columns;
            let end = if is_head { head_columns } else { columns };
            let cell = cells.next();
            let span = |n: i64| n.max(1) as usize;
            let (row_span, wanted) = cell.map_or((1, 1), |c| (span(c.2), span(c.3)));
            let row_span = row_span.min(rows.len() - i);
            let free = covered[column..end].iter().take_while(|&&n| n == 0).count();
            let col_span = wanted.min(free);
            covered[column..column + col_span].fill(row_span - 1);
            line.push(PlacedCell { cell, column, row_span, col_span, is_head });
            column += col_span;
        }
        out.push(line);
    }
    out
}
