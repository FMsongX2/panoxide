//! Simple, grid, CSV and list tables.

use super::block::is_blank;
use super::directive::Directive;
use super::list::make_plain;
use super::Reader;
use panoxide_core::ast::*;
use panoxide_core::{builder, gridtable, Error};

type Range = (usize, usize);

/// A cell of a table under construction.
struct RawCell {
    row_span: usize,
    col_span: usize,
    blocks: Vec<Block>,
}

type RawRow = Vec<RawCell>;

/// If every cell holds at most one paragraph, makes all of them plain text.
fn compact_cells<'c>(rows: impl IntoIterator<Item = &'c mut RawRow>) {
    let mut cells: Vec<&mut RawCell> = rows.into_iter().flatten().collect();
    if cells.iter().all(|c| matches!(c.blocks.as_slice(), [] | [Block::Para(_) | Block::Plain(_)])) {
        cells.iter_mut().for_each(|c| make_plain(&mut c.blocks));
    }
}

fn build(caption: Vec<Block>, specs: Vec<ColSpec>, head: Vec<RawRow>, body: Vec<RawRow>, foot: Vec<RawRow>) -> Block {
    let rows = |rows: Vec<RawRow>| -> Vec<Row> {
        let cell =
            |c: RawCell| Cell(Attr::empty(), Alignment::AlignDefault, c.row_span as i64, c.col_span as i64, c.blocks);
        rows.into_iter().map(|r| Row(Attr::empty(), r.into_iter().map(cell).collect())).collect()
    };
    builder::table(
        Attr::empty(),
        Caption(None, caption),
        specs,
        TableHead(Attr::empty(), rows(head)),
        vec![TableBody(Attr::empty(), 0, vec![], rows(body))],
        TableFoot(Attr::empty(), rows(foot)),
    )
}

fn default_specs(n: usize) -> Vec<ColSpec> {
    vec![ColSpec(Alignment::AlignDefault, ColWidth::ColWidthDefault); n]
}

fn width(w: f64) -> ColWidth {
    if w > 0.0 {
        ColWidth::ColWidth(w)
    } else {
        ColWidth::ColWidthDefault
    }
}

/// Byte offset of display column `col` in `line`.
fn offset(line: &str, col: usize) -> usize {
    let mut at = 0;
    for (i, c) in line.char_indices() {
        if at >= col {
            return i;
        }
        at += panoxide_layout::char_width(c);
    }
    line.len()
}

/// Start and end columns of the runs of `c` in a line that contains nothing else but spaces.
fn runs(line: &str, c: u8) -> Option<Vec<Range>> {
    let line = line.trim_end().as_bytes();
    if line.first() != Some(&c) || line.iter().any(|&b| b != c && b != b' ') {
        return None;
    }
    let mut out: Vec<Range> = Vec::new();
    for (i, &b) in line.iter().enumerate() {
        if b == c {
            match out.last_mut() {
                Some(r) if r.1 == i => r.1 += 1,
                _ => out.push((i, i + 1)),
            }
        }
    }
    Some(out)
}

/// Number of columns covered by each run of a line of dashes, if the runs
/// begin and end where columns do.
fn spans(dashes: &[Range], columns: &[Range]) -> Option<Vec<usize>> {
    let mut at = 0;
    let mut out = Vec::new();
    for &(start, end) in dashes {
        if columns.get(at)?.0 != start {
            return None;
        }
        let n = columns[at..].iter().position(|c| c.1 == end)? + 1;
        out.push(n);
        at += n;
    }
    (at == columns.len()).then_some(out)
}

