//! Tables.

use super::Writer;
use panoxide_core::ast::*;
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::Result;
use panoxide_layout::{blankline, cr, hcat, lblock, literal, vcat, vfill, Doc};
use panoxide_writer::SimpleTable;

impl Writer<'_> {
    pub(super) fn table(&mut self, t: &Table) -> Result<Doc> {
        let table = SimpleTable::new(t);
        let caption = blocks_to_inlines(&t.caption.1, &[Inline::LineBreak]);
        let caption = if caption.is_empty() {
            Doc::Empty
        } else {
            literal("#+caption: ") + self.inlines(&caption)?
        };
        let header = self.row(&table.header)?;
        let mut rows = Vec::with_capacity(table.rows.len());
        for r in &table.rows {
            rows.push(self.row(r)?);
        }
        let mut widths = vec![0; t.colspecs.len()];
        for row in std::iter::once(&header).chain(&rows) {
            for (w, cell) in widths.iter_mut().zip(row) {
                *w = (*w).max(cell.offset());
            }
        }
        let line = |cells: Vec<Doc>| {
            let mut docs = vec![vfill("| ")];
            for (i, (cell, &w)) in cells.into_iter().zip(&widths).enumerate() {
                if i > 0 {
                    docs.push(vfill(" | "));
                }
                docs.push(lblock(w, cell));
            }
            docs.push(vfill(" |"));
            hcat(docs)
        };
        let mut lines = Vec::with_capacity(rows.len() + 2);
        if table.has_header() {
            lines.push(line(header));
            let rule: Vec<String> = widths.iter().map(|w| "-".repeat(w + 2)).collect();
            lines.push(literal(&format!("|{}|", rule.join("+"))));
        }
        lines.extend(rows.into_iter().map(line));
        Ok(vcat(lines) + cr() + caption + blankline())
    }

    fn row(&mut self, cells: &[Vec<Block>]) -> Result<Vec<Doc>> {
        cells.iter().map(|c| self.blocks(c)).collect()
    }
}
