//! Syntax of `.bib` files: entries, `@string` definitions and comments.

use panoxide_core::{Error, Result};
use std::collections::{BTreeMap, HashMap};

/// A database entry with lowercase type and field names. Values are LaTeX, without delimiters.
#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub key: String,
    pub kind: String,
    pub fields: BTreeMap<String, String>,
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/// Number of a month given by its number or the three-letter abbreviation.
pub fn month_number(s: &str) -> Option<i64> {
    match MONTHS.iter().position(|m| s.eq_ignore_ascii_case(m)) {
        Some(i) => Some(i as i64 + 1),
        None => s.parse().ok(),
    }
}

pub fn parse(src: &str) -> Result<Vec<Entry>> {
    let strings = MONTHS.iter().enumerate().map(|(i, m)| (m.to_string(), (i + 1).to_string())).collect();
    let mut p = Parser { src, pos: 0, strings };
    let mut entries = Vec::new();
    while let Some(i) = p.rest().find(['@', '%']) {
        p.pos += i;
        if p.peek() == Some('%') {
            p.skip_line();
            continue;
        }
        p.pos += 1;
        entries.extend(p.item()?);
    }
    Ok(entries)
}

/// An error at a position, in the wording of pandoc.
pub fn syntax_error(src: &str, pos: usize, expected: &str) -> Error {
    let before = &src[..pos];
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    let line = src[start..].lines().next().unwrap_or("");
    let column = before[start..].chars().count() + 1;
    let what = match src[pos..].chars().next() {
        Some(c) if c.is_ascii() => format!("{c:?}"),
        Some(c) => format!("'\\{}'", c as u32),
        None => "end of input".to_string(),
    };
    Error::Parse(format!(
        "Error at (line {}, column {column}):\nunexpected {what}\n{expected}{line}\n{}^",
        before.matches('\n').count() + 1,
        " ".repeat(column - 1),
    ))
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    strings: HashMap<String, String>,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }
    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    fn skip_line(&mut self) {
        self.pos += self.rest().find('\n').map_or(self.rest().len(), |i| i + 1);
    }

    /// Whitespace and comments.
    fn space(&mut self) {
        loop {
            self.pos += self.rest().len() - self.rest().trim_start().len();
            if self.peek() != Some('%') {
                return;
            }
            self.skip_line();
        }
    }

    fn error(&self) -> Error {
        syntax_error(self.src, self.pos, "")
    }

    fn expect(&mut self, c: char) -> Result<()> {
        if self.peek() != Some(c) {
            return Err(self.error());
        }
        self.pos += c.len_utf8();
        Ok(())
    }

    fn take_while(&mut self, f: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest.find(|c| !f(c)).unwrap_or(rest.len());
        self.pos += end;
        &rest[..end]
    }

    fn name(&mut self, f: impl Fn(char) -> bool) -> Result<&'a str> {
        let s = self.take_while(f);
        if s.is_empty() {
            return Err(self.error());
        }
        Ok(s)
    }

    /// What follows an at sign.
    fn item(&mut self) -> Result<Option<Entry>> {
        self.space();
        let kind = self.name(char::is_alphanumeric)?.to_lowercase();
        self.space();
        match kind.as_str() {
            "comment" | "preamble" => {
                self.braced()?;
                Ok(None)
            }
            "string" => {
                self.expect('{')?;
                self.space();
                let (name, value) = self.field()?;
                self.space();
                self.expect('}')?;
                self.strings.insert(name, value);
                Ok(None)
            }
            _ => self.entry(kind).map(Some),
        }
    }

    fn entry(&mut self, kind: String) -> Result<Entry> {
        self.expect('{')?;
        self.space();
        let is_key = |c: char| !c.is_whitespace() && !matches!(c, '{' | '}' | '"' | '#' | '%' | ',' | '=' | '(' | ')' | '\\');
        let key = self.name(is_key)?.to_string();
        self.space();
        self.expect(',')?;
        self.space();
        let mut fields = BTreeMap::new();
        while self.peek() != Some('}') {
            let (name, value) = self.field()?;
            fields.insert(name, value);
            self.space();
            if self.peek() != Some(',') {
                break;
            }
            self.pos += 1;
            self.space();
        }
        self.expect('}')?;
        Ok(Entry { key, kind, fields })
    }

    fn field(&mut self) -> Result<(String, String)> {
        let is_name = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '+' | '.' | '/' | '*' | '\'');
        let name = self.name(is_name)?.to_lowercase();
        self.space();
        self.expect('=')?;
        self.space();
        let mut value = self.piece()?;
        loop {
            self.space();
            if self.peek() != Some('#') {
                return Ok((name, value));
            }
            self.pos += 1;
            self.space();
            value.push_str(&self.piece()?);
        }
    }

    fn piece(&mut self) -> Result<String> {
        match self.peek() {
            Some('{') => self.braced().map(str::to_string),
            Some('"') => self.quoted().map(str::to_string),
            _ => {
                let is_word =
                    |c: char| !c.is_whitespace() && !matches!(c, '{' | '}' | '"' | '#' | '%' | ',' | '=' | '(' | ')' | '\\');
                let word = self.name(is_word)?.to_lowercase();
                Ok(self.strings.get(&word).cloned().unwrap_or(word))
            }
        }
    }

    /// Contents of a group in braces.
    fn braced(&mut self) -> Result<&'a str> {
        self.expect('{')?;
        let start = self.pos;
        self.skip_group('}')?;
        Ok(&self.src[start..self.pos - 1])
    }

    fn quoted(&mut self) -> Result<&'a str> {
        self.expect('"')?;
        let start = self.pos;
        self.skip_group('"')?;
        Ok(&self.src[start..self.pos - 1])
    }

    /// Goes behind a delimiter outside of braces.
    fn skip_group(&mut self, close: char) -> Result<()> {
        let mut depth = 0;
        let bytes = self.rest().as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => i += 1,
                c if depth == 0 && c == close as u8 => {
                    self.pos += i + 1;
                    return Ok(());
                }
                b'{' => depth += 1,
                b'}' if depth == 0 => {
                    self.pos += i;
                    return Err(self.error());
                }
                b'}' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        self.pos = self.src.len();
        Err(self.error())
    }
}
