//! XLSX reader: every sheet becomes a heading and a table.

use panoxide_core::archive::Archive;
use panoxide_core::ast::*;
use panoxide_core::builder::{simple_cell, table, text};
use panoxide_core::util::is_alpha;
use panoxide_core::xml::{self, Element};
use panoxide_core::{Error, Input, Result};
use panoxide_native::value::show_double;
use std::collections::HashMap;

/// Prefix of relationship ids. Like pandoc, the reader goes by the prefix, as
/// strict and transitional files bind it to different namespaces.
const RELATIONSHIPS: &str = "r";
/// Sheets are laid out on a grid that covers all their cells; refuse absurd ones.
const MAX_GRID: usize = 20_000_000;

pub fn read(input: &Input) -> Result<Pandoc> {
    let archive =
        Archive::open(input.bytes()).map_err(|e| Error::Parse(format!("Failed to unpack XLSX archive: {e}")))?;
    let blocks = Workbook::open(&archive).map_err(|e| Error::Parse(format!("Failed to parse XLSX: {e}")))?;
    let mut out = Vec::new();
    for (i, (name, cells)) in blocks.sheets.iter().enumerate() {
        out.push(Block::Header(2, Attr(format!("sheet-{}", i + 1), vec![], vec![]), text(name)));
        out.extend(sheet_table(cells, &blocks.fonts)?);
    }
    Ok(Pandoc::new(Meta::new(), out))
}

#[derive(Clone, Copy, Default)]
struct Font {
    bold: bool,
    italic: bool,
}

struct SheetCell {
    column: usize,
    row: usize,
    style: Option<usize>,
    value: String,
}

struct Workbook {
    /// The font table. Like pandoc, cells look up their format number in it.
    fonts: Vec<Font>,
    sheets: Vec<(String, Vec<SheetCell>)>,
}

fn part(archive: &Archive, path: &str) -> std::result::Result<Element, String> {
    let src = archive.text_with_bom(path).ok_or_else(|| format!("Entry not found: {path}"))?;
    xml::parse_with_bom(&src).map_err(|e| e.strip_prefix("Invalid XML:\n").map(str::to_string).unwrap_or(e))
}

impl Workbook {
    fn open(archive: &Archive) -> std::result::Result<Workbook, String> {
        if !archive.contains("_rels/.rels") {
            return Err("Missing _rels/.rels".into());
        }
        let root = part(archive, "_rels/.rels")?;
        let path = root
            .elements()
            .filter_map(|r| r.attr("Target"))
            .find(|t| t.contains("workbook.xml"))
            .ok_or("No workbook.xml relationship found")?;
        let workbook = part(archive, path)?;
        let context = |m: &str| format!("{m} (context: Parsing workbook.xml from: {path})");
        let mut entries = Vec::new();
        for (i, s) in workbook.child("sheets").ok_or_else(|| context("Missing <sheets>"))?.children("sheet").enumerate()
        {
            let id = s.attr_prefixed(RELATIONSHIPS, "id").ok_or_else(|| context("Missing r:id"))?;
            entries.push((s.attr("name").map_or_else(|| format!("Sheet{}", i + 1), str::to_string), id));
        }
        let relationships = match "xl/_rels/workbook.xml.rels" {
            path if archive.contains(path) => part(archive, path)?,
            _ => Element::default(),
        };
        let by_type = |suffix: &str| {
            relationships
                .elements()
                .rfind(|r| r.attr("Type").is_some_and(|t| t.contains(suffix)))
                .and_then(|r| r.attr("Target"))
        };
        let strings = match by_type("sharedStrings") {
            Some(t) => part(archive, &format!("xl/{t}"))?.children("si").map(shared_string).collect(),
            None => Vec::new(),
        };
        let fonts = match by_type("styles") {
            Some(t) => read_fonts(&part(archive, &format!("xl/{t}"))?),
            None => Vec::new(),
        };
        let targets: HashMap<&str, &str> =
            relationships.elements().filter_map(|r| Some((r.attr("Id")?, r.attr("Target")?))).collect();
        let mut sheets = Vec::new();
        for (name, id) in entries {
            let target = targets.get(id).ok_or_else(|| format!("Sheet relationship not found: {id}"))?;
            sheets.push((name, sheet_cells(&part(archive, &format!("xl/{target}"))?, &strings)));
        }
        Ok(Workbook { fonts, sheets })
    }
}

/// Plain strings hold a `t` element, rich text one in every run.
fn shared_string(si: &Element) -> String {
    fn runs(e: &Element, out: &mut Vec<String>) {
        for c in e.elements() {
            if c.is("t") {
                out.extend(Some(c.own_text()).filter(|t| !t.is_empty()));
            }
            runs(c, out);
        }
    }
    match si.child("t") {
        Some(t) => t.own_text(),
        None => {
            let mut parts = Vec::new();
            runs(si, &mut parts);
            parts.join(" ")
        }
    }
}