impl Reader<'_> {
    /// A table whose columns are marked by lines of `=`.
    pub(super) fn simple_table(&mut self, lines: &[&str], i: usize) -> Option<(Block, usize)> {
        let columns = runs(lines[i], b'=')?;
        if lines.get(i + 1).is_none_or(|l| is_blank(l)) {
            return None;
        }
        let is_border = |l: &str| runs(l, b'=').is_some();
        let mut head_end = None;
        let mut end = None;
        for j in i + 1..lines.len() {
            if is_border(lines[j]) {
                if lines.get(j + 1).is_none_or(|l| is_blank(l)) {
                    end = Some(j);
                    break;
                }
                head_end.get_or_insert(j);
            }
        }
        let end = end?;
        let (head, body) = match head_end {
            Some(h) => (&lines[i + 1..h], &lines[h + 1..end]),
            None => (&lines[..0], &lines[i + 1..end]),
        };
        let head = simple_rows(head, &columns, true)?;
        let body = simple_rows(body, &columns, false)?;
        let mut parse = |rows: Vec<Vec<(usize, String)>>, head: bool| {
            let mut rows: Vec<RawRow> = rows
                .into_iter()
                .map(|r| {
                    r.into_iter()
                        .map(|(col_span, text)| {
                            let blocks = if head {
                                let content = self.inlines(&text);
                                if content.is_empty() {
                                    Vec::new()
                                } else {
                                    vec![Block::Plain(content)]
                                }
                            } else {
                                self.blocks(&text.lines().collect::<Vec<_>>())
                            };
                            RawCell { row_span: 1, col_span, blocks }
                        })
                        .collect()
                })
                .collect();
            compact_cells(&mut rows);
            rows
        };
        let head = parse(head, true);
        let body = parse(body, false);
        Some((build(Vec::new(), default_specs(columns.len()), head, body, Vec::new()), end + 1))
    }

    /// A table with borders drawn around the cells.
    pub(super) fn grid_table(&mut self, lines: &[&str], i: usize) -> Option<(Block, usize)> {
        let (table, n) = gridtable::parse(&lines[i..])?;
        let specs = table.col_specs(self.columns);
        let (head_rows, foot_start) = (table.head_rows, table.foot_start);
        let mut rows: Vec<RawRow> = table
            .rows
            .into_iter()
            .map(|r| {
                r.into_iter()
                    .map(|c| RawCell {
                        row_span: c.row_span,
                        col_span: c.col_span,
                        blocks: self.blocks_after_marker(&cell_lines(c.lines)),
                    })
                    .collect()
            })
            .collect();
        compact_cells(&mut rows);
        let foot = rows.split_off(foot_start.min(rows.len()));
        let body = rows.split_off(head_rows.min(rows.len()));
        Some((build(Vec::new(), specs, rows, body, foot), i + n))
    }

    /// `.. table::` gives a caption and column widths to the table in its body.
    pub(super) fn table_directive(&mut self, d: &Directive) -> Vec<Block> {
        let mut blocks = self.blocks(&d.body);
        let [Block::Table(_, caption, specs, head, ..)] = blocks.as_mut_slice() else { return Vec::new() };
        if !d.argument.is_empty() {
            *caption = Caption(None, vec![Block::Plain(self.inlines(&d.argument))]);
        }
        match d.field("widths").map(str::trim) {
            None | Some("grid") => {}
            Some("auto") => specs.clear(),
            Some(widths) => {
                let used: usize = head.1.first().map_or(0, |r| r.1.iter().map(|c| c.3 as usize).sum());
                let total = self.columns.saturating_sub(used).max(1) as f64;
                let widths = parse_widths(widths);
                specs.truncate(widths.len());
                for (spec, w) in specs.iter_mut().zip(widths) {
                    spec.1 = width(w / total);
                }
            }
        }
        blocks
    }

    /// `.. list-table::`: a list of rows, each a list of cells.
    pub(super) fn list_table(&mut self, d: &Directive) -> Vec<Block> {
        let blocks = self.blocks(&d.body);
        let mut rows: Vec<RawRow> = Vec::new();
        if let [Block::BulletList(items)] = blocks.as_slice() {
            for item in items {
                rows.push(match item.as_slice() {
                    [Block::BulletList(cells)] => cells.iter().map(|c| raw_cell(c.clone())).collect(),
                    _ => Vec::new(),
                });
            }
        }
        let has_head = d.field("header-rows").and_then(|n| n.trim().parse::<i64>().ok()).is_some_and(|n| n > 0);
        let body = rows.split_off(rows.len().min(usize::from(has_head)));
        vec![self.directive_table(d, rows, body)]
    }

    /// `.. csv-table::`
    pub(super) fn csv_table(&mut self, d: &Directive) -> Vec<Block> {
        let text = match (d.field("file"), d.field("url")) {
            (Some(src), _) | (None, Some(src)) => match self.fetch(src.trim()) {
                Ok(text) => text,
                Err(e) => {
                    self.fail(e);
                    return Vec::new();
                }
            },
            _ => d.body.join("\n"),
        };
        let format = CsvFormat {
            delimiter: d.field("delim").map_or(',', |s| match s.trim() {
                "tab" => '\t',
                "space" => ' ',
                s => single_char(s).unwrap_or(','),
            }),
            quote: d.field("quote").and_then(|s| single_char(s.trim())).unwrap_or('"'),
            escape: d.field("escape").and_then(|s| single_char(s.trim())),
        };
        let mut parse = |format: &CsvFormat, text: &str| {
            format.parse(text).unwrap_or_else(|e| {
                self.fail(e);
                Vec::new()
            })
        };
        let mut head = parse(&CsvFormat { delimiter: ',', quote: '"', escape: None }, d.field("header").unwrap_or(""));
        let mut body = parse(&format, &format!("{text}\n\n\n"));
        let head_rows: i64 = d.field("header-rows").and_then(|n| n.trim().parse().ok()).unwrap_or(0);
        if head.is_empty() && head_rows > 0 && !body.is_empty() {
            head.push(body.remove(0));
        }
        let mut cells = |rows: Vec<Vec<String>>| -> Vec<RawRow> {
            let mut cell = |text: &String| {
                let lines: Vec<&str> = text.trim().lines().collect();
                raw_cell(self.blocks(&lines))
            };
            rows.iter().map(|r| r.iter().map(&mut cell).collect()).collect()
        };
        let (mut head, mut body) = (cells(head), cells(body));
        compact_cells(head.iter_mut().chain(&mut body));
        vec![self.directive_table(d, head, body)]
    }

    /// The table of a `csv-table` or `list-table` directive. The first row
    /// determines the number of columns.
    fn directive_table(&mut self, d: &Directive, mut head: Vec<RawRow>, mut body: Vec<RawRow>) -> Block {
        let columns = head.first().or(body.first()).map_or(0, Vec::len);
        let mut specs = default_specs(columns);
        if let Some(widths) = d.field("widths").map(str::trim).filter(|w| *w != "auto") {
            let widths = parse_widths(widths);
            let total: f64 = widths.iter().sum();
            specs.truncate(widths.len());
            for (spec, w) in specs.iter_mut().zip(widths) {
                spec.1 = width(w / total);
            }
        }
        for row in head.iter_mut().chain(&mut body) {
            row.truncate(columns);
        }
        let caption = match d.argument.as_str() {
            "" => Vec::new(),
            title => vec![Block::Plain(self.inlines(title))],
        };
        build(caption, specs, head, body, Vec::new())
    }
}

