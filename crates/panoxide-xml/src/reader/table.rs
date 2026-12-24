//! Columns of CALS and HTML tables, shared by DocBook and JATS.

use panoxide_core::ast::*;
use panoxide_core::xml::Element;

/// Column specifications of a table or `tgroup`.
pub fn column_specs(e: &Element) -> Vec<&Element> {
    e.child("colgroup").unwrap_or(e).elements().filter(|c| c.is("colspec") || c.is("col")).collect()
}

/// Specifications for the columns, of which there are `count` unless the
/// document describes them.
pub fn columns(specs: &[&Element], count: usize, table_width: f64) -> Vec<ColSpec> {
    let alignments = match specs.len() {
        0 => vec![Alignment::AlignDefault; count],
        _ => specs.iter().map(|s| alignment(s)).collect(),
    };
    let widths = column_widths(specs, table_width).unwrap_or_else(|| vec![ColWidth::ColWidthDefault; count]);
    alignments.into_iter().zip(widths).map(|(a, w)| ColSpec(a, w)).collect()
}

pub fn alignment(e: &Element) -> Alignment {
    match e.attr_or_empty("align") {
        "left" => Alignment::AlignLeft,
        "right" => Alignment::AlignRight,
        "center" => Alignment::AlignCenter,
        _ => Alignment::AlignDefault,
    }
}

/// The digits of `s` as a number, whatever else it contains.
pub fn number(s: &str) -> Option<f64> {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
    if digits.starts_with('.') || digits.ends_with('.') {
        return None;
    }
    digits.parse().ok()
}

/// Column widths as fractions of their sum, scaled to the width of the table.
/// Units are ignored; `None` unless every column has a positive width.
fn column_widths(specs: &[&Element], table_width: f64) -> Option<Vec<ColWidth>> {
    if specs.is_empty() {
        return None;
    }
    let mut widths = Vec::with_capacity(specs.len());
    for s in specs {
        widths.push(number(s.attr("colwidth")?).filter(|w| *w > 0.0)?);
    }
    let total: f64 = widths.iter().sum();
    Some(widths.into_iter().map(|w| ColWidth::ColWidth(w / total * table_width)).collect())
}
