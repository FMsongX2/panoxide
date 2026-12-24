//! Simple, multiline, pipe and grid tables with captions.

use crate::attr::parse_attributes;
use crate::parser::{blank_at, is_blank, line_at, Context, Parser};
use panoxide_core::ast::*;
use panoxide_core::builder::{self, simple_cell, trim_inlines};
use panoxide_core::ext::*;
use panoxide_core::gridtable;
use panoxide_layout::real_length;

type Blocks = Vec<Block>;
type Cells = Vec<Blocks>;

/// A parsed table without its caption.
struct Table {
    specs: Vec<ColSpec>,
    head: Vec<Row>,
    body: Vec<Row>,
    foot: Vec<Row>,
}

/// Start and length, in display columns, of a run of dashes.
type Span = (usize, usize);

impl<'s> Parser<'s, '_, '_> {
    /// A table with an optional caption before or after it.
    pub fn table(&mut self) -> Option<Block> {
        let has_any = [SIMPLE_TABLES, MULTILINE_TABLES, PIPE_TABLES, GRID_TABLES].iter().any(|e| self.has(*e));
        if !has_any {
            return None;
        }
        self.attempt(|p| {
            // A line that looks like a caption cannot be a header.
            let mut caption = if p.starts_caption(p.pos) { Some(p.caption_before()?) } else { None };
            let mut table = p.table_body()?;
            normalize_widths(&mut table.specs);
            if caption.is_none() {
                caption = p.caption_after();
            }
            let (attr, caption) = caption.unwrap_or_default();
            let blocks = if caption.is_empty() { Vec::new() } else { vec![Block::Plain(caption)] };
            Some(builder::table(
                attr,
                Caption(None, blocks),
                table.specs,
                TableHead(Attr::empty(), table.head),
                vec![TableBody(Attr::empty(), 0, Vec::new(), table.body)],
                TableFoot(Attr::empty(), table.foot),
            ))
        })
    }

    /// Whether the next line is an underline of columns indented less than code.
    pub fn table_under_indented_line(&self) -> bool {
        let next = self.pos + self.line().len() + 1;
        next < self.src.len() && {
            let line = line_at(self.src, next);
            dashes(line).is_some_and(|d| d[0].0 <= 3)
        }
    }

    /// Whether a caption followed by a table is at the current position.
    pub fn table_with_caption(&mut self) -> bool {
        self.starts_caption(self.pos) && self.caption_before().is_some() && self.table_body().is_some()
    }

    /// `| a` starts either a pipe table or a line block.
    pub fn pipe_table_or_line_block(&mut self) -> Option<Block> {
        self.table().or_else(|| self.line_block())
    }

    fn starts_caption(&self, pos: usize) -> bool {
        self.has(TABLE_CAPTIONS) && caption_text(line_at(self.src, pos)).is_some()
    }

    /// A caption paragraph at the current position.
    fn caption(&mut self) -> Option<(Attr, Vec<Inline>)> {
        let first = caption_text(self.line())?;
        let start = self.pos;
        let mut text = first.trim_start().to_string();
        self.next_line();
        while !self.no_line() && !is_blank(self.line()) && !self.div_fence_interrupts(self.pos) {
            text.push('\n');
            text.push_str(self.line());
            self.next_line();
        }
        let ctx = Context { inline_only: true, ..Context::default() };
        let mut p = Parser::new(text.trim_end(), self.st, ctx);
        let mut inlines = Vec::new();
        let mut attr = Attr::empty();
        // Attributes at the end of a line end the caption.
        let ends = |p: &Parser| {
            let (_, n) = parse_attributes(p.rest()).filter(|_| p.byte(0) == b'{')?;
            blank_at(p.src, p.pos + n).then_some(())
        };
        let attributes = p.has(TABLE_ATTRIBUTES);
        if p.inlines_until(&mut inlines, |p| attributes && ends(p).is_some()) {
            attr = parse_attributes(p.rest())?.0;
            let lines = 1 + p.src[..p.pos].matches('\n').count();
            self.pos = start;
            for _ in 0..lines {
                self.next_line();
            }
        }
        trim_inlines(&mut inlines);
        Some((attr, inlines))
    }