fn raw_cell(blocks: Vec<Block>) -> RawCell {
    RawCell { row_span: 1, col_span: 1, blocks }
}

fn single_char(s: &str) -> Option<char> {
    let mut chars = s.chars();
    chars.next().filter(|_| chars.next().is_none())
}

/// Numbers separated by spaces or commas; 0 for what is not a number.
fn parse_widths(s: &str) -> Vec<f64> {
    let number = |w: &str| {
        let valid = w.starts_with(|c: char| c.is_ascii_digit()) && w.ends_with(|c: char| c.is_ascii_digit());
        w.parse().ok().filter(|_| valid).unwrap_or(0.0)
    };
    s.split([',', ' ', '\n']).filter(|w| !w.is_empty()).map(number).collect()
}

/// Content of a grid table cell without the space after the border.
fn cell_lines(lines: Vec<&str>) -> Vec<&str> {
    let mut lines: Vec<&str> = lines.into_iter().map(str::trim_end).collect();
    if lines.iter().all(|l| l.is_empty() || l.starts_with(' ')) {
        lines.iter_mut().for_each(|l| *l = l.strip_prefix(' ').unwrap_or(l));
    }
    lines
}

/// A row of a simple table: cells as column span and text.
struct SimpleRow<'t> {
    cells: Vec<(usize, String)>,
    /// The only line of the row, if a line of dashes may still merge its columns.
    line: Option<&'t str>,
    /// A line of dashes ended the row.
    closed: bool,
}

