//! Tables.

use crate::attrs::{css_get, get, to_attr, Attrs};
use crate::parser::{Fail, Parser, Res};
use crate::tags::Tag;
use panoxide_core::ast::*;
use panoxide_core::builder;
use panoxide_core::util::css_declarations;

/// Wider tables are refused, since every row would be padded to their width.
const MAX_COLUMNS: i64 = 100_000;

/// Column width given by `<col>`.
#[derive(Clone, Copy)]
enum Width {
    Default,
    /// Fraction of the text width.
    Fixed(f64),
    /// Share of what the fixed columns leave over.
    Relative(f64),
}

/// A row with the kind of each cell (`true` for `<th>`).
struct ParsedRow {
    row: Row,
    heads: Vec<bool>,
}

impl ParsedRow {
    fn all_heads(&self) -> bool {
        self.heads.iter().all(|h| *h)
    }
}

/// Parses a table whose start tag has been consumed.
pub fn table(p: &mut Parser, attrs: &Attrs) -> Res<Block> {
    p.skip_space();
    let mut caption = Vec::new();
    if open(p, "caption").is_some() {
        caption = p.blocks_in("caption")?;
        p.skip_space();
    }
    let widths = columns(p)?;

    let mut head: Option<TableHead> = None;
    let mut foot: Option<TableFoot> = None;
    let mut bodies: Vec<(Attr, Vec<ParsedRow>, bool)> = Vec::new();
    if let Some(a) = open(p, "thead") {
        let rows = section(p, "thead")?;
        head = Some(TableHead(to_attr(a, &[]), plain_rows(rows)));
        p.skip_space();
    }
    if let Some(a) = open(p, "tfoot") {
        let rows = section(p, "tfoot")?;
        foot = Some(TableFoot(to_attr(a, &[]), plain_rows(rows)));
        p.skip_space();
    }
    loop {
        p.skip_space();
        if let Some(a) = open(p, "tbody") {
            let rows = section(p, "tbody")?;
            bodies.push((to_attr(a, &[]), rows, true));
            continue;
        }
        let mut rows = Vec::new();
        while let Some(r) = row(p)? {
            rows.push(r);
            p.skip_space();
        }
        if rows.is_empty() {
            break;
        }
        p.skip_end("tbody");
        bodies.push((Attr::empty(), rows, false));
    }
    if let Some(a) = open(p, "tfoot") {
        let rows = section(p, "tfoot")?;
        if foot.is_none() {
            foot = Some(TableFoot(to_attr(a, &[]), plain_rows(rows)));
        }
        p.skip_space();
    }
    if !p.closes("table") {
        return Err(Fail::Soft);
    }

    // Without <thead>, a first row of header cells is the head.
    if head.is_none() {
        if let Some((_, rows, false)) = bodies.first_mut() {
            if rows.first().is_some_and(ParsedRow::all_heads) {
                let first = rows.remove(0);
                let rows_left = !rows.is_empty();
                if !first.heads.is_empty() {
                    head = Some(TableHead(Attr::empty(), vec![first.row]));
                }
                if !rows_left {
                    bodies.remove(0);
                }
            }
        }
    }
    let head = head.unwrap_or_else(|| TableHead(Attr::empty(), Vec::new()));
    let foot = foot.unwrap_or_else(|| TableFoot(Attr::empty(), Vec::new()));
    let no_rows = head.1.is_empty() && foot.1.is_empty() && bodies.iter().all(|b| b.1.is_empty());
    if no_rows {
        return Err(Fail::Soft);
    }

    let body_rows = || bodies.iter().flat_map(|b| b.1.iter().map(|r| &r.row));
    let all_rows = || head.1.iter().chain(body_rows()).chain(&foot.1);
    let count = all_rows().map(|r| r.1.iter().fold(0i64, |n, c| n.saturating_add(c.3))).max().unwrap_or(0).max(0);
    if count > MAX_COLUMNS {
        return Err(p.refuse("tables this wide"));
    }
    let count = count as usize;
    let aligns = column_alignments(body_rows().next());
    let simple = all_rows().all(|r| r.1.iter().all(|c| is_simple(&c.4)));
    let widths = column_widths(widths, count, simple);
    let specs = (0..count)
        .map(|i| ColSpec(aligns.get(i).copied().unwrap_or(Alignment::AlignDefault), widths[i]))
        .collect();
    let bodies = bodies.into_iter().map(|(a, rows, _)| body(a, rows)).collect();
    Ok(builder::table(to_attr(attrs, &[]), Caption(None, caption), specs, head, bodies, foot))
}

