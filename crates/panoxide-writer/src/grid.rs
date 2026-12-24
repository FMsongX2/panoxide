//! Grid tables, as written by the markdown, plain, rst and other writers.

use panoxide_core::ast::{Alignment, Block, ColSpec, ColWidth, Row, Table, TableBody};
use panoxide_core::{Result, WrapOption, WriterOptions};
use panoxide_layout::{cr, real_length, Doc};

/// A cell placed on the grid.
struct Placed {
    row: usize,
    col: usize,
    width: usize,
    doc: Doc,
}

/// Rows of the grid; every position names the cell covering it.
struct Grid {
    columns: usize,
    cells: Vec<Placed>,
    rows: Vec<Vec<usize>>,
}

/// Lays out a table with spans and widths as a grid table. `render` turns the
/// contents of a cell into a document; it is called once per cell, for the
/// header first, then the footer, then the bodies. With `show_alignment`, the
/// line below the header (the top line of tables without one) carries the
/// colons marking the column alignments.
///
/// Returns an empty document for tables without rows or columns.
pub fn grid_table(
    opts: &WriterOptions,
    table: &Table,
    show_alignment: bool,
    render: &mut dyn FnMut(&[Block]) -> Result<Doc>,
) -> Result<Doc> {
    let columns = table.colspecs.len();
    let mut grid = Grid { columns, cells: Vec::new(), rows: Vec::new() };
    grid.place(&table.head.1, render)?;
    let head_end = grid.rows.len();
    let mut foot = Grid { columns, cells: Vec::new(), rows: Vec::new() };
    foot.place(&table.foot.1, render)?;
    for TableBody(_, _, head, body) in table.bodies {
        grid.place(head, render)?;
        grid.place(body, render)?;
    }
    let body_end = grid.rows.len();
    grid.append(foot);
    if columns == 0 || grid.rows.is_empty() {
        return Ok(Doc::Empty);
    }

    let widths = grid.column_widths(opts, table);
    let marks = grid.marks(if show_alignment { table.colspecs } else { &[] });
    let count = grid.rows.len();
    let has_foot = body_end < count;
    let mut out = Out { lines: Doc::Empty };
    // Lines of the cells that start in the current row.
    let mut contents: Vec<Vec<String>> = Vec::new();
    let mut next_cell = 0;
    for r in 0..=count {
        let fill = if (r == head_end && r > 0) || (has_foot && (r == body_end || r == count)) { '=' } else { '-' };
        let aligned = if head_end > 0 { r == head_end } else { r == 0 && body_end > 0 };
        out.line(grid.border(r, fill, &widths, aligned.then_some(&marks)));
        if r == count {
            break;
        }
        let first = next_cell;
        contents.clear();
        while let Some(c) = grid.cells.get(next_cell).filter(|c| c.row == r) {
            let w = span_width(&widths[c.col..c.col + c.width]);
            contents.push(lines(&c.doc, w));
            next_cell += 1;
        }
        let height = contents.iter().map(Vec::len).max().unwrap_or(0).max(1);
        for k in 0..height {
            let mut line = String::from("|");
            let mut col = 0;
            while col < columns {
                let id = grid.rows[r][col];
                let c = &grid.cells[id];
                let w = span_width(&widths[col..col + c.width]);
                let text = if c.row == r { contents[id - first].get(k).map_or("", String::as_str) } else { "" };
                line.push(' ');
                line.push_str(text);
                line.extend(std::iter::repeat_n(' ', w.saturating_sub(real_length(text)) + 1));
                line.push('|');
                col += c.width;
            }
            out.line(line);
        }
    }
    Ok(out.lines)
}

struct Out {
    lines: Doc,
}

impl Out {
    fn line(&mut self, s: String) {
        if !self.lines.is_empty() {
            self.lines += cr();
        }
        self.lines += Doc::from(s);
    }
}

/// Text width of a cell covering columns of the given text widths.
fn span_width(widths: &[usize]) -> usize {
    widths.iter().sum::<usize>() + 3 * (widths.len() - 1)
}

fn lines(doc: &Doc, width: usize) -> Vec<String> {
    let s = doc.render(Some(width.max(1)));
    let s = s.strip_suffix('\n').unwrap_or(&s);
    let mut lines: Vec<String> = s.split('\n').map(str::to_string).collect();
    if lines.last().is_some_and(|l| real_length(l) == 0) {
        lines.pop();
    }
    lines
}

/// Share of a width `n` that each of `k` spanned columns has to provide.
fn share(n: usize, k: usize) -> usize {
    n / k + n % k
}

impl Grid {
    /// Places the rows of one table section. Row spans end with the section,
    /// and missing cells are empty.
    fn place(&mut self, rows: &[Row], render: &mut dyn FnMut(&[Block]) -> Result<Doc>) -> Result<()> {
        let n = self.columns;
        // Cell covering each column and number of rows it still extends over.
        let mut open = vec![(0usize, 0i64); n];
        for Row(_, cells) in rows {
            let row = self.rows.len();
            let mut cells = cells.iter();
            let mut line = Vec::with_capacity(n);
            while line.len() < n {
                let col = line.len();
                let (id, left) = open[col];
                if left > 0 {
                    open[col].1 -= 1;
                    line.push(id);
                    continue;
                }
                let cell = cells.next();
                let (rowspan, colspan) = cell.map_or((1, 1), |c| (c.2.max(1), c.3.max(1)));
                let free = open[col..].iter().take_while(|o| o.1 == 0).count();
                let width = free.min(usize::try_from(colspan).unwrap_or(1));
                let doc = cell.map_or(Ok(Doc::Empty), |c| render(&c.4))?;
                let id = self.cells.len();
                self.cells.push(Placed { row, col, width, doc });
                for o in &mut open[col..col + width] {
                    *o = (id, rowspan - 1);
                    line.push(id);
                }
            }
            self.rows.push(line);
        }
        Ok(())
    }

