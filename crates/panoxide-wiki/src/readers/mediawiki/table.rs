//! Tables.

use super::block::Reader;
use super::inline::{InlineParser, Until};
use super::{is_blank, next_line, template};
use crate::readers::common::builder::{self, plain, row};
use crate::readers::common::chars::{is_alnum, is_alpha};
use crate::readers::common::html;
use panoxide_core::ast::*;
use panoxide_core::Result;

type Attributes = Vec<(String, String)>;

/// `key="value"` pairs at the start of `s`, and their length.
fn attributes(s: &str) -> (Attributes, usize) {
    let mut out = Vec::new();
    let mut rest = s;
    loop {
        let r = rest.trim_start_matches(' ');
        if !r.starts_with(is_alpha) {
            break;
        }
        let n = r.find(|c: char| !(is_alnum(c) || matches!(c, '-' | '_' | ':' | '.'))).unwrap_or(r.len());
        let Some(v) = r[n..].trim_start_matches(' ').strip_prefix('=') else { break };
        let v = v.trim_start_matches(' ');
        let (value, len) = if let Some(v) = v.strip_prefix('"') {
            match v.find(['"', '\n']).filter(|n| v[*n..].starts_with('"')) {
                Some(n) => (&v[..n], n + 2),
                None => break,
            }
        } else {
            match v.find(|c: char| c.is_whitespace() || c == '|').unwrap_or(v.len()) {
                0 => break,
                n => (&v[..n], n),
            }
        };
        let key = r[..n].rsplit(':').next().unwrap_or_default();
        out.push((key.strip_prefix("data-").unwrap_or(key).to_string(), value.to_string()));
        rest = &v[len..];
    }
    (out, s.len() - rest.len())
}

/// Percentage as a fraction.
fn width(a: &Attributes) -> Option<f64> {
    let (_, v) = a.iter().find(|(k, _)| k == "width")?;
    v.strip_suffix('%')?.parse::<f64>().ok().map(|v| v / 100.0)
}

fn skip_spaces(s: &str, pos: usize) -> usize {
    s.len() - s[pos..].trim_start_matches(' ').len()
}

fn skip_blank_lines(s: &str, pos: &mut usize) {
    while *pos < s.len() && is_blank(&s[*pos..]) {
        *pos = next_line(s, *pos);
    }
}

/// The attributes of a cell and the start of its text. `pos` is after the
/// mark. The error is the position of something unexpected.
fn cell_start(s: &str, pos: usize) -> std::result::Result<(Attributes, usize), usize> {
    if s[pos..].starts_with(['-', '}']) {
        return Err(pos);
    }
    let (a, n) = attributes(&s[pos..]);
    if n == 0 {
        return Ok((a, pos));
    }
    let end = skip_spaces(s, pos + n);
    if s[end..].starts_with('|') {
        Ok((a, end + 1))
    } else {
        Err(end)
    }
}

/// The start of the line after a `|-` at `pos`.
fn row_separator(s: &str, pos: usize) -> std::result::Result<usize, usize> {
    let Some(r) = s[pos..].strip_prefix("|-") else { return Err(pos) };
    let at = s.len() - r.trim_start_matches('-').len();
    let mut end = skip_spaces(s, at + attributes(&s[at..]).1);
    if let Some(n) = html::comment(&s[end..]) {
        end = skip_spaces(s, end + n);
    }
    if s[end..].starts_with('\n') {
        Ok(end + 1)
    } else {
        Err(end)
    }
}

/// Whether the text of a cell ends before the line at `pos`.
fn ends_cell(s: &str, pos: usize) -> bool {
    let pos = skip_spaces(s, pos);
    let rest = &s[pos..];
    rest.starts_with("|}")
        || row_separator(s, pos).is_ok()
        || (rest.starts_with(['|', '!']) && cell_start(s, pos + 1).is_ok())
}

struct RawCell {
    head: bool,
    attributes: Attributes,
    blocks: Vec<Block>,
}