/// Consumes the start tag of `name` and returns its attributes.
fn open<'a>(p: &mut Parser<'a>, name: &str) -> Option<&'a Attrs> {
    match p.tag() {
        Some(Tag::Open(n, attrs)) if n == name => {
            p.pos += 1;
            Some(attrs)
        }
        _ => None,
    }
}

/// Either `<colgroup>` elements or `<col>` elements without a group.
fn columns(p: &mut Parser) -> Res<Vec<Width>> {
    let mut out = Vec::new();
    p.skip_space();
    if !matches!(p.tag(), Some(Tag::Open(n, _)) if n == "colgroup") {
        cols(p, &mut out);
        return Ok(out);
    }
    while open(p, "colgroup").is_some() {
        p.skip_space();
        cols(p, &mut out);
        if !p.closes("colgroup") {
            return Err(Fail::Soft);
        }
        p.skip_space();
    }
    Ok(out)
}

fn cols(p: &mut Parser, out: &mut Vec<Width>) {
    while let Some(a) = open(p, "col") {
        out.push(col_width(a));
        p.skip_space();
        p.skip_end("col");
        p.skip_space();
    }
}

fn col_width(attrs: &Attrs) -> Width {
    let percent = |s: &str| number(s.strip_suffix('%')?.trim()).map(|n| Width::Fixed(n / 100.0));
    if let Some(w) = get(attrs, "width") {
        if let Some(n) = w.strip_suffix('*') {
            let share: u32 = n.trim().parse().unwrap_or(1);
            return Width::Relative(share as f64);
        }
        return percent(w).unwrap_or(Width::Default);
    }
    // Only a style that sets nothing but the width counts.
    get(attrs, "style")
        .and_then(|s| s.strip_prefix("width:"))
        .and_then(|w| percent(w.trim_end_matches([';', ' '])))
        .unwrap_or(Width::Default)
}

/// Decimal number with digits on both sides of the point.
fn number(s: &str) -> Option<f64> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let (mantissa, exponent) = s.split_once(['e', 'E']).unwrap_or((s, "0"));
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, "0"));
    let ok = digits(int.strip_prefix('-').unwrap_or(int))
        && digits(frac)
        && digits(exponent.strip_prefix(['-', '+']).unwrap_or(exponent));
    if ok {
        s.parse().ok()
    } else {
        None
    }
}

/// Widths for `count` columns, distributing the rest among relative ones.
/// Without any `<col>`, all are equal if some cell holds more than a line of text.
fn column_widths(widths: Vec<Width>, count: usize, simple: bool) -> Vec<ColWidth> {
    let fixed: f64 = widths.iter().map(|w| if let Width::Fixed(n) = w { *n } else { 0.0 }).sum();
    let shares: f64 = widths.iter().map(|w| if let Width::Relative(n) = w { *n } else { 0.0 }).sum();
    if !simple && widths.is_empty() {
        return vec![ColWidth::ColWidth(1.0 / count as f64); count];
    }
    let mut out: Vec<ColWidth> = widths
        .into_iter()
        .map(|w| match w {
            Width::Default => ColWidth::ColWidthDefault,
            Width::Fixed(n) => ColWidth::ColWidth(n),
            Width::Relative(n) => ColWidth::ColWidth(n * ((1.0 - fixed) / shares)),
        })
        .collect();
    out.resize(count, ColWidth::ColWidthDefault);
    out
}

/// Rows up to the end of the table section `name`.
fn section(p: &mut Parser, name: &str) -> Res<Vec<ParsedRow>> {
    let mut rows = Vec::new();
    p.skip_space();
    while let Some(r) = row(p)? {
        rows.push(r);
        p.skip_space();
    }
    if p.closes(name) {
        Ok(rows)
    } else {
        Err(Fail::Soft)
    }
}

