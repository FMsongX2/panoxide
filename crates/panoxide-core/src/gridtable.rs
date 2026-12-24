// Ported from gridtables 0.1.1.1, modules Text.GridTable, .Parse, .Trace, .ArrayTable.
// Copyright © 2022-2023 Posit Software, PBC. License: MIT, see licenses/gridtables.txt.
//! Grid tables as found in reStructuredText, Markdown, Org and other formats:
//!
//! ```text
//! +-----+-----+
//! | a   | b   |
//! +=====+=====+
//! | c         |
//! +-----+-----+
//! ```

use panoxide_ast::{Alignment, ColSpec, ColWidth};
use panoxide_layout::{char_width, real_length};
use std::collections::{BTreeMap, BTreeSet};

/// A cell with its raw content lines, borders removed.
#[derive(Debug, Clone, PartialEq)]
pub struct GridCell<'a> {
    pub row_span: usize,
    pub col_span: usize,
    pub lines: Vec<&'a str>,
}

/// A parsed grid table. Rows contain only the cells that start in them.
#[derive(Debug, Clone, PartialEq)]
pub struct GridTable<'a> {
    /// Alignment and width in characters (between the borders) of each column.
    pub columns: Vec<(Alignment, usize)>,
    pub rows: Vec<Vec<GridCell<'a>>>,
    /// Number of leading rows that belong to the table head.
    pub head_rows: usize,
    /// Index of the first foot row (`rows.len()` without a foot).
    pub foot_start: usize,
}

impl GridTable<'_> {
    /// Column specs with widths relative to a line of `columns` characters.
    pub fn col_specs(&self, columns: usize) -> Vec<ColSpec> {
        let n = self.columns.len();
        let total: usize = self.columns.iter().map(|c| c.1 + 1).sum();
        let norm = columns.max((total + n).saturating_sub(2)).max(1) as f64;
        self.columns.iter().map(|&(a, w)| ColSpec(a, ColWidth::ColWidth((w + 1) as f64 / norm))).collect()
    }
}

/// Parses a grid table at the start of `lines`, which must not be indented.
/// Returns the table and the number of lines it occupies.
pub fn parse<'a>(lines: &[&'a str]) -> Option<(GridTable<'a>, usize)> {
    let first = lines.first()?.trim_end_matches([' ', '\t']);
    if !is_top_border(first) {
        return None;
    }
    let rest = lines[1..].iter().take_while(|l| l.starts_with(['+', '|'])).count();
    if rest == 0 {
        return None;
    }
    let mut table_lines = Vec::with_capacity(rest + 1);
    table_lines.push(first);
    table_lines.extend(lines[1..=rest].iter().map(|l| l.trim_end()));
    Some((Grid::new(table_lines).trace()?, rest + 1))
}

/// `+---+:--:+`: at least one segment of dashes with optional alignment colons.
fn is_top_border(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('+').and_then(|l| l.strip_suffix('+')) else { return false };
    rest.split('+').all(|part| {
        let part = part.strip_prefix(':').unwrap_or(part);
        let part = part.strip_suffix(':').unwrap_or(part);
        !part.is_empty() && part.bytes().all(|b| b == b'-')
    })
}

/// One half-width position of the character grid. Zero-width characters
/// belong to the position of the character that follows them.
#[derive(Clone, Copy)]
struct Pos {
    ch: char,
    start: u32,
    end: u32,
}

/// Marks positions past the end of a line.
const MISSING: char = '\u{0}';
/// Marks the second half of a wide character and characters preceded by zero-width ones.
const PAD: char = '\u{1}';

struct Grid<'a> {
    lines: Vec<&'a str>,
    cells: Vec<Pos>,
    cols: usize,
}

struct Segment {
    start: usize,
    end: usize,
    align: Alignment,
}

struct Traced {
    bottom: usize,
    right: usize,
}

#[derive(Default)]
struct Seps {
    rows: BTreeSet<usize>,
    cols: BTreeSet<usize>,
}

// Row and column indices are zero-based.
impl<'a> Grid<'a> {
    fn new(lines: Vec<&'a str>) -> Self {
        let cols = lines.iter().map(|l| real_length(l)).max().unwrap_or(0);
        let mut cells = Vec::with_capacity(cols * lines.len());
        for (i, line) in lines.iter().enumerate() {
            let row_end = (i + 1) * cols;
            let mut pending = None;
            for (at, c) in line.char_indices() {
                if cells.len() == row_end {
                    break;
                }
                let end = (at + c.len_utf8()) as u32;
                let width = char_width(c);
                if width == 0 {
                    pending.get_or_insert(at as u32);
                    continue;
                }
                let preceded = pending.take();
                let ch = if preceded.is_some() { PAD } else { c };
                cells.push(Pos { ch, start: preceded.unwrap_or(at as u32), end });
                if width == 2 && cells.len() < row_end {
                    cells.push(Pos { ch: PAD, start: end, end });
                }
            }
            let end = line.len() as u32;
            cells.resize(row_end, Pos { ch: MISSING, start: end, end });
        }
        Grid { lines, cells, cols }
    }

