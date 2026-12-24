//! `tabular` and its relatives.

use crate::block::Blocks;
use crate::macros::{sym, thaw};
use crate::parser::{P, R};
use crate::token::{untokenize, Kind, Tok};
use panoxide_core::ast::*;
use panoxide_core::builder;

struct Column {
    align: Alignment,
    width: ColWidth,
    /// Tokens inserted before and after every cell (`>{...}` and `<{...}`).
    before: Vec<Tok>,
    after: Vec<Tok>,
}

/// Rules and longtable markers: one after the first row makes it the header.
const RULES: &[&str] = &["hline", "toprule", "midrule", "bottomrule", "cmidrule", "cline", "endhead", "endfirsthead"];

impl P<'_> {
    /// A table environment, after `\begin{name}`.
    pub fn tabular(&mut self, name: &str, out: &mut Blocks) -> R<()> {
        if matches!(name, "tabular*" | "tabularx" | "supertabular*") {
            self.skip_ws()?;
            self.braced()?;
        }
        self.skip_ws()?;
        self.skip_opts()?;
        self.skip_ws()?;
        let spec = self.braced()?;
        let Some(columns) = parse_columns(&spec) else { return self.fail() };
        if columns.is_empty() {
            return self.fail();
        }
        let long = name == "longtable";
        let outer = long.then(|| (self.st.caption.take(), self.st.last_label.take()));
        self.skip_all_ws()?;
        if self.peek()?.is_some_and(|t| t.is_ctrl("caption")) {
            self.next()?;
            self.caption()?;
            self.skip_all_ws()?;
        }
        if self.peek()?.is_some_and(|t| t.is_ctrl("label")) {
            self.next()?;
            self.braced_text()?;
            self.skip_all_ws()?;
        }
        if self.at_row_end()? {
            self.row_end()?;
        }
        self.rules()?;
        let mut rows: Vec<Vec<Cell>> = Vec::new();
        let mut has_head = false;
        let in_figure = std::mem::take(&mut self.st.in_figure);
        let in_item = std::mem::take(&mut self.st.in_list_item);
        self.group(|p| {
            let saved = p.enter_group();
            while !p.at_table_end(name)? {
                let row = p.row(name, &columns)?;
                rows.push(row);
                if !p.at_row_end()? {
                    break;
                }
                p.row_end()?;
                let ruled = p.rules()?;
                has_head |= ruled && rows.len() == 1;
            }
            p.leave_group(saved);
            p.end_environment(name)
        })?;
        self.st.in_figure = in_figure;
        self.st.in_list_item = in_item;
        // Cells become `Plain` only if all of them are simple.
        if rows.iter().flatten().all(|c| matches!(c.4.as_slice(), [] | [Block::Para(_)])) {
            for c in rows.iter_mut().flatten() {
                if let Some(Block::Para(v)) = c.4.first_mut() {
                    c.4 = vec![Block::Plain(std::mem::take(v))];
                }
            }
        }
        let body = has_head as usize;
        drop_covered(&mut rows[..body], columns.len());
        drop_covered(&mut rows[body..], columns.len());
        let mut rows: Vec<Row> = rows.into_iter().map(|c| Row(Attr::empty(), c)).collect();
        let head = if has_head { vec![rows.remove(0)] } else { Vec::new() };
        let table = builder::table(
            Attr::empty(),
            Caption::default(),
            columns.iter().map(|c| ColSpec(c.align, c.width)).collect(),
            TableHead(Attr::empty(), head),
            vec![TableBody(Attr::empty(), 0, vec![], rows)],
            TableFoot(Attr::empty(), vec![]),
        );
        let mut blocks = vec![table];
        if let Some(outer) = outer {
            if self.st.caption.is_some() || self.st.last_label.is_some() {
                let caption = self.last_caption();
                let label = self.st.last_label.take();
                self.finish_tables(&mut blocks, caption, label.as_deref());
            }
            (self.st.caption, self.st.last_label) = outer;
        }
        out.append(&mut blocks);
        Ok(())
    }

    fn at_row_end(&mut self) -> R<bool> {
        Ok(self.peek()?.is_some_and(|t| t.is_ctrl("\\") || t.is_ctrl("tabularnewline")))
    }

    fn row_end(&mut self) -> R<()> {
        self.next()?;
        self.bracketed()?;
        self.skip_all_ws()
    }

    fn at_table_end(&mut self, name: &str) -> R<bool> {
        self.skip_all_ws()?;
        if self.peek()?.is_none() {
            return self.fail();
        }
        Ok(self.raw_top().is_some_and(|t| t.is_ctrl("end")) && self.raw_env_name(1).is_some_and(|(n, _)| n == name))
    }

    /// Skips rules between rows; returns whether there were any.
    fn rules(&mut self) -> R<bool> {
        let mut any = false;
        loop {
            self.skip_all_ws()?;
            let Some(t) = self.peek()? else { return Ok(any) };
            if t.kind != Kind::Ctrl || !RULES.contains(&t.name()) {
                return Ok(any);
            }
            any = true;
            self.next()?;
            self.bracketed()?;
            if self.peek_sym('(')? {
                self.attempt(|p| {
                    while let Some(t) = p.next()? {
                        if t.is_sym(')') {
                            return Ok(());
                        }
                        if t.is_blank() || t.is_sym('{') {
                            break;
                        }
                    }
                    p.fail()
                })?;
            }
        }
    }

    fn row(&mut self, name: &str, columns: &[Column]) -> R<Vec<Cell>> {
        let mut cells = Vec::new();
        loop {
            let mut toks = self.cell_tokens(name)?;
            if let Some(c) = columns.get(cells.len()) {
                if !c.before.is_empty() || !c.after.is_empty() {
                    let lead = if cells.is_empty() { toks.iter().take_while(|t| t.is_blank()).count() } else { 0 };
                    toks.splice(..lead, c.before.iter().cloned());
                    toks.extend(c.after.iter().cloned());
                }
            }
            let cell = self.cell(toks)?;
            let more = self.peek_sym('&')?;
            if cells.len() < columns.len() {
                cells.push(cell);
            } else if more || !cell.4.is_empty() {
                return self.fail();
            }
            if !more {
                // Missing cells still get what their column adds.
                let decorated = |c: &Column| !c.before.is_empty() || !c.after.is_empty();
                let end = columns.iter().rposition(decorated).map_or(0, |i| i + 1);
                for c in columns[..end].iter().skip(cells.len()) {
                    let toks = c.before.iter().chain(&c.after).cloned().collect();
                    cells.push(self.cell(toks)?);
                }
                return Ok(cells);
            }
            self.next()?;
        }
    }

    /// The tokens of a cell. Environments, math and verbatim text are kept
    /// whole; braces are not.
    fn cell_tokens(&mut self, name: &str) -> R<Vec<Tok>> {
        let mut out = Vec::new();
        let mut depth = 0;
        let mut begins = Vec::new();
        loop {
            if self.peek()?.is_none() {
                self.open_environments.extend(begins);
                return self.fail();
            }
            let left = self.remaining();
            let Some(t) = self.peek()? else { return self.fail() };
            match t.kind {
                Kind::Symbol if depth == 0 && t.is_sym('&') => return Ok(out),
                Kind::Symbol if t.is_sym('$') => {
                    let old = std::mem::replace(&mut self.st.in_math, true);
                    self.math_tokens(&mut out)?;
                    self.st.in_math = old;
                    continue;
                }
                Kind::Ctrl => match t.name() {
                    "\\" | "tabularnewline" if depth == 0 => return Ok(out),
                    "begin" => {
                        depth += 1;
                        begins.push(left);
                    }
                    "end" if depth == 0 => {
                        return if self.raw_env_name(1).is_some_and(|(n, _)| n == name) {
                            Ok(out)
                        } else {
                            self.fail()
                        };
                    }
                    "end" => {
                        depth -= 1;
                        begins.pop();
                    }
                    "parbox" => {
                        out.extend(self.next()?);
                        if let Some(o) = self.bracketed()? {
                            out.push(sym('['));
                            out.extend(o);
                            out.push(sym(']'));
                        }
                        for _ in 0..2 {
                            self.skip_ws()?;
                            if self.peek_sym('{')? {
                                out.push(sym('{'));
                                out.extend(self.braced()?);
                                out.push(sym('}'));
                            }
                        }
                        continue;
                    }
                    "verb" | "Verb" | "lstinline" => {
                        self.verb_tokens(&mut out)?;
                        continue;
                    }
                    name if depth > 0 && crate::macros::is_definition(name) => {
                        // The command being defined is not expanded; outside
                        // of environments pandoc does expand it.
                        self.unexpanded(|p| {
                            out.extend(p.next()?);
                            while p.raw_top().is_some_and(|t| t.is_blank() || t.is_sym('*') || t.is_sym('{')) {
                                out.extend(p.next()?);
                            }
                            if p.raw_top().is_some_and(|t| t.kind == Kind::Ctrl) {
                                out.extend(p.next()?);
                            }
                            Ok(())
                        })?;
                        continue;
                    }
                    _ => {}
                },
                _ => {}
            }
            out.extend(self.next()?);
        }
    }

    fn math_tokens(&mut self, out: &mut Vec<Tok>) -> R<()> {
        out.extend(self.next()?);
        let double = self.peek_sym('$')?;
        if double {
            out.extend(self.next()?);
        }
        let mut single = false;
        let toks = self.attempt(|p| {
            let mut toks = Vec::new();
            loop {
                let Some(t) = p.next()? else { return p.fail() };
                let end = t.is_sym('$');
                toks.push(t);
                if end && double {
                    single = !p.peek_sym('$')?;
                    if single {
                        return p.fail();
                    }
                    toks.extend(p.next()?);
                }
                if end {
                    return Ok(toks);
                }
            }
        })?;
        match toks {
            Some(mut toks) => out.append(&mut toks),
            // `$$` without an end is empty math.
            None if double && !single => {}
            None => return self.fail(),
        }
        Ok(())
    }

    fn verb_tokens(&mut self, out: &mut Vec<Tok>) -> R<()> {
        self.unexpanded(|p| {
            out.extend(p.next()?);
            if p.raw_top().is_some_and(|t| t.is_sym('*')) {
                out.extend(p.next()?);
            }
            if let Some(o) = p.bracketed()? {
                out.push(sym('['));
                out.extend(o);
                out.push(sym(']'));
            }
            let Some(d) = p.raw_top().map(|t| t.first_char()) else { return p.fail() };
            let Some(text) = p.verbatim_delimited()? else { return p.fail() };
            let close = if d == '{' { '}' } else { d };
            out.extend(crate::token::tokenize(&format!("{d}{text}{close}")));
            Ok(())
        })
    }

    fn cell(&mut self, mut toks: Vec<Tok>) -> R<Cell> {
        if self.renamed {
            thaw(&mut toks);
        }
        let mut cell = builder::simple_cell(Vec::new());
        if toks.iter().all(Tok::is_blank) {
            return Ok(cell);
        }
        let old = std::mem::replace(&mut self.st.in_cell, true);
        self.push_back(Tok::new(Kind::End, ""));
        self.push_all(toks.into_iter());
        self.skip_all_ws()?;
        if self.peek()?.is_some_and(|t| t.is_ctrl("multicolumn")) {
            self.multicolumn(&mut cell)?;
        } else if self.peek()?.is_some_and(|t| t.is_ctrl("multirow")) {
            if self.multirow(&mut cell)?.is_none() {
                return self.fail();
            }
        } else if let Some(v) = self.attempt(|p| {
            let mut v = Vec::new();
            p.blocks(&mut v)?;
            Ok(v)
        })? {
            cell.4 = v;
        }
        self.st.in_cell = old;
        self.drop_part();
        Ok(cell)
    }

    /// `\multicolumn{n}{spec}{content}`.
    fn multicolumn(&mut self, cell: &mut Cell) -> R<()> {
        self.next()?;
        let n = self.braced_text()?.trim().parse::<i64>().unwrap_or(1);
        let spec = self.braced()?;
        let Some(align) = cell_alignment(&spec) else { return self.fail() };
        self.expect_sym('{')?;
        if self.peek()?.is_some_and(|t| t.is_ctrl("multirow")) {
            self.multirow(cell)?;
            self.skip_all_ws()?;
        } else {
            self.blocks(&mut cell.4)?;
        }
        self.expect_sym('}')?;
        cell.1 = align;
        cell.3 = n.max(1);
        Ok(())
    }

    /// `\multirow[pos]{n}[bigstruts]{width}[fixup]{content}`.
    fn multirow(&mut self, cell: &mut Cell) -> R<Option<()>> {
        self.next()?;
        self.skip_opts()?;
        if !self.peek_sym('{')? {
            return Ok(None);
        }
        let n = untokenize(&self.braced()?).trim().parse::<i64>().unwrap_or(1);
        // Blanks between the arguments are allowed only before a bracket.
        if self.peek()?.is_some_and(|t| t.kind == Kind::Spaces) && self.before_bracket().is_none() {
            return Ok(None);
        }
        self.skip_opts()?;
        if !self.peek_sym('{')? {
            return Ok(None);
        }
        self.braced()?;
        self.skip_opts()?;
        self.block_arg(&mut cell.4)?;
        cell.2 = n.max(1);
        Ok(Some(()))
    }
}