fn row(p: &mut Parser) -> Res<Option<ParsedRow>> {
    let Some(attrs) = open(p, "tr") else { return Ok(None) };
    let mut cells = Vec::new();
    let mut heads = Vec::new();
    p.skip_space();
    while let Some(Tag::Open(name, a)) = p.tag() {
        if !matches!(name.as_str(), "td" | "th") {
            break;
        }
        p.pos += 1;
        let ctx = crate::parser::Context { paragraph: false, ..p.ctx };
        let blocks = p.with_context(ctx, |p| p.blocks_in(name))?;
        cells.push(cell(a, blocks));
        heads.push(name == "th");
        p.skip_space();
    }
    if !p.closes("tr") {
        return Err(Fail::Soft);
    }
    Ok(Some(ParsedRow { row: Row(to_attr(attrs, &[]), cells), heads }))
}

fn cell(attrs: &Attrs, blocks: Vec<Block>) -> Cell {
    let span = |name| {
        let n = get(attrs, name).map(str::trim).filter(|s| !s.starts_with('+'));
        n.and_then(|s| s.parse::<i64>().ok()).unwrap_or(1)
    };
    let align = |s: &str| {
        Some(match s {
            "left" => Alignment::AlignLeft,
            "right" => Alignment::AlignRight,
            "center" => Alignment::AlignCenter,
            _ => return None,
        })
    };
    let style = get(attrs, "style").unwrap_or("");
    let alignment = get(attrs, "align")
        .or_else(|| css_get(style, "text-align"))
        .and_then(align)
        .unwrap_or(Alignment::AlignDefault);
    let mut attr = to_attr(attrs, &["align", "colspan", "rowspan"]);
    if let Some(i) = attr.2.iter().position(|(k, _)| k == "style") {
        let rest: Vec<String> = css_declarations(style)
            .into_iter()
            .filter(|(k, _)| *k != "text-align")
            .map(|(k, v)| format!("{k}: {v}"))
            .collect();
        if rest.is_empty() {
            attr.2.remove(i);
        } else {
            attr.2[i].1 = rest.join("; ");
        }
    }
    Cell(attr, alignment, span("rowspan"), span("colspan"), blocks)
}

/// Column alignments are those of the first body row.
fn column_alignments(first: Option<&Row>) -> Vec<Alignment> {
    let cells = first.map_or(&[][..], |r| &r.1);
    cells.iter().flat_map(|c| std::iter::repeat_n(c.1, c.3.max(0) as usize)).collect()
}

fn body(attr: Attr, rows: Vec<ParsedRow>) -> TableBody {
    let leading = rows.iter().take_while(|r| r.all_heads()).count();
    let mut rows = rows;
    let rest = rows.split_off(leading);
    let heads = head_columns(&rest);
    TableBody(attr, heads, plain_rows(rows), plain_rows(rest))
}

/// Number of leading columns made of header cells, if the same in every row.
fn head_columns(rows: &[ParsedRow]) -> i64 {
    let mut common = None;
    // Header cells reaching down from earlier rows: remaining rows and width.
    let mut above: Vec<(i64, i64)> = Vec::new();
    for r in rows {
        let mut n: i64 = above.iter().map(|a| a.1).sum();
        above.iter_mut().for_each(|a| a.0 -= 1);
        above.retain(|a| a.0 > 0);
        for (c, _) in r.row.1.iter().zip(&r.heads).take_while(|(_, head)| **head) {
            n += c.3;
            if c.2 > 1 {
                above.push((c.2 - 1, c.3));
            }
        }
        if *common.get_or_insert(n) != n {
            return 0;
        }
    }
    common.unwrap_or(0)
}

fn plain_rows(rows: Vec<ParsedRow>) -> Vec<Row> {
    rows.into_iter().map(|r| r.row).collect()
}

/// At most one line of text.
fn is_simple(blocks: &[Block]) -> bool {
    match blocks {
        [] => true,
        [Block::Plain(v) | Block::Para(v)] => !has_line_break(v),
        _ => false,
    }
}

fn has_line_break(v: &[Inline]) -> bool {
    v.iter().any(|i| match i {
        Inline::LineBreak => true,
        Inline::Emph(v)
        | Inline::Strong(v)
        | Inline::Underline(v)
        | Inline::Strikeout(v)
        | Inline::Superscript(v)
        | Inline::Subscript(v)
        | Inline::SmallCaps(v)
        | Inline::Quoted(_, v)
        | Inline::Cite(_, v)
        | Inline::Link(_, v, _)
        | Inline::Image(_, v, _)
        | Inline::Span(_, v) => has_line_break(v),
        _ => false,
    })
}
