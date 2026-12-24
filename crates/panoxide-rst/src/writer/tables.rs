//! Tables: simple tables where possible, grid tables otherwise, and list
//! tables with `--list-tables`.

use super::{Start, Writer};
use panoxide_core::ast::*;
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::Result;
use panoxide_layout::{blankline, cr, hang, hcat, lblock, literal, nest, vcat, Doc};
use panoxide_writer::{grid_table, SimpleTable};

impl Writer<'_> {
    pub(super) fn table(&mut self, t: &Table) -> Result<Doc> {
        let inlines = blocks_to_inlines(&t.caption.1, &[Inline::LineBreak]);
        let caption = if inlines.is_empty() { None } else { Some(self.inlines(&inlines)?) };
        if self.opts.list_tables {
            // Pandoc writes the caption twice, so its notes are duplicated.
            let caption = if inlines.is_empty() { None } else { Some(self.inlines(&inlines)?) };
            return self.list_table(t, caption);
        }
        let table = match self.simple_table(t)? {
            Some(d) => d,
            None => grid_table(self.opts, t, false, &mut |bs| self.nested(bs, Start::Plain))?,
        };
        Ok(match caption {
            None => blankline() + table + blankline(),
            Some(caption) => blankline() + ".. table:: " + caption + blankline() + nest(3, table) + blankline(),
        })
    }

    /// `None` if the table needs a grid: spanned rows, relative widths, only
    /// one column, or too wide for the page.
    fn simple_table(&mut self, t: &Table) -> Result<Option<Doc>> {
        let columns = t.colspecs.len();
        if columns == 0 {
            let rows = t.head.1.len() + t.bodies.iter().map(|b| b.2.len() + b.3.len()).sum::<usize>() + t.foot.1.len();
            return Ok(Some(literal("|  |\n".repeat(rows).trim_end())));
        }
        let body = || t.bodies.iter().flat_map(|b| b.2.iter().chain(&b.3)).chain(&t.foot.1);
        let rows = || t.head.1.iter().chain(body());
        if columns == 1
            || t.colspecs.iter().any(|c| c.1 != ColWidth::ColWidthDefault)
            || rows().any(|r| r.1.iter().any(|c| c.2 > 1))
        {
            return Ok(None);
        }
        let mut widths = vec![0; columns];
        let mut render =
            |rows: &mut dyn Iterator<Item = &Row>, widths: &mut Vec<usize>| -> Result<Vec<Vec<(Doc, usize)>>> {
                let mut out = Vec::new();
                for Row(_, cells) in rows {
                    let mut line = Vec::new();
                    for Cell(_, _, _, span, bs) in cells {
                        let mut doc = self.nested(bs, Start::Plain)?;
                        if doc.is_empty() && line.is_empty() && out.is_empty() {
                            // The first line of the table must not look like a continuation.
                            doc = literal("\\ ");
                        }
                        let col: usize = line.iter().map(|(_, n)| n).sum();
                        if col >= widths.len() {
                            widths.resize(col + 1, 0);
                        }
                        widths[col] = widths[col].max(doc.offset());
                        line.push((doc, (*span).max(1) as usize));
                    }
                    out.push(line);
                }
                Ok(out)
            };
        let has_head = t.head.1.iter().any(|r| r.1.iter().any(|c| !c.4.is_empty()));
        let head = if has_head { render(&mut t.head.1.iter(), &mut widths)? } else { Vec::new() };
        let rest = render(&mut body(), &mut widths)?;
        if widths.iter().sum::<usize>() + widths.len().saturating_sub(1) > self.opts.columns {
            // Notes and images of the attempt keep their numbers, like in pandoc.
            return Ok(None);
        }
        if head.is_empty() && rest.is_empty() {
            return Ok(Some(Doc::Empty));
        }
        let border = literal(&widths.iter().filter(|&&w| w > 0).map(|&w| "=".repeat(w)).collect::<Vec<_>>().join(" "));
        let line = |cells: Vec<(Doc, usize)>| {
            let spans = cells.iter().any(|c| c.1 > 1);
            let mut blocks = Vec::new();
            let mut rule = Vec::new();
            let mut col = 0;
            for (doc, span) in cells {
                let mut rule_width = span - 1;
                let mut contents = Some(doc);
                for c in col..col + span {
                    let w = widths.get(c).copied().unwrap_or(0);
                    if c > 0 {
                        blocks.push(lblock(1, literal(" ")));
                    }
                    blocks.push(lblock(w, contents.take().unwrap_or_default()));
                    rule_width += w;
                }
                rule.push("-".repeat(rule_width));
                col += span;
            }
            let row = hcat(blocks);
            if spans {
                row + cr() + literal(&rule.join(" "))
            } else {
                row
            }
        };
        let mut lines = vec![border.clone()];
        if !head.is_empty() {
            lines.extend(head.into_iter().map(line));
            lines.push(border.clone());
        }
        lines.extend(rest.into_iter().map(line));
        lines.push(border);
        Ok(Some(vcat(lines)))
    }

    fn list_table(&mut self, t: &Table, caption: Option<Doc>) -> Result<Doc> {
        let table = SimpleTable::new(t);
        let title = match caption {
            Some(caption) if !caption.is_empty() => literal(".. list-table:: ") + caption,
            _ => literal(".. list-table::"),
        };
        let mut options = Vec::new();
        if table.widths.iter().any(|&w| w > 0.0) {
            let widths = table.widths.iter().map(|w| (w * self.opts.columns as f64).round_ties_even().to_string());
            options.push(literal(&format!(":widths: {}", widths.collect::<Vec<_>>().join(" "))));
        }
        let mut rows = Vec::new();
        if table.has_header() {
            options.push(literal(":header-rows: 1"));
            rows.push(self.list_table_row(&table.header)?);
        }
        for row in &table.rows {
            rows.push(self.list_table_row(row)?);
        }
        Ok(blankline() + title + cr() + nest(3, vcat(options)) + blankline() + nest(3, vcat(rows)) + blankline())
    }

    fn list_table_row(&mut self, cells: &[Vec<Block>]) -> Result<Doc> {
        let mut items = Vec::with_capacity(cells.len());
        for cell in cells {
            items.push(self.item("- ", cell)?);
            let tight = match cell.last() {
                None | Some(Block::Plain(_)) => true,
                Some(Block::DefinitionList(items)) => {
                    let last = items.last().and_then(|(_, definitions)| definitions.last());
                    last.is_some_and(|d| matches!(d.first(), Some(Block::Plain(_))))
                }
                _ => false,
            };
            if !tight {
                items.push(blankline());
            }
        }
        Ok(hang(2, literal("* "), vcat(items).chomp()) + cr())
    }
}