    /// A caption that is followed by a table.
    fn caption_before(&mut self) -> Option<(Attr, Vec<Inline>)> {
        // Check that a table follows before parsing the caption.
        let mut i = self.pos;
        while i < self.src.len() && !blank_at(self.src, i) {
            i += line_at(self.src, i).len() + 1;
        }
        while i < self.src.len() && blank_at(self.src, i) {
            i += line_at(self.src, i).len() + 1;
        }
        if i >= self.src.len() || !self.may_start_table(i) {
            return None;
        }
        let c = self.caption()?;
        self.skip_blank_lines();
        Some(c)
    }

    fn caption_after(&mut self) -> Option<(Attr, Vec<Inline>)> {
        self.attempt(|p| {
            p.skip_blank_lines();
            if p.no_line() || !p.starts_caption(p.pos) {
                return None;
            }
            p.caption()
        })
    }

    /// Cheap test for the first lines of any table.
    fn may_start_table(&self, pos: usize) -> bool {
        let first = line_at(self.src, pos);
        let next = pos + first.len() + 1;
        let second = if next < self.src.len() { line_at(self.src, next) } else { "" };
        dashes(first).is_some()
            || dashes(second).is_some()
            || first.trim_start().starts_with("+-")
            || first.trim_start().starts_with("+:")
            || pipe_columns(second).is_some()
    }

    fn table_body(&mut self) -> Option<Table> {
        if self.no_line() || !self.may_start_table(self.pos) {
            return None;
        }
        if self.has(PIPE_TABLES) {
            if let Some(t) = self.attempt(|p| p.pipe_table()) {
                return Some(t);
            }
        }
        if self.has(MULTILINE_TABLES) {
            if let Some(t) =
                self.attempt(|p| p.multiline_table(true)).or_else(|| self.attempt(|p| p.multiline_table(false)))
            {
                return Some(t);
            }
        }
        if self.has(SIMPLE_TABLES) {
            let t = self.attempt(|p| p.simple_table(false)).or_else(|| self.attempt(|p| p.simple_table(true)));
            if let Some(t) = t {
                return Some(t);
            }
        }
        if self.has(GRID_TABLES) {
            return self.attempt(|p| p.grid_table());
        }
        None
    }

    fn inline_cell(&mut self, text: &str) -> Blocks {
        let mut blocks = self.pipe_cell(text);
        if let Some(Block::Plain(v)) = blocks.first_mut() {
            trim_inlines(v);
        }
        blocks.retain(|b| !matches!(b, Block::Plain(v) if v.is_empty()));
        blocks
    }

