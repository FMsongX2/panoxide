//! Tables.

use super::{Writer, Written};
use panoxide_ast::{Alignment, Attr, Block, Cell, ColWidth, Row, Table, TableBody};
use panoxide_core::builder;
use panoxide_core::util::css_declarations;

/// Section of a table a row belongs to.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Head,
    /// Body row with this many leading heading cells.
    Body(usize),
}

impl Writer<'_> {
    pub(super) fn table(&mut self, b: &Block) {
        let normalized;
        let mut t = b.as_table().expect("called with a table");
        if !is_regular(&t) {
            normalized = builder::table(
                t.attr.clone(),
                t.caption.clone(),
                t.colspecs.to_vec(),
                t.head.clone(),
                t.bodies.to_vec(),
                t.foot.clone(),
            );
            t = normalized.as_table().expect("still a table");
        }
        let widths: Vec<f64> =
            t.colspecs.iter().map(|c| if let ColWidth::ColWidth(w) = c.1 { w } else { 0.0 }).collect();
        let total: f64 = widths.iter().sum();
        self.out.push("<table");
        let Attr(id, classes, kvs) = t.attr;
        self.id(id);
        self.classes(classes.iter().map(String::as_str));
        if total > 0.0 && total < 1.0 && !kvs.iter().any(|(k, _)| k == "style") {
            self.attr("style", &format!("width:{};", percent(total)));
        }
        self.key_values(kvs);
        self.out.push(">\n");
        if !t.caption.1.is_empty() {
            self.tagged(
                "caption",
                |_| {},
                |w| {
                    w.blocks(&t.caption.1);
                },
            );
            self.out.push("\n");
        }
        if total > 0.0 {
            self.out.push("<colgroup>\n");
            for w in &widths {
                self.out.push("<col");
                if *w > 0.0 {
                    match self.html5 {
                        true => self.attr("style", &format!("width: {}", percent(*w))),
                        false => self.attr("width", &percent(*w)),
                    }
                }
                self.out.push(" />\n");
            }
            self.out.push("</colgroup>\n");
        }
        let aligns: Vec<Alignment> = t.colspecs.iter().map(|c| c.0).collect();
        if !is_blank(&t.head.1) {
            self.table_part("thead", &t.head.0, |w| w.rows(&t.head.1, Part::Head, &aligns));
            self.out.push("\n");
        }
        for (i, TableBody(attr, row_head, head, rows)) in t.bodies.iter().enumerate() {
            if i > 0 {
                self.out.push("\n");
            }
            self.table_part("tbody", attr, |w| {
                if !head.is_empty() {
                    w.rows(head, Part::Head, &aligns);
                    w.out.push("\n");
                }
                w.rows(rows, Part::Body((*row_head).max(0) as usize), &aligns);
            });
        }
        if !is_blank(&t.foot.1) {
            self.table_part("tfoot", &t.foot.0, |w| w.rows(&t.foot.1, Part::Body(0), &aligns));
            self.out.push("\n");
        }
        self.out.push("\n</table>");
    }

    fn table_part(&mut self, tag: &str, attr: &Attr, rows: impl FnOnce(&mut Self)) {
        self.out.push("<");
        self.out.push(tag);
        self.attrs(attr);
        self.out.push(">\n");
        rows(self);
        self.out.push("</");
        self.out.push(tag);
        self.out.push(">");
    }

    fn rows(&mut self, rows: &[Row], part: Part, aligns: &[Alignment]) {
        // Rows each column is still covered by a cell from above.
        let mut covered = vec![0i64; aligns.len()];
        for Row(attr, cells) in rows {
            self.out.push("<tr");
            self.attrs(attr);
            self.out.push(">\n");
            let mut column = 0;
            let mut cells = cells.iter();
            while column < aligns.len() {
                if covered[column] > 0 {
                    covered[column] -= 1;
                    column += 1;
                    continue;
                }
                let Some(cell) = cells.next() else { break };
                let heading = match part {
                    Part::Head => true,
                    Part::Body(n) => column < n,
                };
                self.cell(cell, if heading { "th" } else { "td" }, aligns[column]);
                let end = (column + cell.3.max(1) as usize).min(aligns.len());
                covered[column..end].fill(cell.2 - 1);
                column = end;
            }
            self.out.push("</tr>\n");
        }
    }

    fn cell(&mut self, Cell(attr, align, row_span, col_span, blocks): &Cell, tag: &str, default: Alignment) -> Written {
        let Attr(id, classes, kvs) = attr;
        let align = match if *align == Alignment::AlignDefault { default } else { *align } {
            Alignment::AlignLeft => Some("left"),
            Alignment::AlignRight => Some("right"),
            Alignment::AlignCenter => Some("center"),
            Alignment::AlignDefault => None,
        };
        self.out.push("<");
        self.out.push(tag);
        if *col_span != 1 {
            self.attr("colspan", &col_span.to_string());
        }
        if *row_span != 1 {
            self.attr("rowspan", &row_span.to_string());
        }
        self.id(id);
        self.classes(classes.iter().map(String::as_str));
        match align {
            Some(align) => {
                // The alignment replaces an existing one in its place, or comes first.
                let name = if self.html5 { "style" } else { "align" };
                let at = kvs.iter().position(|(k, _)| k == name);
                self.key_values(&kvs[..at.unwrap_or(0)]);
                match self.html5 {
                    true => self.attr("style", &align_style(at.map_or("", |i| &kvs[i].1), align)),
                    false => self.attr("align", align),
                }
                let before = &kvs[..at.unwrap_or(0)];
                self.key_values_except(kvs, |k| k == name || before.iter().any(|(earlier, _)| earlier == k));
            }
            None => self.key_values(kvs),
        }
        self.out.push(">");
        self.blocks(blocks);
        self.out.push("</");
        self.out.push(tag);
        self.out.push(">\n");
        true
    }
}

/// Whether every row has one cell per column, which needs no normalization.
fn is_regular(t: &Table) -> bool {
    let n = t.colspecs.len();
    let bodies = t.bodies.iter().flat_map(|b| b.2.iter().chain(&b.3));
    t.head
        .1
        .iter()
        .chain(bodies)
        .chain(&t.foot.1)
        .all(|Row(_, cells)| cells.len() == n && cells.iter().all(|c| c.2 == 1 && c.3 == 1))
}

/// Whether all cells are empty and without any attributes.
fn is_blank(rows: &[Row]) -> bool {
    let blank = |c: &Cell| c.0.is_empty() && c.1 == Alignment::AlignDefault && c.2 == 1 && c.3 == 1 && c.4.is_empty();
    rows.iter().all(|r| r.1.iter().all(blank))
}

/// CSS declarations with `text-align` set.
fn align_style(style: &str, align: &str) -> String {
    let mut declarations = css_declarations(style);
    match declarations.iter_mut().find(|d| d.0 == "text-align") {
        Some(d) => d.1 = align,
        None => declarations.insert(0, ("text-align", align)),
    }
    declarations.iter().map(|(k, v)| format!("{k}: {v};")).collect::<Vec<_>>().join(" ")
}

fn percent(w: f64) -> String {
    format!("{}%", (w * 100.0) as i64)
}