fn read_fonts(styles: &Element) -> Vec<Font> {
    let fonts = styles.child("fonts").into_iter().flat_map(|f| f.children("font"));
    fonts.map(|f| Font { bold: f.child("b").is_some(), italic: f.child("i").is_some() }).collect()
}

fn sheet_cells(sheet: &Element, strings: &[String]) -> Vec<SheetCell> {
    let rows = sheet.child("sheetData").into_iter().flat_map(|d| d.children("row"));
    let mut cells = Vec::new();
    for c in rows.flat_map(|r| r.children("c")) {
        let Some((column, row)) = c.attr("r").and_then(cell_position) else { continue };
        let raw = c.child("v").map(Element::own_text).unwrap_or_default();
        let value = if c.attr("t") == Some("s") {
            raw.trim().parse::<usize>().ok().and_then(|i| strings.get(i).cloned()).unwrap_or_default()
        } else {
            read_double(&raw).map(show_double).unwrap_or(raw)
        };
        cells.push(SheetCell { column, row, style: c.attr("s").and_then(|s| s.trim().parse().ok()), value });
    }
    cells
}

/// Column and row of a reference such as `B12`.
fn cell_position(r: &str) -> Option<(usize, usize)> {
    let digits = r.find(|c| !is_alpha(c))?;
    let mut column = 0usize;
    for c in r[..digits].chars() {
        column = column.checked_mul(26)?.checked_add((c as usize).wrapping_sub(64))?;
    }
    let row = r[digits..].trim();
    if digits == 0 || !row.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    row.parse().ok().filter(|&n| n > 0).map(|n| (column, n))
}

fn sheet_table(cells: &[SheetCell], fonts: &[Font]) -> Result<Option<Block>> {
    let bounds = |f: fn(&SheetCell) -> usize| Some((cells.iter().map(f).min()?, cells.iter().map(f).max()?));
    let (Some((left, right)), Some((top, bottom))) = (bounds(|c| c.column), bounds(|c| c.row)) else {
        return Ok(None);
    };
    let last = cells.iter().filter(|c| !c.value.trim().is_empty()).map(|c| c.row).max().unwrap_or(top);
    let width = right - left + 1;
    let height = bottom.min(last) - top + 1;
    if width.saturating_mul(height) > MAX_GRID {
        return Err(Error::not_implemented("XLSX sheets this large and sparse"));
    }
    let empty = || simple_cell(vec![Block::Plain(Vec::new())]);
    let mut rows: Vec<Vec<Cell>> = (0..height).map(|_| (0..width).map(|_| empty()).collect()).collect();
    for c in cells.iter().filter(|c| c.row <= last) {
        let mut inlines = text(&c.value);
        let font = c.style.and_then(|s| fonts.get(s).copied()).unwrap_or_default();
        if font.bold {
            inlines = vec![Inline::Strong(inlines)];
        }
        if font.italic {
            inlines = vec![Inline::Emph(inlines)];
        }
        rows[c.row - top][c.column - left] = simple_cell(vec![Block::Plain(inlines)]);
    }
    let mut rows = rows.into_iter().map(|cells| Row(Attr::empty(), cells));
    let head = rows.next().into_iter().collect();
    Ok(Some(table(
        Attr::empty(),
        Caption::default(),
        vec![ColSpec(Alignment::AlignDefault, ColWidth::ColWidthDefault); width],
        TableHead(Attr::empty(), head),
        vec![TableBody(Attr::empty(), 0, Vec::new(), rows.collect())],
        TableFoot(Attr::empty(), Vec::new()),
    )))
}

/// Parses a number in Haskell's syntax: blanks and parentheses around it,
/// a sign, and hexadecimal, octal and binary integers are allowed.
fn read_double(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Some(inner) = s.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        return read_double(inner);
    }
    if let Some(rest) = s.strip_prefix('-') {
        return unsigned(rest.trim_start()).map(|x| -x);
    }
    unsigned(s)
}

fn unsigned(s: &str) -> Option<f64> {
    match s {
        "NaN" => return Some(f64::NAN),
        "Infinity" => return Some(f64::INFINITY),
        _ => {}
    }
    for (prefix, radix) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] {
        if let Some(digits) = s.strip_prefix(prefix) {
            let value = |x: f64, c: char| c.to_digit(radix).map(|d| x * radix as f64 + d as f64);
            return if digits.is_empty() { None } else { digits.chars().try_fold(0.0, value) };
        }
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (mantissa, exponent) = match s.find(['e', 'E']) {
        Some(i) => (&s[..i], Some(s[i + 1..].strip_prefix(['+', '-']).unwrap_or(&s[i + 1..]))),
        None => (s, None),
    };
    let valid = match mantissa.split_once('.') {
        Some((a, b)) => digits(a) && digits(b),
        None => digits(mantissa),
    };
    if valid && exponent.is_none_or(digits) {
        s.parse().ok()
    } else {
        None
    }
}
