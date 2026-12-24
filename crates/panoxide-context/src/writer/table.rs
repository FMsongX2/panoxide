//! Extreme tables, and natural tables with the `ntb` extension.

use super::block::bracketed;
use super::escape::label;
use super::Writer;
use panoxide_core::ast::*;
use panoxide_core::ext;
use panoxide_core::util::fixed_decimals;
use panoxide_layout::{blankline, braces, literal, space, vcat, Doc};
use panoxide_writer::{place_rows, PlacedCell};

/// Alignment and relative width of a column.
type Column = (Alignment, Option<f64>);

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Head,
    Body,
    Foot,
}

impl Writer<'_> {
    pub(super) fn table(&mut self, t: &Table) -> Doc {
        let natural = self.opts.has(ext::NTB);
        let columns: Vec<Column> = t
            .colspecs
            .iter()
            .map(|ColSpec(a, w)| (*a, if let ColWidth::ColWidth(w) = w { Some(*w) } else { None }))
            .collect();
        let caption = self.blocks(&t.caption.1);
        let mut options = Vec::new();
        if caption.is_empty() {
            options.push(literal("location=none"));
        } else {
            options.push(literal("title=") + braces(caption));
        }
        if !t.attr.0.is_empty() {
            options.push(literal(&format!("reference={{{}}}", label(&t.attr.0))));
        }
        let head = self.rows(&t.head.1, &columns, Part::Head, 0, natural);
        let bodies: Vec<Doc> = t
            .bodies
            .iter()
            .map(|TableBody(_, head_columns, head, rows)| {
                let head = self.rows(head, &columns, Part::Head, 0, natural);
                head + self.rows(rows, &columns, Part::Body, (*head_columns).max(0) as usize, natural)
            })
            .collect();
        let foot = self.rows(&t.foot.1, &columns, Part::Foot, 0, natural);
        let body = vcat(bodies);
        let mut lines = vec![literal("\\startplacetable") + bracketed(options, true)];
        if natural {
            for (i, (alignment, width)) in columns.iter().enumerate() {
                let mut settings = format!("align={}", align(*alignment).unwrap_or("left"));
                if let Some(w) = width {
                    settings.push_str(&format!(",width={{{}\\textwidth}}", fixed_decimals(*w, 2)));
                }
                lines.push(literal(&format!("\\setupTABLE[column][{}][{settings}]", i + 1)));
            }
            for (open, contents, close) in [
                ("\\bTABLE", Doc::Empty, ""),
                ("\\bTABLEhead", head, "\\eTABLEhead"),
                ("\\bTABLEbody", body, "\\eTABLEbody"),
                ("\\bTABLEfoot", foot, "\\eTABLEfoot"),
                ("\\eTABLE", Doc::Empty, ""),
            ] {
                lines.extend([literal(open), contents, literal(close)]);
            }
        } else {
            for (open, contents, close) in [
                ("\\startxtable", Doc::Empty, ""),
                ("\\startxtablehead[head]", head, "\\stopxtablehead"),
                ("\\startxtablebody[body]", body, "\\stopxtablebody"),
                ("\\startxtablefoot[foot]", foot, "\\stopxtablefoot"),
                ("\\stopxtable", Doc::Empty, ""),
            ] {
                lines.extend([literal(open), contents, literal(close)]);
            }
        }
        lines.push(literal("\\stopplacetable"));
        vcat(lines) + blankline()
    }

    fn rows(&mut self, rows: &[Row], columns: &[Column], part: Part, head_columns: usize, natural: bool) -> Doc {
        let mut docs = Vec::with_capacity(rows.len());
        for (i, cells) in place_rows(rows, columns.len(), head_columns).iter().enumerate() {
            let mut lines = vec![literal(if natural { "\\bTR" } else { "\\startxrow" })];
            for cell in cells {
                let specs = &columns[cell.column..cell.column + cell.col_span];
                lines.push(if natural { self.natural_cell(cell, part) } else { self.extreme_cell(cell, specs) });
            }
            lines.push(literal(if natural { "\\eTR" } else { "\\stopxrow" }));
            let row = vcat(lines);
            docs.push(if !natural && i + 1 == rows.len() {
                vcat([literal("\\startxrowgroup[lastrow]"), row, literal("\\stopxrowgroup")])
            } else {
                row
            });
        }
        vcat(docs)
    }

    fn extreme_cell(&mut self, cell: &PlacedCell, columns: &[Column]) -> Doc {
        let mut options = Vec::new();
        let own = cell.cell.map_or(Alignment::AlignDefault, |c| c.1);
        if let Some(a) = align(if own == Alignment::AlignDefault { columns[0].0 } else { own }) {
            options.push(literal(&format!("align={a}")));
        }
        if columns.iter().any(|c| c.1.is_some()) {
            let width = columns.iter().filter_map(|c| c.1).sum();
            options.push(literal(&format!("width={{{}\\textwidth}}", fixed_decimals(width, 2))));
        }
        options.extend(spans(cell));
        let contents = self.blocks(cell.cell.map_or(&[], |c| &c.4));
        literal("\\startxcell") + bracketed(options, false) + space() + contents + literal(" \\stopxcell")
    }

    fn natural_cell(&mut self, cell: &PlacedCell, part: Part) -> Doc {
        let mut options = Vec::new();
        if let Some(a) = cell.cell.and_then(|c| align(c.1)) {
            options.push(literal(&format!("align={a}")));
        }
        options.extend(spans(cell));
        let head = part == Part::Head || cell.is_head;
        let (open, close) = if head { ("\\bTH", "\\eTH") } else { ("\\bTD", "\\eTD") };
        let contents = self.blocks(cell.cell.map_or(&[], |c| &c.4));
        literal(open) + bracketed(options, false) + space() + contents + literal(close)
    }
}

fn spans(cell: &PlacedCell) -> Vec<Doc> {
    let mut options = Vec::new();
    if cell.col_span > 1 {
        options.push(literal(&format!("nc={}", cell.col_span)));
    }
    if cell.row_span > 1 {
        options.push(literal(&format!("nr={}", cell.row_span)));
    }
    options
}

/// The side with the ragged edge.
fn align(a: Alignment) -> Option<&'static str> {
    match a {
        Alignment::AlignLeft => Some("right"),
        Alignment::AlignRight => Some("left"),
        Alignment::AlignCenter => Some("middle"),
        Alignment::AlignDefault => None,
    }
}
