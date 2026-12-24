//! Tables.

use super::properties::{list, Properties};
use super::{text, Writer};
use panoxide_core::ast::*;
use panoxide_core::Result;
use panoxide_layout::{blankline, cr, hcat, literal, nest, vcat, Doc};
use panoxide_writer::numbers::show_fixed;

impl Writer<'_> {
    pub(super) fn table(&mut self, t: &Table) -> Result<Doc> {
        let Attr(_, classes, _) = t.attr;
        let mut p = Properties::new(t.attr);
        p.add_lang_last(t.attr);
        let columns = if t.colspecs.iter().all(|c| c.1 == ColWidth::ColWidthDefault) {
            t.colspecs.len().to_string()
        } else {
            format!("({})", t.colspecs.iter().map(|c| width(&c.1)).collect::<Vec<_>>().join(", "))
        };
        let aligns: String = t.colspecs.iter().map(|c| format!("{},", align(c.0).unwrap_or("auto"))).collect();
        let mut args = vec![literal(&format!("columns: {columns},")), literal(&format!("align: ({aligns}),"))];
        if !p.element.is_empty() {
            args.push(list(&p.element) + ",");
        }
        let rule = || literal("table.hline(),");
        if !t.head.1.is_empty() {
            args.push(literal("table.header(") + nest(2, self.rows(&t.head.1)?) + "),");
            args.push(rule());
        }
        for TableBody(_, _, head, body) in t.bodies {
            if !head.is_empty() {
                args.push(self.rows(head)?);
                args.push(rule());
            }
            args.push(self.rows(body)?);
        }
        if !t.foot.1.is_empty() {
            args.push(rule());
            args.push(literal("table.footer(") + nest(2, self.rows(&t.foot.1)?) + "),");
        }
        let args = nest(2, vcat(args));
        let label = text::label(self.id(t.attr));

        if classes.iter().any(|c| c == "typst:no-figure") {
            let table = if p.text.is_empty() {
                literal("#table(") + cr() + args + cr() + ")"
            } else {
                literal("#{set text(") + list(&p.text) + ");table(" + cr() + args + cr() + ")}"
            };
            return Ok(table + cr() + label + blankline());
        }
        let set_text = if p.text.is_empty() { Doc::Empty } else { literal("#set text(") + list(&p.text) + ");" };
        let table = literal("align(center)[") + set_text + "#table(" + cr() + args + cr() + ")]";
        let caption = if t.caption.1.is_empty() {
            Doc::Empty
        } else {
            literal(", caption: [") + self.blocks(&t.caption.1)? + "]"
        };
        let kind = literal(&format!(", kind: {}", p.figure_kind.as_deref().unwrap_or("table")));
        let body = vcat([table, caption, kind, literal(")")]);
        Ok(literal("#figure(") + cr() + nest(2, body) + cr() + label + blankline())
    }

    fn rows(&mut self, rows: &[Row]) -> Result<Doc> {
        let mut out = Vec::with_capacity(rows.len());
        for Row(_, cells) in rows {
            let mut docs = Vec::with_capacity(cells.len());
            for c in cells {
                docs.push(self.cell(c)?);
            }
            let mut line = Doc::Empty;
            for (i, d) in docs.into_iter().enumerate() {
                if i > 0 {
                    line += ", ";
                }
                line += d;
            }
            out.push(line + ",");
        }
        Ok(vcat(out))
    }

    fn cell(&mut self, Cell(attr, alignment, rowspan, colspan, blocks): &Cell) -> Result<Doc> {
        let mut p = Properties::new(attr);
        p.add_lang_last(attr);
        let mut args = Vec::new();
        let extra = p.element.iter().position(|(k, _)| k == "align").map(|i| p.element.remove(i).1);
        let aligns: Vec<&str> = extra.as_deref().into_iter().chain(align(*alignment)).collect();
        if !aligns.is_empty() {
            args.push(format!("align: {}", aligns.join(" + ")));
        }
        if *rowspan > 1 {
            args.push(format!("rowspan: {rowspan}"));
        }
        if *colspan > 1 {
            args.push(format!("colspan: {colspan}"));
        }
        args.extend(p.element.iter().map(|(k, v)| format!("{k}: {v}")));
        let start = if args.is_empty() { String::new() } else { format!("table.cell({})", args.join(", ")) };
        let set_text = if p.text.is_empty() { Doc::Empty } else { literal("#set text(") + list(&p.text) + ");" };
        Ok(hcat([literal(&start), literal("["), set_text.above(self.blocks(blocks)?), literal("]")]))
    }
}

fn align(a: Alignment) -> Option<&'static str> {
    match a {
        Alignment::AlignLeft => Some("left"),
        Alignment::AlignRight => Some("right"),
        Alignment::AlignCenter => Some("center"),
        Alignment::AlignDefault => None,
    }
}

/// Column width in percent with at most two decimals.
fn width(w: &ColWidth) -> String {
    match w {
        ColWidth::ColWidth(w) => {
            let s = show_fixed(w * 100.0, 2);
            format!("{}%", s.trim_end_matches('0').trim_end_matches('.'))
        }
        ColWidth::ColWidthDefault => "auto".into(),
    }
}