/// Removes the (usually empty) cells below a cell that spans rows.
fn drop_covered(rows: &mut [Vec<Cell>], width: usize) {
    if rows.iter().flatten().all(|c| c.2 == 1) {
        return;
    }
    let mut hang = vec![0i64; width];
    for row in rows {
        let mut col = 0;
        let mut kept = Vec::with_capacity(row.len());
        for c in std::mem::take(row) {
            let span = c.3.max(1) as usize;
            let end = (col + span).min(width);
            if col < width && hang[col] > 0 {
                hang[col..end].iter_mut().for_each(|h| *h -= 1);
            } else {
                hang[col.min(end)..end].fill(c.2 - 1);
                kept.push(c);
            }
            col = end;
        }
        hang[col..].iter_mut().for_each(|h| *h = (*h - 1).max(0));
        *row = kept;
    }
}

/// Parses a column specification; `None` if it is not understood.
fn parse_columns(spec: &[Tok]) -> Option<Vec<Column>> {
    let mut out = Vec::new();
    columns_into(spec, &mut out, 0)?;
    Some(out)
}

fn columns_into(spec: &[Tok], out: &mut Vec<Column>, depth: u32) -> Option<()> {
    let mut chars: Vec<Tok> = Vec::new();
    for t in spec {
        let mut t = t.clone();
        while t.kind == Kind::Word && t.first_char().len_utf8() < t.text().len() {
            let (a, b) = t.split_at(t.first_char().len_utf8());
            chars.push(a);
            t = b;
        }
        chars.push(t);
    }
    let mut i = 0;
    let mut before: Vec<Tok> = Vec::new();
    while i < chars.len() {
        let t = &chars[i];
        i += 1;
        if t.is_blank() {
            continue;
        }
        let c = if t.text().chars().count() == 1 { t.first_char() } else { return None };
        match c {
            '|' => {}
            '@' => {
                group(&chars, &mut i)?;
            }
            '>' => {
                let g = group(&chars, &mut i)?;
                before.splice(..0, g.iter().cloned());
            }
            '<' => {
                let g = group(&chars, &mut i)?;
                let last = out.last_mut()?;
                last.after.extend(g.iter().cloned());
            }
            '*' => {
                let n = untokenize(argument(&chars, &mut i)?).trim().parse::<usize>().ok()?;
                let sub = argument(&chars, &mut i)?;
                // Rules and stars before the first repeated column are not accepted.
                let rule =
                    sub.iter().find(|t| !t.is_blank()).is_some_and(|t| t.is_sym('|') || t.is_sym('@') || t.is_sym('*'));
                if depth > 4 || n > 1000 || n == 0 || rule {
                    return None;
                }
                for _ in 0..n {
                    let first = out.len();
                    columns_into(sub, out, depth + 1)?;
                    if let Some(c) = out.get_mut(first) {
                        c.before.splice(..0, before.drain(..));
                    }
                    if out.len() > 10_000 {
                        return None;
                    }
                }
            }
            'l' | 'c' | 'r' | 'X' | 'p' | 'm' | 'b' => {
                let mut width = ColWidth::ColWidthDefault;
                if matches!(c, 'p' | 'm' | 'b') {
                    if !chars.get(i)?.is_sym('{') {
                        return None;
                    }
                    if let Some(w) = relative_width(&untokenize(group(&chars, &mut i)?)) {
                        width = ColWidth::ColWidth(w);
                    }
                }
                let align = match c {
                    'c' => Alignment::AlignCenter,
                    'r' => Alignment::AlignRight,
                    _ => Alignment::AlignLeft,
                };
                out.push(Column { align, width, before: std::mem::take(&mut before), after: Vec::new() });
            }
            _ => return None,
        }
    }
    Some(())
}