    /// Adds the rows of another grid below.
    fn append(&mut self, other: Grid) {
        let (cells, rows) = (self.cells.len(), self.rows.len());
        self.cells.extend(other.cells.into_iter().map(|c| Placed { row: c.row + rows, ..c }));
        self.rows.extend(other.rows.into_iter().map(|r| r.into_iter().map(|id| id + cells).collect()));
    }

    /// Text widths of the columns. Relative widths are taken from the page
    /// width; the remaining columns share what is left evenly, except that
    /// narrow ones take no more than they need. No column gets narrower than
    /// its contents allow.
    fn column_widths(&self, opts: &WriterOptions, table: &Table) -> Vec<usize> {
        let n = self.columns;
        let unwrapped = opts.wrap == WrapOption::None;
        let (mut fixed, mut natural, mut minimal) = (vec![0; n], vec![1; n], vec![usize::from(unwrapped); n]);
        for c in &self.cells {
            let cols = c.col..c.col + c.width;
            let relative: f64 = table.colspecs[cols.clone()]
                .iter()
                .map(|s| if let ColWidth::ColWidth(w) = s.1 { w } else { 0.0 })
                .sum();
            let set =
                |v: &mut [usize], w: usize| v[cols.clone()].iter_mut().for_each(|x| *x = share(w, c.width).max(*x));
            // Borders and padding count as part of the relative width.
            set(&mut fixed, ((relative * opts.columns as f64).floor() as usize).saturating_sub(3));
            let full = c.doc.offset();
            set(&mut natural, full);
            set(&mut minimal, if unwrapped { full } else { c.doc.min_offset() });
        }
        let mut free = opts.columns.saturating_sub(3 * n + 1);
        let mut flexible = Vec::new();
        for i in 0..n {
            if fixed[i] > 0 {
                fixed[i] = fixed[i].max(minimal[i]);
                free = free.saturating_sub(fixed[i]);
            } else {
                flexible.push(i);
            }
        }
        flexible.sort_by_key(|&i| natural[i]);
        let mut limit = None;
        for (k, &i) in flexible.iter().enumerate() {
            let share = limit.unwrap_or(free / (flexible.len() - k));
            if natural[i] <= share {
                free -= natural[i];
            } else {
                limit = Some(share);
            }
            fixed[i] = natural[i].min(share).max(minimal[i]);
        }
        fixed
    }

    /// For every column, whether its left and right end carry a colon.
    fn marks(&self, colspecs: &[ColSpec]) -> Vec<(bool, bool)> {
        let mut marks = vec![(false, false); self.columns];
        for c in &self.cells {
            let (left, right) = match colspecs.get(c.col).map(|s| s.0) {
                Some(Alignment::AlignLeft) => (true, false),
                Some(Alignment::AlignRight) => (false, true),
                Some(Alignment::AlignCenter) => (true, true),
                Some(Alignment::AlignDefault) | None => (false, false),
            };
            marks[c.col].0 |= left;
            marks[c.col + c.width - 1].1 |= right;
        }
        marks
    }

    /// Whether row `r` has a cell border left of column `col`.
    fn separates(&self, r: usize, col: usize) -> bool {
        col == 0 || col == self.columns || self.rows[r][col - 1] != self.rows[r][col]
    }

    /// The horizontal line above row `r`. The line with alignment marks shows
    /// the borders of all columns that are separate anywhere in the table.
    fn border(&self, r: usize, fill: char, widths: &[usize], marks: Option<&Vec<(bool, bool)>>) -> String {
        let count = self.rows.len();
        // A cell extending over the line interrupts it.
        let open = |col: usize| r > 0 && r < count && self.rows[r - 1][col] == self.rows[r][col];
        let mut s = String::new();
        for col in 0..=self.columns {
            let left = col > 0 && !open(col - 1);
            let right = col < self.columns && !open(col);
            let vertical = match marks {
                Some(_) => (0..count).any(|r| self.separates(r, col)),
                None => (r > 0 && self.separates(r - 1, col)) || (r < count && self.separates(r, col)),
            };
            s.push(match (left || right, vertical) {
                (true, true) => '+',
                (true, false) if left != right => '+',
                (true, false) => fill,
                (false, true) => '|',
                (false, false) => ' ',
            });
            if col == self.columns {
                break;
            }
            let c = if right { fill } else { ' ' };
            let (start, end) = marks.map_or((false, false), |m| m[col]);
            s.push(if start { ':' } else { c });
            s.extend(std::iter::repeat_n(c, widths[col]));
            s.push(if end { ':' } else { c });
        }
        s
    }
}
