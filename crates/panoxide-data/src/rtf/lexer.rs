//! RTF tokens. Groups are kept flat, with the index of the matching token, so
//! that lookahead over whole groups needs no tree.

use panoxide_core::util::is_alnum;
use panoxide_core::{Env, Error, Result};
use std::borrow::Cow;

#[derive(Debug, Clone, PartialEq)]
pub enum Tok<'a> {
    /// `{`, with the index of its `Close`.
    Open(usize),
    Close,
    /// `\word` with its numeric parameter.
    Word(&'a str, Option<i64>),
    /// A backslash followed by a single character.
    Symbol(char),
    /// Literal text; line ends in the source are not part of it.
    Text(Cow<'a, str>),
    /// `\'hh`
    Hex(u8),
    /// The data following `\binN`.
    Bin(&'a str),
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
}

/// Splits `src` into tokens. Input after the document's outermost group is ignored.
pub fn tokenize<'a>(src: &'a str, env: &Env) -> Result<Vec<Tok<'a>>> {
    let mut lx = Lexer { src, pos: 0 };
    let mut toks: Vec<Tok<'a>> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    while let Some(c) = lx.peek() {
        match c {
            '\n' | '\r' => lx.pos += 1,
            '{' => {
                lx.pos += 1;
                open.push(toks.len());
                toks.push(Tok::Open(0));
            }
            '}' => {
                let Some(start) = open.pop() else { return Ok(toks) };
                lx.pos += 1;
                toks[start] = Tok::Open(toks.len());
                toks.push(Tok::Close);
                // Nothing is read after a group that starts with \rtf1.
                if matches!(toks[start + 1], Tok::Word("rtf", Some(_))) {
                    if open.is_empty() {
                        return Ok(toks);
                    }
                    return Err(lx.error(lx.pos, true, env));
                }
            }
            '\\' => {
                let t = lx.control(env)?;
                toks.push(t);
            }
            // As in pandoc, the backslash is optional after another such byte.
            '\'' if src[..lx.pos].ends_with(|c: char| c.is_ascii_hexdigit())
                && matches!(toks.last(), Some(Tok::Hex(_))) =>
            {
                let t = lx.hex(env)?;
                toks.push(t);
            }
            _ => {
                let t = lx.text();
                toks.push(Tok::Text(t));
            }
        }
    }
    if open.is_empty() {
        Ok(toks)
    } else {
        Err(lx.error(src.len(), true, env))
    }
}

impl<'a> Lexer<'a> {
    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn take_while(&mut self, f: impl Fn(char) -> bool) -> &'a str {
        let rest = &self.src[self.pos..];
        let end = rest.find(|c| !f(c)).unwrap_or(rest.len());
        self.pos += end;
        &rest[..end]
    }

    fn text(&mut self) -> Cow<'a, str> {
        let s = self.take_while(|c| !matches!(c, '\\' | '{' | '}'));
        if s.contains(['\n', '\r']) {
            Cow::Owned(s.chars().filter(|c| !matches!(c, '\n' | '\r')).collect())
        } else {
            Cow::Borrowed(s)
        }
    }

    /// Reads an apostrophe and two hexadecimal digits.
    fn hex(&mut self, env: &Env) -> Result<Tok<'a>> {
        self.pos += 1;
        let mut byte = 0;
        for _ in 0..2 {
            let d = self.peek().and_then(|c| c.to_digit(16));
            let Some(d) = d else { return Err(self.error(self.pos, false, env)) };
            byte = byte * 16 + d as u8;
            self.pos += 1;
        }
        Ok(Tok::Hex(byte))
    }

    fn control(&mut self, env: &Env) -> Result<Tok<'a>> {
        self.pos += 1;
        let Some(c) = self.peek() else { return Err(self.error(self.src.len(), true, env)) };
        if c == '\'' {
            return self.hex(env);
        }
        if !c.is_ascii_alphabetic() {
            self.pos += c.len_utf8();
            return Ok(Tok::Symbol(c));
        }
        let word = self.take_while(|c| c.is_ascii_alphabetic());
        let negative = self.peek() == Some('-');
        if negative {
            self.pos += 1;
        }
        let digits = self.take_while(|c| c.is_ascii_digit());
        let param = (!digits.is_empty()).then(|| {
            let n = digits.bytes().fold(0i64, |n, d| n.saturating_mul(10).saturating_add((d - b'0') as i64));
            if negative {
                -n
            } else {
                n
            }
        });
        // One space or punctuation character ends the control word.
        if let Some(d) = self.peek() {
            if d == ' ' || !(is_alnum(d) || d.is_whitespace() || matches!(d, '\\' | '{' | '}')) {
                self.pos += d.len_utf8();
            }
        }
        if word == "bin" {
            self.take_while(char::is_whitespace);
        }
        if let ("bin", Some(mut left @ 0..)) = (word, param) {
            let start = self.pos;
            while left > 0 {
                let Some(c) = self.peek() else { return Err(self.error(self.src.len(), true, env)) };
                self.pos += c.len_utf8();
                left -= 1;
            }
            return Ok(Tok::Bin(&self.src[start..self.pos]));
        }
        Ok(Tok::Word(word, param))
    }

    /// A parse error in pandoc's wording: position, unexpected item, the
    /// source line and a caret. `eof` means that the input ended too early.
    fn error(&self, pos: usize, eof: bool, env: &Env) -> Error {
        let (name, start) = env.sources.iter().rfind(|s| s.1 <= pos).map_or(("", 0), |s| (s.0.as_str(), s.1));
        let name = if name.is_empty() { String::new() } else { format!("\"{name}\" ") };
        let before = &self.src[start.min(pos)..pos];
        let unexpected = match self.src[pos..].chars().next() {
            Some(c) if !eof => crate::csv::haskell_char(c),
            _ => "end of input".into(),
        };
        if pos == self.src.len() {
            // The reader sees the input with its final newline doubled.
            let line = before.matches('\n').count() + if before.ends_with('\n') { 2 } else { 3 };
            return Error::Parse(format!("Error at {name}(line {line}, column 1):\nunexpected {unexpected}\n\n^"));
        }
        let line = before.matches('\n').count() + 1;
        let line_start = pos - before.len() + before.rfind('\n').map_or(0, |i| i + 1);
        let column = self.src[line_start..pos].chars().count();
        let text = self.src[line_start..].lines().next().unwrap_or("");
        Error::Parse(format!(
            "Error at {name}(line {line}, column {}):\nunexpected {unexpected}\n{text}\n{}^",
            column + 1,
            " ".repeat(column)
        ))
    }
}