/// The contents of the `{...}` at position `i`.
/// A group or a single token.
fn argument<'a>(t: &'a [Tok], i: &mut usize) -> Option<&'a [Tok]> {
    while t.get(*i)?.is_blank() {
        *i += 1;
    }
    if t[*i].is_sym('{') {
        return group(t, i);
    }
    *i += 1;
    Some(&t[*i - 1..*i])
}

fn group<'a>(t: &'a [Tok], i: &mut usize) -> Option<&'a [Tok]> {
    while t.get(*i)?.is_blank() {
        *i += 1;
    }
    if !t[*i].is_sym('{') {
        return None;
    }
    let start = *i + 1;
    let mut depth = 0;
    while let Some(x) = t.get(*i) {
        *i += 1;
        if x.is_sym('{') {
            depth += 1;
        } else if x.is_sym('}') {
            depth -= 1;
            if depth == 0 {
                return Some(&t[start..*i - 1]);
            }
        }
    }
    None
}

/// `0.5\linewidth` as a fraction.
fn relative_width(s: &str) -> Option<f64> {
    let n = s.trim().strip_suffix("\\linewidth")?.trim_end();
    if !n.starts_with(|c: char| c.is_ascii_digit()) || !n.ends_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

/// Alignment of a `\multicolumn` cell.
fn cell_alignment(spec: &[Tok]) -> Option<Alignment> {
    let toks: Vec<Tok> = spec.iter().filter(|t| !t.is_sym('|')).cloned().collect();
    match toks.first()?.text() {
        "l" if toks.len() == 1 => Some(Alignment::AlignLeft),
        "c" if toks.len() == 1 => Some(Alignment::AlignCenter),
        "r" if toks.len() == 1 => Some(Alignment::AlignRight),
        "p" | "m" | "b" | "X" => Some(Alignment::AlignDefault),
        _ => None,
    }
}