/// Splits the lines between two borders into rows of cells, given as column
/// span and text. In the head every line is a row. `None` if a line of dashes does not fit the columns.
fn simple_rows(lines: &[&str], columns: &[Range], head: bool) -> Option<Vec<Vec<(usize, String)>>> {
    // Text belongs to a column up to the start of the next one.
    let cell = |line: &str, from: usize, to: usize| -> String {
        let start = offset(line, columns[from].0);
        let end = columns.get(to).map_or(line.len(), |c| offset(line, c.0));
        line[start..end].trim_end().to_string()
    };
    let mut rows: Vec<SimpleRow> = Vec::new();
    for line in lines {
        if let (Some(row), Some(dashes)) = (rows.last_mut(), runs(line, b'-')) {
            if let Some(widths) = spans(&dashes, columns) {
                if let Some(text) = row.line.take() {
                    let mut at = 0;
                    row.cells.clear();
                    for n in widths {
                        row.cells.push((n, cell(text, at, at + n)));
                        at += n;
                    }
                }
                row.closed = true;
                continue;
            }
            if dashes.len() > 1 || dashes[0].1 >= 4 {
                return None;
            }
        }
        let cells: Vec<_> = (0..columns.len()).map(|c| (1, cell(line, c, c + 1))).collect();
        match rows.last_mut() {
            None if is_blank(line) => {}
            Some(row) if cells[0].1.is_empty() && !row.closed && !head => {
                row.line = None;
                for (old, new) in row.cells.iter_mut().zip(cells) {
                    old.1.push('\n');
                    old.1.push_str(&new.1);
                }
            }
            _ => rows.push(SimpleRow { cells, line: Some(line), closed: false }),
        }
    }
    let trim = |(n, text): (usize, String)| (n, text.trim().to_string());
    Some(rows.into_iter().map(|r| r.cells.into_iter().map(trim).collect()).collect())
}

struct CsvFormat {
    delimiter: char,
    quote: char,
    escape: Option<char>,
}

impl CsvFormat {
    fn parse(&self, text: &str) -> Result<Vec<Vec<String>>, Error> {
        let chars: Vec<char> = text.chars().collect();
        let mut rows = Vec::new();
        let mut at = 0;
        while at < chars.len() {
            if chars[at] == '\n' {
                // A blank line ends the table.
                while chars.get(at) == Some(&'\n') {
                    at += 1;
                }
                if at < chars.len() {
                    return Err(csv_error(&chars, at, "expecting end of input"));
                }
                break;
            }
            let mut row = Vec::new();
            loop {
                let quoted = chars.get(at) == Some(&self.quote);
                row.push(self.cell(&chars, &mut at)?);
                if quoted && chars.get(at) == Some(&' ') && self.delimiter != ' ' {
                    // Only the end of the table may follow a space after a quoted cell.
                    while matches!(chars.get(at), Some(' ' | '\n')) {
                        at += 1;
                    }
                    if at < chars.len() {
                        return Err(csv_error(&chars, at, "expecting end of input"));
                    }
                }
                match chars.get(at) {
                    Some(&c) if c == self.delimiter => {
                        at += 1;
                        while chars.get(at) == Some(&' ') {
                            at += 1;
                        }
                    }
                    Some('\n') | None => break,
                    Some(_) => return Err(csv_error(&chars, at, "expecting white space or end of input")),
                }
            }
            if matches!(row.as_slice(), [only] if only.is_empty()) {
                return Err(csv_error(&chars, at, ""));
            }
            rows.push(row);
            at += 1;
        }
        Ok(rows)
    }

    fn cell(&self, chars: &[char], at: &mut usize) -> Result<String, Error> {
        let mut out = String::new();
        if chars.get(*at) != Some(&self.quote) {
            while let Some(&c) = chars.get(*at).filter(|&&c| c != self.delimiter && c != '\n') {
                out.push(c);
                *at += 1;
            }
            return Ok(out);
        }
        *at += 1;
        while let Some(&c) = chars.get(*at) {
            *at += 1;
            if Some(c) == self.escape && chars.get(*at).is_some() {
                out.push(chars[*at]);
                *at += 1;
            } else if c == self.quote {
                if self.escape.is_none() && chars.get(*at) == Some(&self.quote) {
                    *at += 1;
                } else {
                    return Ok(out);
                }
                out.push(c);
            } else {
                out.push(c);
            }
        }
        Err(csv_error(chars, *at, ""))
    }
}

fn csv_error(chars: &[char], at: usize, expecting: &str) -> Error {
    let line = chars[..at].iter().filter(|&&c| c == '\n').count() + 1;
    let column = chars[..at].iter().rev().take_while(|&&c| c != '\n').count() + 1;
    let found = chars.get(at).map_or("end of input".to_string(), |c| format!("{c:?}"));
    let mut message = format!("Error at \"csv\" (line {line}, column {column}):\nunexpected {found}");
    if !expecting.is_empty() {
        message = format!("{message}\n{expecting}");
    }
    Error::Parse(message)
}
