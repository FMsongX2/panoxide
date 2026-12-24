//! CSV and TSV readers.

use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, simple_cell, table, text};
use panoxide_core::xml::expand_tabs;
use panoxide_core::{Error, Input, ReaderOptions, Result};
use std::borrow::Cow;
use std::iter::Peekable;
use std::str::Chars;

struct Parser<'a> {
    chars: Peekable<Chars<'a>>,
    delim: char,
    quotes: bool,
    tab_stop: usize,
    line: usize,
    col: usize,
}

/// Reads delimiter-separated text whose first record is the table header.
pub fn read(input: &Input, opts: &ReaderOptions, delim: char, quotes: bool) -> Result<Pandoc> {
    let raw = input.text();
    let src = if delim == '\t' { Cow::Borrowed(&*raw) } else { expand_tabs(&raw, opts) };
    let mut p =
        Parser { chars: src.chars().peekable(), delim, quotes, tab_stop: opts.tab_stop.max(1), line: 1, col: 1 };
    let mut rows = p.records(src.ends_with('\n'))?.into_iter();
    let blocks = match rows.next() {
        None => Vec::new(),
        Some(head) => {
            let width = head.len();
            let row = |cells: Vec<String>| {
                Row(Attr::empty(), cells.iter().take(width).map(|c| simple_cell(cell_blocks(c))).collect())
            };
            vec![table(
                Attr::empty(),
                Caption::default(),
                vec![ColSpec(Alignment::AlignDefault, ColWidth::ColWidthDefault); width],
                TableHead(Attr::empty(), vec![row(head)]),
                vec![TableBody(Attr::empty(), 0, Vec::new(), rows.map(row).collect())],
                TableFoot(Attr::empty(), Vec::new()),
            )]
        }
    };
    Ok(Pandoc::new(Meta::new(), blocks))
}

fn cell_blocks(s: &str) -> Vec<Block> {
    let mut out = Vec::new();
    for (i, line) in s.lines().enumerate() {
        if i > 0 {
            push_inline(&mut out, Inline::LineBreak);
        }
        append_inlines(&mut out, text(line));
    }
    if out.is_empty() {
        Vec::new()
    } else {
        vec![Block::Plain(out)]
    }
}

impl Parser<'_> {
    fn bump(&mut self) -> Option<char> {
        let c = self.chars.next()?;
        match c {
            '\n' => {
                self.line += 1;
                self.col = 1;
            }
            '\t' => self.col += self.tab_stop - (self.col - 1) % self.tab_stop,
            _ => self.col += 1,
        }
        Some(c)
    }

    fn error(&mut self, expecting: &str, final_newline: bool) -> Error {
        let unexpected = match self.chars.peek() {
            Some(c) => haskell_char(*c),
            // The reader sees the input with its final newline doubled.
            None => {
                self.line += if final_newline { 1 } else { 2 };
                self.col = 1;
                "end of input".into()
            }
        };
        Error::Parse(format!(
            "Error at \"csv\" (line {}, column {}):\nunexpected {unexpected}{expecting}",
            self.line, self.col
        ))
    }

    fn records(&mut self, final_newline: bool) -> Result<Vec<Vec<String>>> {
        let mut rows = Vec::new();
        while let Some(&c) = self.chars.peek() {
            if c == '\n' {
                break;
            }
            let start_quoted = self.quotes && c == '"';
            let row = self.record(final_newline)?;
            if start_quoted && row.len() == 1 && row[0].is_empty() {
                let unexpected = self.chars.peek().map_or("'\\n'".into(), |c| haskell_char(*c));
                return Err(Error::Parse(format!(
                    "Error at \"csv\" (line {}, column {}):\nunexpected {unexpected}",
                    self.line, self.col
                )));
            }
            rows.push(row);
            if self.chars.peek() == Some(&'\n') {
                self.bump();
            } else {
                break;
            }
        }
        // Only whitespace may follow the last record.
        let mut skipped = false;
        while self.chars.peek().is_some_and(|c| c.is_whitespace()) {
            self.bump();
            skipped = true;
        }
        if self.chars.peek().is_some() {
            let expecting =
                if skipped { "\nexpecting end of input" } else { "\nexpecting white space or end of input" };
            return Err(self.error(expecting, final_newline));
        }
        Ok(rows)
    }

    fn record(&mut self, final_newline: bool) -> Result<Vec<String>> {
        let mut cells = Vec::new();
        loop {
            cells.push(self.field(final_newline)?);
            if self.chars.peek() != Some(&self.delim) {
                return Ok(cells);
            }
            self.bump();
            while matches!(self.chars.peek(), Some(' ' | '\t')) && self.chars.peek() != Some(&self.delim) {
                self.bump();
            }
        }
    }

    fn field(&mut self, final_newline: bool) -> Result<String> {
        let mut s = String::new();
        if !(self.quotes && self.chars.peek() == Some(&'"')) {
            while self.chars.peek().is_some_and(|c| *c != self.delim && *c != '\n') {
                s.extend(self.bump());
            }
            return Ok(s);
        }
        self.bump();
        loop {
            match self.chars.peek() {
                None => return Err(self.error("", final_newline)),
                Some('"') => {
                    self.bump();
                    if self.chars.peek() != Some(&'"') {
                        return Ok(s);
                    }
                    s.extend(self.bump());
                }
                Some(_) => s.extend(self.bump()),
            }
        }
    }
}

/// A character literal as shown in pandoc's parse errors.
pub(crate) fn haskell_char(c: char) -> String {
    match c {
        '\n' => "'\\n'".into(),
        '\t' => "'\\t'".into(),
        '\r' => "'\\r'".into(),
        '\'' => "'\\''".into(),
        '\\' => "'\\\\'".into(),
        ' '..='~' => format!("'{c}'"),
        _ => format!("'\\{}'", c as u32),
    }
}