    /// Unlike in other tables, spaces before a block-level tag, which ends the
    /// cell, are kept.
    fn pipe_cell(&mut self, text: &str) -> Blocks {
        let space = [' ', '\t', '\n'];
        let v = self.sub_inlines(text.trim_start_matches(space).trim_end_matches([' ', '\t']));
        if v.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(v)]
        }
    }

    fn inline_row(&mut self, line: &str, spans: &[Span]) -> Row {
        row(split_columns(line, spans).into_iter().map(|c| self.inline_cell(c)).collect())
    }

    // ------------------------------------------------------------ simple tables

    /// `has_head` is only needed if the header consists of dashes itself.
    fn simple_table(&mut self, has_head: bool) -> Option<Table> {
        let first = self.line();
        let (spans, head, widths_from) = match dashes(first).filter(|_| !has_head) {
            Some(spans) => {
                self.next_line();
                (spans, None, self.line())
            }
            None => {
                if is_blank(first) {
                    return None;
                }
                self.next_line();
                let spans = dashes(self.line())?;
                self.next_line();
                (spans, Some(first), first)
            }
        };
        if self.no_line() || is_blank(self.line()) || spans[0].0 > 3 {
            return None;
        }
        let specs =
            alignments(&[widths_from], &spans).into_iter().map(|a| ColSpec(a, ColWidth::ColWidthDefault)).collect();
        let start = self.pos;
        let mut closed = false;
        let mut lines = Vec::new();
        while !self.no_line() && !is_blank(self.line()) && !self.div_fence_interrupts(self.pos) {
            let line = self.line();
            self.next_line();
            if dashes(line).is_some() {
                closed = true;
                break;
            }
            lines.push(line);
        }
        if head.is_none() && !closed || lines.is_empty() || self.pos == start {
            return None;
        }
        let head = head.map(|h| self.inline_row(h, &spans));
        let body = lines.into_iter().map(|l| self.inline_row(l, &spans)).collect();
        Some(Table { specs, head: head.into_iter().filter(|r| !empty_row(r)).collect(), body, foot: Vec::new() })
    }

    // ------------------------------------------------------------ multiline tables

    fn multiline_table(&mut self, has_head: bool) -> Option<Table> {
        let first = self.line();
        let border = dashes(first)?;
        // The last column includes the spaces behind it.
        let mut trailing = first.len() - first.trim_end().len();
        self.next_line();
        let mut head_lines = Vec::new();
        let spans = if has_head {
            // Header lines, then the line with the columns.
            loop {
                if self.no_line() || head_lines.is_empty() && is_blank(self.line()) {
                    return None;
                }
                let line = self.line();
                self.next_line();
                if let Some(spans) = dashes(line) {
                    trailing = line.len() - line.trim_end().len();
                    break spans;
                }
                head_lines.push(line);
            }
        } else {
            border
        };
        if has_head && head_lines.is_empty() {
            return None;
        }
        if self.no_line() || is_blank(self.line()) {
            return None;
        }
        let mut rows: Vec<Vec<&str>> = vec![Vec::new()];
        let mut blanks = 0;
        loop {
            if self.no_line() {
                return None;
            }
            let line = self.line();
            self.next_line();
            if is_blank(line) {
                blanks += 1;
                if rows.last().is_some_and(|r| !r.is_empty()) {
                    rows.push(Vec::new());
                }
                continue;
            }
            if dashes(line).is_some() {
                break;
            }
            rows.last_mut()?.push(line);
        }
        if rows.last().is_some_and(Vec::is_empty) {
            rows.pop();
        }
        if rows.is_empty() || !has_head && blanks == 0 && self.has(SIMPLE_TABLES) {
            return None;
        }
        let aligned = if has_head { alignments(&head_lines, &spans) } else { alignments(&rows[0][..1], &spans) };
        let columns = self.st.opts.columns;
        let widths = relative_widths(&spans, trailing, columns);
        let specs = aligned.into_iter().zip(widths).map(|(a, w)| ColSpec(a, ColWidth::ColWidth(w))).collect();
        let head = if has_head { vec![self.multiline_head(&head_lines, &spans)] } else { Vec::new() };
        let body = rows.iter().map(|r| self.multiline_row(r, &spans)).collect();
        Some(Table { specs, head, body, foot: Vec::new() })
    }

    fn multiline_row(&mut self, lines: &[&str], spans: &[Span]) -> Row {
        let mut texts = vec![String::new(); spans.len()];
        for line in lines {
            for (t, c) in texts.iter_mut().zip(split_columns(line, spans)) {
                t.push_str(c.trim_end());
                t.push('\n');
            }
        }
        row(texts.iter().map(|t| self.lines_cell(t)).collect())
    }

    /// Like [`Self::inline_cell`] for text consisting of lines, where a final
    /// backslash is a line break.
    fn lines_cell(&mut self, text: &str) -> Blocks {
        let trimmed = text.trim_matches([' ', '\t', '\n']);
        if trimmed.ends_with('\\') {
            self.inline_cell(&format!("{trimmed}\n"))
        } else {
            self.inline_cell(trimmed)
        }
    }

    /// Only the first paragraph of each header cell counts.
    fn multiline_head(&mut self, lines: &[&str], spans: &[Span]) -> Row {
        let mut texts = vec![String::new(); spans.len()];
        let mut done = vec![false; spans.len()];
        for line in lines {
            for ((t, done), c) in texts.iter_mut().zip(&mut done).zip(split_columns(line, spans)) {
                *done |= !t.is_empty() && is_blank(c);
                if !*done && !is_blank(c) {
                    t.push_str(c.trim_end());
                    t.push('\n');
                }
            }
        }
        row(texts.iter().map(|t| self.inline_cell(t)).collect())
    }

    /// Parses the text of a cell as blocks.
    fn block_cell(&mut self, text: &str) -> Blocks {
        // The space behind the border is not part of the text.
        let lines = || text.split('\n');
        let spaced = lines().all(|l| l.starts_with(' ') || is_blank(l));
        let mut text =
            lines().map(|l| if spaced { l.get(1..).unwrap_or("") } else { l }).collect::<Vec<_>>().join("\n");
        text.push_str("\n\n");
        {
            let line = self.line_number(self.pos);
            self.sub_blocks(&text, Context::default(), line)
        }
    }

    // ------------------------------------------------------------ pipe tables

    fn pipe_table(&mut self) -> Option<Table> {
        // The bar may not be escaped or inside code.
        if !self.line().contains('|') {
            return None;
        }
        let header = self.pipe_cells()?;
        if self.no_line() {
            return None;
        }
        let columns = pipe_columns(self.line())?;
        self.next_line();
        let n = columns.len();
        let mut widest = columns.iter().map(|c| c.1).sum::<usize>().max(cells_width(&header, n));
        let head = self.pipe_row(header, n);
        let mut body = Vec::new();
        while !self.no_line() && !is_blank(self.line()) {
            let Some(cells) = self.attempt(|p| p.pipe_cells()) else { break };
            widest = widest.max(cells_width(&cells, n));
            body.push(self.pipe_row(cells, n));
        }
        let total: usize = columns.iter().map(|c| c.1).sum();
        let relative = widest + n + 1 > self.st.opts.columns;
        let specs = columns
            .iter()
            .map(|(a, w)| {
                ColSpec(
                    *a,
                    if relative { ColWidth::ColWidth(*w as f64 / total as f64) } else { ColWidth::ColWidthDefault },
                )
            })
            .collect();
        let head = if empty_row(&head) { Vec::new() } else { vec![head] };
        Some(Table { specs, head, body, foot: Vec::new() })
    }

    /// Reads the cells of a pipe table's row. Bars inside code, math, comments and escapes do not count; code
    /// and the like may extend the row over several lines.
    fn pipe_cells(&mut self) -> Option<Vec<&'s str>> {
        let src = self.src;
        let b = src.as_bytes();
        let mut i = self.pos + self.line().len() - self.line().trim_start_matches([' ', '\t']).len();
        let mut found = b.get(i) == Some(&b'|');
        if found {
            i += 1;
        }
        let mut cells = Vec::new();
        let mut start = i;
        while i < b.len() && b[i] != b'\n' {
            match b[i] {
                b'|' => {
                    cells.push(&src[start..i]);
                    start = i + 1;
                    found = true;
                }
                b'\\' => match self.escaped_char(i) {
                    Some(c) => i += c.len_utf8(),
                    None if self.has(RAW_TEX) => {
                        if let Some(end) = self.tex_inline_end(i) {
                            i = end;
                            continue;
                        }
                    }
                    None => {}
                },
                b'`' => {
                    let n = b[i..].iter().take_while(|c| **c == b'`').count();
                    i = self.code_end(i + n, n).unwrap_or(i + 1);
                    continue;
                }
                b'$' if self.has(TEX_MATH_DOLLARS) => {
                    if let Some((e, ..)) = self.dollar_math_at(i) {
                        i = e;
                        continue;
                    }
                }
                b'<' if self.has(RAW_HTML) => {
                    if let Some(t) = self.tag_at(i) {
                        i += t.text.len();
                        continue;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        let end = i.min(b.len());
        let rest = &src[start.min(end)..end];
        if !is_blank(rest) || cells.is_empty() {
            cells.push(rest);
        }
        self.pos = (end + 1).min(src.len());
        found.then_some(cells)
    }

    fn pipe_row(&mut self, cells: Vec<&str>, columns: usize) -> Row {
        let mut cells: Cells = cells.into_iter().take(columns).map(|c| self.pipe_cell(c)).collect();
        cells.resize_with(columns, Vec::new);
        row(cells)
    }

    // ------------------------------------------------------------ grid tables

    fn grid_table(&mut self) -> Option<Table> {
        let lead = self.line().len() - self.line().trim_start_matches(' ').len();
        if lead > 3 {
            return None;
        }
        let mut lines = Vec::new();
        let mut i = self.pos;
        while i < self.src.len() {
            let line = line_at(self.src, i);
            let t = line.get(lead..).unwrap_or("").trim_end();
            if self.open_line(i) || !t.starts_with(['+', '|']) || !line[..lead].bytes().all(|b| b == b' ') {
                break;
            }
            lines.push(t);
            i += line.len() + 1;
        }
        let (grid, used) = gridtable::parse(&lines)?;
        let specs = grid.col_specs(self.st.opts.columns);
        let mut rows: Vec<Cells> = Vec::new();
        for r in &grid.rows {
            let cells = r.iter().map(|c| {
                let text: Vec<&str> = c.lines.iter().map(|l| l.trim_end()).collect();
                self.block_cell(&text.join("\n"))
            });
            rows.push(cells.collect());
        }
        let rows = plain_cells(rows);
        for _ in 0..used {
            self.next_line();
        }
        let mut out: Vec<Row> = Vec::new();
        for (cells, spec) in rows.into_iter().zip(&grid.rows) {
            let cells = cells
                .into_iter()
                .zip(spec)
                .map(|(b, c)| Cell(Attr::empty(), Alignment::AlignDefault, c.row_span as i64, c.col_span as i64, b))
                .collect();
            out.push(Row(Attr::empty(), cells));
        }
        let foot = out.split_off(grid.foot_start.min(out.len()));
        let body = out.split_off(grid.head_rows.min(out.len()));
        // A `===` line right below the border does not make a header.
        if matches!(&out[..], [r] if empty_row(r) && r.1.iter().all(|c| c.3 == 1)) {
            out.clear();
        }
        Some(Table { specs, head: out, body, foot })
    }
}

fn row(cells: Cells) -> Row {
    Row(Attr::empty(), cells.into_iter().map(simple_cell).collect())
}

fn empty_row(r: &Row) -> bool {
    r.1.iter().all(|c| c.4.is_empty())
}

/// Makes the cells plain when every one holds at most one paragraph.
fn plain_cells(mut rows: Vec<Cells>) -> Vec<Cells> {
    let simple = rows.iter().flatten().all(|c| matches!(c.as_slice(), [] | [Block::Para(_) | Block::Plain(_)]));
    if simple {
        for b in rows.iter_mut().flatten().flatten() {
            if let Block::Para(v) = b {
                *b = Block::Plain(std::mem::take(v));
            }
        }
    }
    rows
}

/// The text after `:` or `Table:` at the start of a caption.
fn caption_text(line: &str) -> Option<&str> {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return None;
    }
    if let Some(rest) = t.strip_prefix(':') {
        // Punctuation, but not symbols like `<`, rules out a caption.
        let mark = |c: char| {
            c.is_ascii_punctuation() && !"$+<=>^`|~".contains(c)
                || matches!(c as u32, 0xA1 | 0xA7 | 0xAB | 0xB6 | 0xB7 | 0xBB | 0xBF | 0x2010..=0x2027 | 0x2030..=0x205E)
                || matches!(c as u32, 0x3001..=0x3003 | 0x3008..=0x3011 | 0x3014..=0x301F | 0xFF01..=0xFF0F | 0xFF1A..=0xFF20)
        };
        return (!rest.starts_with(mark)).then_some(rest);
    }
    t.strip_prefix("Table:").or_else(|| t.strip_prefix("table:"))
}

/// Runs of dashes separated by spaces, or `None` for other lines.
fn dashes(line: &str) -> Option<Vec<Span>> {
    let t = line.trim_end_matches([' ', '\t']);
    if t.starts_with("    ")
        || !t.trim_start_matches(' ').starts_with('-')
        || !t.bytes().all(|b| matches!(b, b'-' | b' '))
    {
        return None;
    }
    let mut out = Vec::new();
    let mut i = 0;
    for part in t.split(' ') {
        if !part.is_empty() {
            out.push((i, part.len()));
        }
        i += part.len() + 1;
    }
    Some(out)
}

/// Splits a line at the starts of the columns; the last one takes the rest.
fn split_columns<'a>(line: &'a str, spans: &[Span]) -> Vec<&'a str> {
    let mut cuts = Vec::with_capacity(spans.len() + 1);
    let mut col = 0;
    let mut next = 0;
    for (i, c) in line.char_indices() {
        while next < spans.len() && col >= spans[next].0 {
            cuts.push(i);
            next += 1;
        }
        col += panoxide_layout::char_width(c);
    }
    cuts.resize(spans.len() + 1, line.len());
    cuts.windows(2).map(|w| &line[w[0]..w[1]]).collect()
}

