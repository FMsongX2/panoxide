// Ported from pandoc-types 1.23.1, module Text.Pandoc.Builder.
// Copyright (C) 2010-2023 John MacFarlane. License: BSD-3-Clause, see
// licenses/pandoc-types.txt.
//! Building blocks for readers: inline concatenation with pandoc's merging
//! rules, text splitting and table normalization.

use panoxide_ast::*;

/// Appends one inline, merging it with the last one like pandoc's `Inlines`
/// monoid: adjacent spaces and breaks collapse, and adjacent `Str` and equal
/// formatting containers are joined (the contents of containers are only
/// concatenated, not merged).
pub fn push_inline(out: &mut Vec<Inline>, new: Inline) {
    use Inline::*;
    let Some(last) = out.last_mut() else {
        out.push(new);
        return;
    };
    match (last, new) {
        (Space, Space) | (SoftBreak, Space | SoftBreak) | (LineBreak, Space | SoftBreak) => {}
        (l @ Space, n @ (SoftBreak | LineBreak)) | (l @ SoftBreak, n @ LineBreak) => *l = n,
        (Str(a), Str(b)) => a.push_str(&b),
        (Emph(a), Emph(b))
        | (Underline(a), Underline(b))
        | (Strong(a), Strong(b))
        | (Subscript(a), Subscript(b))
        | (Superscript(a), Superscript(b))
        | (Strikeout(a), Strikeout(b)) => a.extend(b),
        (_, n) => out.push(n),
    }
}

/// Concatenates two inline lists; only the two inlines at the seam are merged.
pub fn append_inlines(out: &mut Vec<Inline>, new: Vec<Inline>) {
    let mut it = new.into_iter();
    if let Some(first) = it.next() {
        push_inline(out, first);
        out.extend(it);
    }
}

/// Splits text into `Str`, `Space` and `SoftBreak` (for whitespace containing a newline).
pub fn text(s: &str) -> Vec<Inline> {
    let is_space = |c: char| matches!(c, ' ' | '\r' | '\n' | '\t');
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let sp = is_space(c);
        let end = rest.find(|c| is_space(c) != sp).unwrap_or(rest.len());
        let (chunk, tail) = rest.split_at(end);
        out.push(if !sp {
            Inline::Str(chunk.into())
        } else if chunk.contains(['\r', '\n']) {
            Inline::SoftBreak
        } else {
            Inline::Space
        });
        rest = tail;
    }
    out
}

/// Removes leading and trailing `Space` and `SoftBreak`.
pub fn trim_inlines(v: &mut Vec<Inline>) {
    let is_sp = |i: &Inline| matches!(i, Inline::Space | Inline::SoftBreak);
    while v.last().is_some_and(is_sp) {
        v.pop();
    }
    let lead = v.iter().take_while(|i| is_sp(i)).count();
    v.drain(..lead);
}

/// A 1×1 cell with default alignment.
pub fn simple_cell(blocks: Vec<Block>) -> Cell {
    Cell(Attr::empty(), Alignment::AlignDefault, 1, 1, blocks)
}

/// Builds a table, padding, clipping and dropping cells so that every section
/// fills the grid given by the number of column specs.
pub fn table(
    attr: Attr,
    caption: Caption,
    specs: Vec<ColSpec>,
    mut head: TableHead,
    mut bodies: Vec<TableBody>,
    mut foot: TableFoot,
) -> Block {
    let width = specs.len();
    normalize_section(width, 0, &mut head.1);
    for TableBody(_, row_head, h, b) in &mut bodies {
        *row_head = (*row_head).clamp(0, width as i64);
        normalize_section(width, 0, h);
        normalize_section(width, *row_head as usize, b);
    }
    normalize_section(width, 0, &mut foot.1);
    Block::Table(attr, caption, specs, head, bodies, foot)
}

/// Lays out the rows of one section on a grid of `width` columns whose first
/// `row_head` columns may not share cells with the others.
fn normalize_section(width: usize, row_head: usize, rows: &mut [Row]) {
    let total = rows.len() as i64;
    // Rows still covered at each column by cells from above, minus one.
    let mut hang = vec![1i64; width];
    for (i, Row(_, cells)) in rows.iter_mut().enumerate() {
        let max_height = total - i as i64;
        let mut stream = std::mem::take(cells).into_iter().map(|mut c| {
            c.2 = c.2.clamp(1, max_height);
            c
        });
        for (start, end) in [(0, row_head), (row_head, width)] {
            let mut col = start;
            while col < end {
                if hang[col] > 1 {
                    hang[col] -= 1;
                    col += 1;
                    continue;
                }
                let mut cell = stream.next().unwrap_or_else(|| simple_cell(Vec::new()));
                let want = cell.3.max(1).min((end - col) as i64) as usize;
                let free = hang[col..col + want].iter().take_while(|h| **h == 1).count();
                cell.3 = free as i64;
                hang[col..col + free].fill(cell.2);
                col += free;
                cells.push(cell);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_at_the_seam() {
        let mut v = vec![Inline::Str("a".into()), Inline::Space];
        append_inlines(&mut v, vec![Inline::LineBreak, Inline::Str("b".into())]);
        append_inlines(&mut v, vec![Inline::Str("c".into())]);
        assert_eq!(v, [Inline::Str("a".into()), Inline::LineBreak, Inline::Str("bc".into())]);
        let emph = |s: &str| Inline::Emph(vec![Inline::Str(s.into())]);
        let mut v = vec![emph("a")];
        push_inline(&mut v, emph("b"));
        assert_eq!(v, [Inline::Emph(vec![Inline::Str("a".into()), Inline::Str("b".into())])]);
    }

    #[test]
    fn tables_fill_the_grid() {
        let cell = |h, w| Cell(Attr::empty(), Alignment::AlignDefault, h, w, Vec::new());
        let row = |c| Row(Attr::empty(), c);
        let mut rows = vec![row(vec![cell(1, 1), cell(9, 2)]), row(vec![cell(1, 2), cell(1, 1), cell(1, 1)])];
        normalize_section(4, 0, &mut rows);
        let dims = |r: &Row| r.1.iter().map(|c| (c.2, c.3)).collect::<Vec<_>>();
        assert_eq!(dims(&rows[0]), [(1, 1), (2, 2), (1, 1)]);
        assert_eq!(dims(&rows[1]), [(1, 1), (1, 1)]);
    }
}
