//! CALS and HTML tables.

use super::super::common::read_int;
use super::super::table::{alignment, column_specs, columns, number};
use super::{id_attr, role, words, Reader};
use panoxide_core::ast::*;
use panoxide_core::builder;
use panoxide_core::xml::Element;

impl Reader<'_> {
    pub(super) fn table(&mut self, e: &Element) -> Block {
        let caption = e.elements().find(|c| c.is("title") || c.is("caption"));
        let caption = caption.map(|c| self.trimmed_inlines(&c.nodes)).unwrap_or_default();
        let caption = if caption.is_empty() { Vec::new() } else { vec![Block::Plain(caption)] };

        // HTML tables have no `tgroup`.
        let group = e.child("tgroup").unwrap_or(e);
        let specs = column_specs(group);
        let head_rows = group.child("thead").map(|h| self.rows(h, &specs)).unwrap_or_default();
        let body_rows = self.rows(group.child("tbody").unwrap_or(group), &specs);

        let count = head_rows.iter().chain(&body_rows).map(|r| r.1.len()).max().unwrap_or(0);
        let table_width = e.child("pi-dbfo").and_then(|pi| number(pi.attr("table-width")?)).map_or(1.0, |w| w / 100.0);
        let columns = columns(&specs, count, table_width);

        let mut attr = id_attr(e);
        attr.1 = words(e.attr_or_empty("class"));
        if let Some(role) = role(e) {
            attr.2.push(("role".to_string(), role.to_string()));
        }
        if let Some(style) = e.attr("tabstyle").filter(|s| !s.is_empty()) {
            attr.2.push(("custom-style".to_string(), style.to_string()));
        }
        builder::table(
            attr,
            Caption(None, caption),
            columns,
            TableHead(Attr::empty(), head_rows),
            vec![TableBody(Attr::empty(), 0, Vec::new(), body_rows)],
            TableFoot(Attr::empty(), Vec::new()),
        )
    }

    fn rows(&mut self, section: &Element, specs: &[&Element]) -> Vec<Row> {
        section
            .elements()
            .filter(|r| r.is("row") || r.is("tr"))
            .map(|r| {
                let cells = r.elements().filter(|c| c.is("entry") || c.is("td") || c.is("th"));
                Row(Attr::empty(), cells.map(|c| self.cell(c, specs)).collect())
            })
            .collect()
    }

    fn cell(&mut self, c: &Element, specs: &[&Element]) -> Cell {
        let column = |name: &str| {
            let name = c.attr(name)?;
            specs.iter().position(|s| s.attr("colname") == Some(name))
        };
        let col_span = match (column("namest"), column("nameend")) {
            (Some(a), Some(b)) => (b as i64 - a as i64 + 1).max(1),
            _ => 1,
        };
        let row_span = c.attr("morerows").and_then(read_int).unwrap_or(0).saturating_add(1);
        let mut blocks = Vec::new();
        self.mixed(&c.nodes, Block::Plain, &mut blocks);
        Cell(Attr::empty(), alignment(c), row_span, col_span, blocks)
    }
}