/// Alignment of each column from the position of the shortest text over the dashes.
fn alignments(lines: &[&str], spans: &[Span]) -> Vec<Alignment> {
    let split: Vec<Vec<&str>> = lines.iter().map(|l| split_columns(l, spans)).collect();
    (0..spans.len())
        .map(|i| {
            let texts = split.iter().map(|l| l[i].trim_end()).filter(|t| !t.is_empty());
            let Some(text) = texts.min_by_key(|t| real_length(t)) else { return Alignment::AlignDefault };
            let left = text.starts_with(' ');
            let right = real_length(text) < spans[i].1;
            match (left, right) {
                (true, false) => Alignment::AlignRight,
                (false, true) => Alignment::AlignLeft,
                (true, true) => Alignment::AlignCenter,
                (false, false) => Alignment::AlignDefault,
            }
        })
        .collect()
}

/// Scales the widths of the columns so that they do not exceed 1 in total.
fn normalize_widths(specs: &mut [ColSpec]) {
    let width = |s: &ColSpec| if let ColWidth::ColWidth(w) = s.1 { w } else { 0.0 };
    let total: f64 = specs.iter().map(width).sum();
    if total > 1.0 {
        for s in specs {
            if let ColWidth::ColWidth(w) = &mut s.1 {
                *w /= total;
            }
        }
    }
}