    fn at(&self, row: usize, col: usize) -> char {
        self.cells[row * self.cols + col].ch
    }

    /// Segments of a separator line drawn with `c`, or `None` for other lines.
    fn segments(&self, c: char, row: usize) -> Option<Vec<Segment>> {
        if self.at(row, 0) != '+' {
            return None;
        }
        let mut out = Vec::new();
        let mut start = 1;
        while start + 1 < self.cols {
            let (mut end, mut right_mark) = (start + 1, false);
            loop {
                match self.at(row, end) {
                    '+' => break,
                    ':' if end + 1 < self.cols && self.at(row, end + 1) == '+' => {
                        end += 1;
                        right_mark = true;
                        break;
                    }
                    x if x == c && end + 1 < self.cols => end += 1,
                    _ => return None,
                }
            }
            let align = match (self.at(row, start) == ':', right_mark) {
                (false, false) => Alignment::AlignDefault,
                (true, false) => Alignment::AlignLeft,
                (false, true) => Alignment::AlignRight,
                (true, true) => Alignment::AlignCenter,
            };
            out.push(Segment { start, end, align });
            start = end + 1;
        }
        Some(out)
    }

    fn trace(mut self) -> Option<GridTable<'a>> {
        let top_segments = self.segments('-', 0);
        let part_seps: Vec<(usize, Vec<Segment>)> =
            (0..self.lines.len()).filter_map(|r| Some((r, self.segments('=', r)?))).collect();
        // From here on every separator line looks like a plain one.
        for row in std::iter::once(0).chain(part_seps.iter().map(|p| p.0)) {
            for pos in &mut self.cells[row * self.cols..(row + 1) * self.cols] {
                if matches!(pos.ch, '=' | ':') {
                    pos.ch = '-';
                }
            }
        }

