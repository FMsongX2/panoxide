//! Syntax of `.bib` files: entries, `@string` definitions and comments.

use super::tables::Strings;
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

pub fn parse(source: Source, localized: &Strings) -> Result<Vec<Entry>> {
    // The key of the localization string for May is the same as its abbreviation.
    let strings = HashMap::new();
    let mut p = Parser { source, src: source.text, pos: 0, strings, localized };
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

/// Input text and the names of the files it comes from, with the offsets where they start.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub text: &'a str,
    pub files: &'a [(String, usize)],
}

impl Source<'_> {
    /// An error at a position, in the wording of pandoc.
    pub fn error(&self, pos: usize, expected: &str) -> Error {
        let file = self.files.iter().rev().find(|f| f.1 <= pos);
        let name = file.filter(|f| !f.0.is_empty()).map_or(String::new(), |f| format!("\"{}\" ", f.0));
        let text = &self.text[file.map_or(0, |f| f.1)..];
        let pos = pos - (self.text.len() - text.len());
        let before = &text[..pos];
        let start = before.rfind('\n').map_or(0, |i| i + 1);
        let line = expand_tabs(text[start..].lines().next().unwrap_or(""));
        let column = expand_tabs(&before[start..]).chars().count() + 1;
        let what = match text[pos..].chars().next() {
            Some(c) if c.is_ascii() => format!("{c:?}"),
            Some(c) => format!("'\\{}'", c as u32),
            None => "end of input".to_string(),
        };
        Error::Parse(format!(
            "Error at {name}(line {}, column {column}):\nunexpected {what}\n{expected}{line}\n{}^",
            before.matches('\n').count() + 1,
            " ".repeat(column - 1),
        ))
    }
}

/// The text of a line as pandoc reads it, with tab stops at every fourth column.
fn expand_tabs(line: &str) -> String {
    let mut out = String::new();
    let mut column = 0;
    for c in line.chars() {
        let n = if c == '\t' { 4 - column % 4 } else { 1 };
        out.extend(std::iter::repeat_n(if c == '\t' { ' ' } else { c }, n));
        column += n;
    }
    out
}

struct Parser<'a> {
    source: Source<'a>,
    src: &'a str,
    pos: usize,
    strings: HashMap<String, String>,
    localized: &'a Strings,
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
        self.source.error(self.pos, "")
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
        let kind = self.name(char::is_alphabetic)?.to_lowercase();
        self.space();
        match kind.as_str() {
            "comment" | "preamble" => {
                self.braced()?;
                Ok(None)
            }
            "string" => {
                self.expect('{')?;
                self.space();
                let (name, value) = self.field(|c| matches!(c, '-' | '_' | ':' | '+'))?;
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
        let is_key =
            |c: char| !c.is_whitespace() && !matches!(c, '{' | '}' | '"' | '#' | '%' | ',' | '=' | '(' | ')' | '\\');
        let key = self.name(is_key)?.to_string();
        self.space();
        self.expect(',')?;
        self.space();
        let mut fields = BTreeMap::new();
        while self.peek() != Some('}') {
            let marks = |c| matches!(c, '-' | '_' | ':' | '+' | '.' | '/' | '*' | '\'');
            let (name, value) = self.field(marks)?;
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

    /// A name of letters, digits and `marks`, and its value.
    fn field(&mut self, marks: impl Fn(char) -> bool) -> Result<(String, String)> {
        let name = self.name(|c| c.is_alphanumeric() || marks(c))?.to_lowercase();
        self.space();
        self.expect('=')?;
        self.space();
        if matches!(self.peek(), Some(',' | '}')) {
            return Ok((name, String::new()));
        }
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
                let is_word = |c: char| {
                    !c.is_whitespace() && !matches!(c, '{' | '}' | '"' | '#' | '%' | ',' | '=' | '(' | ')' | '\\')
                };
                let word = self.name(is_word)?.to_lowercase();
                // Localization strings can be used like strings that the file defines.
                let defined = self.strings.get(&word).map(String::as_str);
                Ok(defined.or(self.localized.get(&word)).map(str::to_string).unwrap_or(word))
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