/// Column widths relative to the line width.
fn relative_widths(spans: &[Span], trailing: usize, columns: usize) -> Vec<f64> {
    let mut widths: Vec<usize> = spans.windows(2).map(|w| w[1].0 - w[0].0).collect();
    if let Some(last) = spans.last() {
        // The last column has no gap behind it; up to two columns are made up for.
        let own = last.1 + trailing + 1;
        widths.push(widths.last().copied().filter(|w| *w > own && *w <= own + 2).unwrap_or(own));
    }
    let total: usize = widths.iter().sum();
    let scale = total.max(columns) as f64;
    widths.into_iter().map(|w| w as f64 / scale).collect()
}

/// Width of the first `n` cells of a row of a pipe table.
fn cells_width(cells: &[&str], n: usize) -> usize {
    cells.iter().take(n).flat_map(|c| c.split(['\n', '\t'])).map(real_length).sum()
}

/// Alignment and number of dashes of each column of a pipe table separator.
fn pipe_columns(line: &str) -> Option<Vec<(Alignment, usize)>> {
    let t = line.trim_matches([' ', '\t']);
    if line.starts_with("    ")
        || !t.bytes().all(|b| matches!(b, b'|' | b'-' | b':' | b'+' | b' ' | b'\t'))
        || !t.contains('-')
    {
        return None;
    }
    let bar = t.starts_with('|') || t.ends_with('|') || t.contains(['|', '+']);
    if !bar {
        return None;
    }
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split(['|', '+'])
        .map(|c| {
            let c = c.trim_matches([' ', '\t']);
            let left = c.starts_with(':');
            let d = c.strip_prefix(':').unwrap_or(c);
            let right = d.ends_with(':');
            let d = d.strip_suffix(':').unwrap_or(d);
            if d.is_empty() || !d.bytes().all(|b| b == b'-') {
                return None;
            }
            let align = match (left, right) {
                (true, true) => Alignment::AlignCenter,
                (true, false) => Alignment::AlignLeft,
                (false, true) => Alignment::AlignRight,
                (false, false) => Alignment::AlignDefault,
            };
            Some((align, c.len()))
        })
        .collect()
}