        let mut seps = Seps { rows: BTreeSet::from([0]), cols: BTreeSet::from([0]) };
        let mut corners = BTreeSet::from([(0, 0)]);
        let mut cells = BTreeMap::new();
        while let Some((top, left)) = corners.pop_first() {
            if let Some((cell, found)) = self.scan_right(top, left) {
                seps.rows.extend(found.rows);
                seps.cols.extend(found.cols);
                corners.insert((top, cell.right));
                corners.insert((cell.bottom, left));
                cells.insert((top, left), cell);
            }
        }
        if cells.is_empty() {
            return None;
        }
        Some(self.assemble(cells, &seps, &part_seps, top_segments))
    }

    fn assemble(
        &self,
        cells: BTreeMap<(usize, usize), Traced>,
        seps: &Seps,
        part_seps: &[(usize, Vec<Segment>)],
        top_segments: Option<Vec<Segment>>,
    ) -> GridTable<'a> {
        let index = |set: &BTreeSet<usize>| -> BTreeMap<usize, usize> {
            set.iter().enumerate().map(|(i, &x)| (x, i)).collect()
        };
        let (row_index, col_index) = (index(&seps.rows), index(&seps.cols));
        let (n_rows, n_cols) = (row_index.len() - 1, col_index.len() - 1);

        let segments = match part_seps.first() {
            Some((_, s)) => s.as_slice(),
            None => top_segments.as_deref().unwrap_or(&[]),
        };
        let columns = seps
            .cols
            .iter()
            .zip(seps.cols.iter().skip(1))
            .map(|(&l, &r)| {
                let seg = segments.iter().find(|s| s.start <= l + 1 && r <= s.end);
                (seg.map_or(Alignment::AlignDefault, |s| s.align), r - l - 1)
            })
            .collect();

        // Positions covered by no traced cell become empty cells.
        let mut covered = vec![false; n_rows * n_cols];
        let mut placed: Vec<Option<GridCell<'a>>> = (0..n_rows * n_cols).map(|_| None).collect();
        for ((top, left), cell) in cells {
            let (r, c) = (row_index[&top], col_index[&left]);
            let (r2, c2) = (row_index[&cell.bottom], col_index[&cell.right]);
            for i in r..r2 {
                for at in i * n_cols + c..i * n_cols + c2 {
                    covered[at] = true;
                    placed[at] = None;
                }
            }
            placed[r * n_cols + c] = Some(GridCell {
                row_span: r2 - r,
                col_span: c2 - c,
                lines: (top + 1..cell.bottom).map(|row| self.slice(row, left + 1, cell.right)).collect(),
            });
        }
        let mut rows = Vec::with_capacity(n_rows);
        let mut slots = placed.into_iter().zip(covered);
        for _ in 0..n_rows {
            rows.push(
                slots
                    .by_ref()
                    .take(n_cols)
                    .filter_map(|(cell, covered)| {
                        let empty = GridCell { row_span: 1, col_span: 1, lines: Vec::new() };
                        cell.or_else(|| (!covered).then_some(empty))
                    })
                    .collect(),
            );
        }

        let head_rows = part_seps.first().and_then(|p| row_index.get(&p.0)).copied().unwrap_or(0);
        let foot_start = match part_seps {
            [.., foot, last] if Some(&last.0) == seps.rows.last() => row_index.get(&foot.0).copied(),
            _ => None,
        };
        GridTable { columns, rows, head_rows, foot_start: foot_start.unwrap_or(n_rows) }
    }

    /// Text of the columns `from..to` of a line.
    fn slice(&self, row: usize, from: usize, to: usize) -> &'a str {
        if from >= to {
            return "";
        }
        let line = &self.cells[row * self.cols..(row + 1) * self.cols];
        &self.lines[row][line[from].start as usize..line[to - 1].end as usize]
    }

    /// Follows the top border to the next `+`, then the other borders clockwise.
    fn scan_right(&self, top: usize, left: usize) -> Option<(Traced, Seps)> {
        let mut cols = BTreeSet::new();
        for j in left + 1..self.cols {
            match self.at(top, j) {
                '-' => {}
                '+' => {
                    cols.insert(j);
                    if let Some((cell, mut seps)) = self.scan_down(top, left, j) {
                        seps.cols.append(&mut cols);
                        return Some((cell, seps));
                    }
                    if j + 1 < self.cols && self.at(top, j + 1) == MISSING {
                        return self.scan_uneven(top, left);
                    }
                }
                _ => return None,
            }
        }
        None
    }

    fn scan_down(&self, top: usize, left: usize, right: usize) -> Option<(Traced, Seps)> {
        let mut rows = BTreeSet::new();
        for i in top + 1..self.lines.len() {
            match self.at(i, right) {
                '+' => {
                    rows.insert(i);
                    if let Some(mut seps) = self.scan_left_and_up(top, left, i, right) {
                        seps.rows.append(&mut rows);
                        return Some((Traced { bottom: i, right }, seps));
                    }
                }
                '|' => {}
                // Only the last column may lack its border.
                _ if right + 1 == self.cols => {}
                _ => return None,
            }
        }
        None
    }

    fn scan_left_and_up(&self, top: usize, left: usize, bottom: usize, right: usize) -> Option<Seps> {
        if self.at(bottom, left) != '+' {
            return None;
        }
        let mut seps = Seps::default();
        for j in left + 1..right {
            match self.at(bottom, j) {
                '+' => drop(seps.cols.insert(j)),
                '-' => {}
                _ => return None,
            }
        }
        for i in top + 1..bottom {
            match self.at(i, left) {
                '+' => drop(seps.rows.insert(i)),
                '|' => {}
                _ => return None,
            }
        }
        Some(seps)
    }

    /// Traces the last cell of a row whose right border is misaligned.
    fn scan_uneven(&self, top: usize, left: usize) -> Option<(Traced, Seps)> {
        let right = self.cols - 1;
        let bottom = (top + 1..self.lines.len()).find(|&i| {
            self.at(i, left) == '+'
                && (left + 1..self.cols).all(|j| matches!(self.at(i, j), '+' | '-' | MISSING))
        })?;
        let seps = Seps { rows: BTreeSet::from([bottom]), cols: BTreeSet::from([right]) };
        Some((Traced { bottom, right }, seps))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(t: &GridTable) -> Vec<Vec<(usize, usize, String)>> {
        let text = |c: &GridCell| c.lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join("/");
        t.rows.iter().map(|r| r.iter().map(|c| (c.row_span, c.col_span, text(c))).collect()).collect()
    }

    #[test]
    fn spans_head_and_alignment() {
        let src = [
            "+---+---+  ",
            "| a | 中|",
            "+:==+==:+",
            "| b     |",
            "+---+---+",
            "| c | d |",
            "|   +---+",
            "|   | e |",
            "+---+---+",
            "after",
        ];
        let (t, n) = parse(&src).unwrap();
        assert_eq!(n, 9);
        assert_eq!(t.head_rows, 1);
        assert_eq!(t.foot_start, 4);
        assert_eq!(t.columns, [(Alignment::AlignLeft, 3), (Alignment::AlignRight, 3)]);
        let cell = |r, c, s: &str| (r, c, s.to_string());
        assert_eq!(
            shape(&t),
            [
                vec![cell(1, 1, "a"), cell(1, 1, "中")],
                vec![cell(1, 2, "b")],
                vec![cell(2, 1, "c//"), cell(1, 1, "d")],
                vec![cell(1, 1, "e")],
            ]
        );
    }

    #[test]
    fn foot_and_uneven_right_border() {
        let (t, _) = parse(&["+---+", "| a |", "+===+", "| f |", "+===+"]).unwrap();
        assert_eq!((t.head_rows, t.foot_start, t.rows.len()), (1, 1, 2));
        let (t, _) = parse(&["+-----+", "| long  |", "+-----+"]).unwrap();
        assert_eq!(t.rows[0][0].lines, [" long  "]);
        assert!(parse(&["+---+", "| a"]).is_none());
        assert!(parse(&["+--x+", "| a |", "+---+"]).is_none());
    }
}