impl Reader<'_> {
    pub fn table(&mut self, s: &str, pos: &mut usize) -> Result<Block> {
        self.read_table(s, pos).inspect_err(|_| self.bad_table.set(true))
    }

    fn read_table(&mut self, s: &str, pos: &mut usize) -> Result<Block> {
        *pos = skip_spaces(s, *pos + 2);
        let (table_attributes, n) = attributes(&s[*pos..]);
        *pos = skip_spaces(s, *pos + n);
        if n > 0 && s[*pos..].starts_with('|') {
            *pos = skip_spaces(s, *pos + 1);
        }
        if let Some(n) = template(&s[*pos..]) {
            *pos = skip_spaces(s, *pos + n);
        }
        // Something unexpected further on than the end of what was read.
        let mut failed = 0;
        if !s[*pos..].starts_with('\n') && !s[*pos..].starts_with("<!--") {
            let at = *pos + usize::from(s[*pos..].starts_with('|'));
            return Err(self.error(s, at, &unexpected(s, at)));
        }
        skip_blank_lines(s, pos);
        let mut caption = Vec::new();
        for part in 0..3 {
            // A caption can have a separator before and after it.
            let start = skip_spaces(s, *pos);
            if part == 1 {
                if !s[start..].starts_with("|+") {
                    break;
                }
                caption = self.caption(s, start + 2, pos)?;
                skip_blank_lines(s, pos);
                continue;
            }
            match row_separator(s, start) {
                Ok(end) => {
                    *pos = end;
                    skip_blank_lines(s, pos);
                }
                Err(at) => failed = at,
            }
        }
        let mut rows = Vec::new();
        loop {
            let mut cells = Vec::new();
            while s[*pos..].starts_with('|')
                || s[skip_spaces(s, *pos)..].starts_with('!')
                || (!(cells.is_empty() && rows.is_empty()) && ends_cell(s, *pos))
            {
                let at = skip_spaces(s, *pos);
                match cell_start(s, at + 1) {
                    Ok(_) if !s[at..].starts_with(['|', '!']) => break,
                    Ok((a, start)) => {
                        *pos = start;
                        let head = s[at..].starts_with('!');
                        self.cells(s, pos, head, a, &mut cells)?;
                    }
                    Err(at) => {
                        failed = failed.max(at);
                        break;
                    }
                }
            }
            rows.push(cells);
            match row_separator(s, skip_spaces(s, *pos)) {
                Ok(end) => {
                    *pos = end;
                    skip_blank_lines(s, pos);
                }
                Err(at) => {
                    failed = failed.max(at);
                    break;
                }
            }
        }
        if let Some(n) = html::comment(&s[*pos..]) {
            *pos = skip_spaces(s, *pos + n);
            skip_blank_lines(s, pos);
        }
        // Cells leave the spaces before the end.
        let end = if rows.iter().any(|r| !r.is_empty()) { skip_spaces(s, *pos) } else { *pos };
        if !s[end..].starts_with("|}") {
            let at = skip_spaces(s, *pos);
            let at = if at > *pos || !s[at..].starts_with('|') { at } else { at + 1 };
            let at = at.max(failed);
            return Err(self.error(s, at, &unexpected(s, at)));
        }
        *pos = skip_spaces(s, end + 2);
        Ok(build(table_attributes, caption, rows))
    }

    /// The blocks of a cell up to what cannot be read.
    fn cell_blocks(&mut self, text: &str) -> Result<Vec<Block>> {
        let mut blocks = Vec::new();
        let result = self.nested(text, &mut blocks);
        if self.bad_table.get() {
            result?;
        }
        Ok(blocks)
    }

    /// Reads the caption at `start` and moves `pos` after it.
    fn caption(&mut self, s: &str, start: usize, pos: &mut usize) -> Result<Vec<Block>> {
        let mut end = next_line(s, start);
        while end < s.len() && !ends_cell(s, end) {
            end = next_line(s, end);
        }
        let line = &s[start..end];
        let separator = ["||", "!!"].iter().filter_map(|m| line.find(m)).min();
        let mut ip = InlineParser::new(self, line, 0);
        let content = ip.inlines(Until::End).trimmed();
        let read = ip.pos;
        ip.result(())?;
        let mut left = line[read..].trim_start();
        while let Some(n) = html::comment(left) {
            left = left[n..].trim_start();
        }
        let left = end - left.len();
        if let Some(at) = separator.map(|n| start + n).or(Some(left).filter(|at| *at < end)) {
            return Err(self.error(s, at, &unexpected(s, at)));
        }
        *pos = end;
        Ok(plain(content))
    }

    /// The cells on a line and the lines that go on with the last one. `pos`
    /// is at the text of the first one.
    fn cells(
        &mut self,
        s: &str,
        pos: &mut usize,
        head: bool,
        mut attributes: Attributes,
        out: &mut Vec<RawCell>,
    ) -> Result<()> {
        loop {
            let start = *pos;
            let mut depth = 0;
            let mut next = None;
            while *pos < s.len() {
                let rest = &s[*pos..];
                if depth == 0 && (rest.starts_with("||") || rest.starts_with("!!")) {
                    if let Ok(found) = cell_start(s, *pos + 2) {
                        next = Some(found);
                        break;
                    }
                    *pos += 2;
                    continue;
                }
                if rest.starts_with('\n') {
                    let at = skip_spaces(s, *pos + 1);
                    if s[at..].starts_with("{|") {
                        depth += 1;
                        *pos = at + 2;
                        continue;
                    }
                    if depth > 0 && s[at..].starts_with("|}") {
                        depth -= 1;
                        *pos = at + 2;
                        continue;
                    }
                    if depth == 0 && ends_cell(s, *pos + 1) {
                        break;
                    }
                }
                let n = rest.chars().next().map_or(1, char::len_utf8);
                *pos += n + rest[n..].find(['\n', '|', '!']).unwrap_or(rest.len() - n);
            }
            let text = s[start..*pos].trim_start_matches(' ').trim_end();
            let blocks = self.cell_blocks(text)?;
            out.push(RawCell { head, attributes, blocks });
            let Some((a, start)) = next else {
                if s[*pos..].starts_with('\n') {
                    *pos += 1;
                }
                return Ok(());
            };
            attributes = a;
            *pos = start;
        }
    }
}

/// Whether there are only paragraphs, also in notes.
fn is_simple(blocks: &[Block]) -> bool {
    fn simple(ils: &[Inline]) -> bool {
        ils.iter().all(|i| match i {
            Inline::Note(blocks) => is_simple(blocks),
            Inline::Emph(x)
            | Inline::Strong(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::Quoted(_, x)
            | Inline::Span(_, x)
            | Inline::Link(_, x, _)
            | Inline::Image(_, x, _) => simple(x),
            _ => true,
        })
    }
    match blocks {
        [] => true,
        [Block::Para(ils) | Block::Plain(ils)] => simple(ils),
        _ => false,
    }
}

/// Turns paragraphs into plain text, and plain text in notes into paragraphs.
fn swap_paragraphs(blocks: &mut [Block]) {
    fn notes(ils: &mut [Inline]) {
        for i in ils {
            match i {
                Inline::Note(blocks) => swap_paragraphs(blocks),
                Inline::Emph(x)
                | Inline::Strong(x)
                | Inline::Strikeout(x)
                | Inline::Superscript(x)
                | Inline::Subscript(x)
                | Inline::Quoted(_, x)
                | Inline::Span(_, x)
                | Inline::Link(_, x, _)
                | Inline::Image(_, x, _) => notes(x),
                _ => {}
            }
        }
    }
    for b in blocks {
        *b = match std::mem::replace(b, Block::HorizontalRule) {
            Block::Para(mut ils) => {
                notes(&mut ils);
                Block::Plain(ils)
            }
            Block::Plain(mut ils) => {
                notes(&mut ils);
                Block::Para(ils)
            }
            b => b,
        };
    }
}

fn unexpected(s: &str, at: usize) -> String {
    match s[at..].chars().next() {
        Some(c) => format!("{c:?}"),
        None => "end of input".into(),
    }
}

fn build(table_attributes: Attributes, mut caption: Vec<Block>, rows: Vec<Vec<RawCell>>) -> Block {
    let span =
        |c: &RawCell, key: &str| c.attributes.iter().find(|(k, _)| k == key).and_then(|(_, v)| v.parse::<usize>().ok());
    let align = |c: &RawCell| match c.attributes.iter().find(|(k, _)| k == "align").map(|(_, v)| v.as_str()) {
        Some("left") => Alignment::AlignLeft,
        Some("right") => Alignment::AlignRight,
        Some("center") => Alignment::AlignCenter,
        _ => Alignment::AlignDefault,
    };
    let mut columns: Vec<(Alignment, Option<f64>)> = Vec::new();
    for c in &rows[0] {
        let n = span(c, "colspan").unwrap_or(1);
        columns.extend(std::iter::repeat_n((align(c), width(&c.attributes)), n.min(1000)));
    }
    let total = width(&table_attributes).unwrap_or(1.0);
    let given: f64 = columns.iter().filter_map(|c| c.1).map(|w| w * total).sum();
    let others = columns.iter().filter(|c| c.1.is_none()).count();
    let any = columns.iter().any(|c| c.1.is_some());
    let specs = columns
        .iter()
        .map(|(a, w)| {
            let w = match w {
                Some(w) => ColWidth::ColWidth(w * total),
                None if any => ColWidth::ColWidth((total - given) / others as f64),
                None => ColWidth::ColWidthDefault,
            };
            ColSpec(*a, w)
        })
        .collect();
    let simple = |c: &RawCell| is_simple(&c.blocks);
    let shown = |cells: &Vec<RawCell>| {
        let mut used = 0;
        cells
            .iter()
            .take_while(|c| {
                used += span(c, "colspan").unwrap_or(1);
                used <= columns.len()
            })
            .all(simple)
    };
    let all_simple = is_simple(&caption) && rows.iter().all(shown);
    if all_simple {
        // Only the notes change.
        swap_paragraphs(&mut caption);
        caption.iter_mut().for_each(|b| {
            if let Block::Para(ils) = b {
                *b = Block::Plain(std::mem::take(ils));
            }
        });
    }
    let has_head = rows[0].first().is_some_and(|c| c.head);
    let mut rows = rows.into_iter().map(|cells| {
        let cells = cells.into_iter().map(|c| {
            let (a, rs, cs) = (align(&c), span(&c, "rowspan").unwrap_or(1), span(&c, "colspan").unwrap_or(1));
            let mut attr = Attr::empty();
            for (k, v) in c.attributes {
                match k.as_str() {
                    "id" => attr.0 = v,
                    "class" => attr.1 = v.split_whitespace().map(str::to_string).collect(),
                    "align" | "rowspan" | "colspan" => {}
                    _ => attr.2.push((k, v)),
                }
            }
            let mut blocks = c.blocks;
            if all_simple {
                swap_paragraphs(&mut blocks);
            }
            Cell(attr, a, rs.max(1) as i64, cs.max(1) as i64, blocks)
        });
        row(cells.collect())
    });
    let head = has_head.then(|| rows.next()).flatten().into_iter().collect();
    let mut table = builder::simple_table(specs, head, rows.collect());
    if let Block::Table(_, c, ..) = &mut table {
        c.1 = caption;
    }
    table
}
