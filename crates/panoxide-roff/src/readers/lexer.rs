//! Tokenizer for roff input shared by the man and mdoc readers.
//!
//! Macros, strings and conditionals are resolved here, so that the parsers
//! only see text lines, requests and tables. Behaviour, including the corner
//! cases, is specified by observing pandoc's output.

use panoxide_core::{Error, Result};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Font {
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
}

/// A piece of a text line or macro argument.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Str(String),
    Font(Font),
    /// Argument of the macro being defined (`\$1`).
    Arg(usize),
}

pub type Line = Vec<Part>;

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Text(Line),
    /// Request or macro name and its arguments.
    Control(String, Vec<Line>),
    Empty,
    Table(Rc<Table>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// Column formats of the first format line.
    pub formats: Vec<char>,
    /// Whether all formats are ordinary columns.
    pub simple: bool,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Cells(Vec<Vec<Token>>),
    /// A line holding only `_` or `=`.
    Rule(char),
}

/// Nesting of macros, conditionals and tables beyond this is refused.
const MAX_DEPTH: usize = 200;
/// Upper bound on tokens, so that recursive macro definitions end.
const MAX_TOKENS: usize = 20_000_000;

fn glyphs() -> &'static HashMap<&'static str, &'static str> {
    static GLYPHS: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    GLYPHS.get_or_init(|| include_str!("data/glyphs.tsv").lines().filter_map(|l| l.split_once('\t')).collect())
}

/// The character named by `\[name]` or `\(xx`.
pub fn glyph(name: &str) -> String {
    if let Some(s) = glyphs().get(name) {
        return s.to_string();
    }
    let hex = name.strip_prefix('u').filter(|h| h.len() >= 4 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    let c = hex.and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32);
    c.unwrap_or('\u{fffd}').to_string()
}

type Macros = HashMap<String, Rc<Vec<Token>>>;

/// Reads files named by `.so`.
pub type Include<'a> = &'a dyn Fn(&str, usize) -> Option<String>;

struct Lexer<'a> {
    src: &'a [char],
    pos: usize,
    macros: Macros,
    /// Value of the last condition, if it was understood.
    condition: Option<bool>,
    /// Inside a macro definition, where backslashes may be doubled.
    in_macro: bool,
    depth: usize,
    count: usize,
    include: Include<'a>,
    /// In mdoc `\\*` is not the start of a string.
    mdoc: bool,
    /// Current and previous font, which carry over from line to line.
    fonts: (Font, Font),
    /// Whether the input starts in the middle of a line.
    mid_line: bool,
    /// A position and the number of its line.
    counted: (usize, usize),
    /// Text of strings used within names.
    pending: VecDeque<char>,
}

/// Why lexing a construct stopped.
enum Stop {
    /// Input ended inside an escape: the rest is silently ignored.
    Silent,
    Error(Error),
}

type Lex<T> = std::result::Result<T, Stop>;

/// Tokens of a document. The include function gets the number of the line after
/// the request, counting the lines of files included before.
pub fn tokenize(src: &str, include: Include) -> Result<Vec<Token>> {
    let chars: Vec<char> = src.chars().collect();
    let mut macros = Macros::new();
    for (name, s) in [("Tm", "\u{2122}"), ("lq", "\u{201c}"), ("rq", "\u{201d}"), ("R", "\u{ae}")] {
        macros.insert(name.into(), Rc::new(vec![Token::Text(vec![Part::Str(s.into())])]));
    }
    let mut lexer = Lexer::new(&chars, macros, include, false);
    let mut out = Vec::new();
    match lexer.tokens(&mut out) {
        Ok(()) | Err(Stop::Silent) => Ok(out),
        Err(Stop::Error(e)) => Err(e),
    }
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn push_str(line: &mut Line, s: &str) {
    if let Some(Part::Str(last)) = line.last_mut() {
        last.push_str(s);
    } else {
        line.push(Part::Str(s.into()));
    }
}

/// Replaces macro arguments in text lines; elsewhere they vanish.
fn expand(tokens: &[Token], args: &[Line]) -> Vec<Token> {
    fn line(l: &Line, args: &[Line]) -> Line {
        let mut out = Line::new();
        for p in l {
            match p {
                Part::Arg(n) => out.extend(n.checked_sub(1).and_then(|n| args.get(n)).into_iter().flatten().cloned()),
                p => out.push(p.clone()),
            }
        }
        out
    }
    tokens
        .iter()
        .map(|t| match t {
            Token::Text(l) => Token::Text(line(l, args)),
            t => t.clone(),
        })
        .collect()
}

impl<'a> Lexer<'a> {
    fn new(src: &'a [char], macros: Macros, include: Include<'a>, mdoc: bool) -> Self {
        Lexer {
            src,
            pos: 0,
            macros,
            condition: None,
            in_macro: false,
            depth: 0,
            count: 0,
            include,
            mdoc,
            fonts: Default::default(),
            pending: VecDeque::new(),
            counted: (0, 1),
            mid_line: false,
        }
    }
}

impl Lexer<'_> {
    fn peek(&self) -> Option<char> {
        self.src.get(self.pos).copied()
    }

    fn rest(&self) -> &[char] {
        &self.src[self.pos..]
    }

    fn line(&mut self) -> usize {
        let (from, line) = self.counted;
        let passed = self.src.get(from..self.pos).unwrap_or_default();
        self.counted = (self.pos, line + passed.iter().filter(|c| **c == '\n').count());
        self.counted.1
    }

    fn at_line_start(&self) -> bool {
        if self.pos == 0 {
            !self.mid_line
        } else {
            self.src[self.pos - 1] == '\n'
        }
    }

    fn at_line_end(&self) -> bool {
        matches!(self.peek(), None | Some('\n'))
    }

    fn error<T>(&self, what: &str) -> Lex<T> {
        let before = &self.src[..self.pos.min(self.src.len())];
        let line = before.iter().filter(|c| **c == '\n').count() + 1;
        let column = before.iter().rev().take_while(|c| **c != '\n').count() + 1;
        Err(Stop::Error(Error::Parse(format!("Error at (line {line}, column {column}):\n{what}"))))
    }

    fn unexpected<T>(&self) -> Lex<T> {
        match self.peek() {
            Some(c) => self.error(&format!("unexpected {c:?}")),
            None => self.error("unexpected end of input"),
        }
    }

    fn skip_blanks(&mut self) {
        while self.peek().is_some_and(is_blank) {
            self.pos += 1;
        }
    }

    /// Skips to the end of the line and over the newline.
    fn skip_line(&mut self) {
        while let Some(c) = self.peek() {
            self.pos += 1;
            if c == '\n' {
                break;
            }
        }
    }

    fn end_line(&mut self) {
        if self.peek() == Some('\n') {
            self.pos += 1;
        }
    }

    /// Length of the escape character, doubled ones counting inside macros.
    fn escape_len(&self) -> usize {
        match self.rest() {
            ['\\', '\\', ..] if self.in_macro => 2,
            ['\\', ..] => 1,
            _ => 0,
        }
    }

    fn at_escape(&self, c: char) -> bool {
        let n = self.escape_len();
        n > 0 && self.src.get(self.pos + n) == Some(&c)
    }

    /// Tokens up to the end of the input or a `\}`.
    fn tokens(&mut self, out: &mut Vec<Token>) -> Lex<()> {
        while self.pos < self.src.len() && !self.at_escape('}') {
            self.count += 1;
            if self.count + out.len() > MAX_TOKENS {
                return Err(Stop::Error(Error::not_implemented("roff input expands to too many tokens")));
            }
            self.token(out)?;
        }
        Ok(())
    }

    fn token(&mut self, out: &mut Vec<Token>) -> Lex<()> {
        if self.at_line_start() {
            if self.at_escape('#') {
                self.skip_line();
                return Ok(());
            }
            if matches!(self.peek(), Some('.' | '\'')) {
                return self.control(out);
            }
        }
        if self.peek() == Some('\n') {
            self.pos += 1;
            out.push(Token::Empty);
            return Ok(());
        }
        let line = self.text(false)?;
        self.end_line();
        if !line.is_empty() {
            out.push(Token::Text(line));
        }
        Ok(())
    }

    // ---- text ----

    /// The rest of the line; inside a conditional block, up to its end.
    fn text(&mut self, stop_at_blank: bool) -> Lex<Line> {
        let mut line = Line::new();
        while let Some(c) = self.peek() {
            if c == '\n' || (stop_at_blank && is_blank(c)) {
                break;
            }
            if c == '\\' {
                if self.at_escape('}') {
                    break;
                }
                self.escape(&mut line)?;
                continue;
            }
            self.pos += 1;
            push_str(&mut line, c.encode_utf8(&mut [0; 4]));
        }
        Ok(line)
    }

    fn next(&mut self) -> Lex<char> {
        match self.peek() {
            Some(c) => {
                self.pos += 1;
                Ok(c)
            }
            None => Err(Stop::Silent),
        }
    }

    /// A character of a name. Strings are expanded in front of it.
    fn name_char(&mut self) -> Lex<char> {
        loop {
            if let Some(c) = self.pending.pop_front() {
                return Ok(c);
            }
            if !matches!(self.rest(), ['\\', '*', ..]) {
                return self.next();
            }
            self.pos += 2;
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return Err(Stop::Silent);
            }
            let name = self.escape_name()?;
            self.depth -= 1;
            for c in self.string(&name).chars().rev() {
                self.pending.push_front(c);
            }
        }
    }

    /// The text of a string or of the text lines of a macro.
    fn string(&self, name: &str) -> String {
        let lines = self.macros.get(name).into_iter().flat_map(|t| t.iter());
        lines.map(|t| if let Token::Text(l) = t { plain(l) } else { String::new() }).collect()
    }

    /// The name after an escape: one character, `(xx` or `[...]`.
    fn escape_name(&mut self) -> Lex<String> {
        match self.name_char()? {
            '(' => Ok([self.name_char()?, self.name_char()?].iter().collect()),
            '[' if !self.pending.is_empty() || matches!(self.rest(), ['\\', '*', ..]) => {
                let mut name = String::new();
                loop {
                    match self.name_char()? {
                        ']' => return Ok(name),
                        '\n' => return Err(Stop::Silent),
                        c => name.push(c),
                    }
                }
            }
            '[' => {
                let Some(n) = self.rest().iter().position(|c| *c == ']' || *c == '\n') else {
                    return Err(Stop::Silent);
                };
                if self.src[self.pos + n] == '\n' {
                    return Err(Stop::Silent);
                }
                let name = self.rest()[..n].iter().collect();
                self.pos += n + 1;
                Ok(name)
            }
            '\n' => {
                self.pos -= 1;
                Err(Stop::Silent)
            }
            c => Ok(c.to_string()),
        }
    }

    /// Argument in quotes (or other delimiters); `None` when there is none.
    fn quoted_name(&mut self) -> Option<String> {
        let delim = self.peek().filter(|c| *c == '\'')?;
        let n = self.rest()[1..].iter().position(|c| *c == delim || *c == '\n')?;
        if self.src[self.pos + 1 + n] != delim {
            return None;
        }
        let name = self.rest()[1..=n].iter().collect();
        self.pos += n + 2;
        Some(name)
    }

    fn escape(&mut self, line: &mut Line) -> Lex<()> {
        self.escape_sequence(line)?;
        // What a string in a name had after the name is text.
        if !self.pending.is_empty() {
            let rest: String = self.pending.drain(..).collect();
            push_str(line, &rest);
        }
        Ok(())
    }

    fn escape_sequence(&mut self, line: &mut Line) -> Lex<()> {
        let start = self.pos;
        self.pos += self.escape_len();
        let Some(c) = self.peek() else {
            return self.unexpected();
        };
        self.pos += 1;
        match c {
            '"' => {
                while !self.at_line_end() {
                    self.pos += 1;
                }
            }
            '#' | '{' => {
                self.pos -= 1;
                return self.unexpected();
            }
            '\n' | '%' | '&' | ')' | ',' | '/' | ':' | 'a' | 'c' | 'd' | 'p' | 'r' | 'u' => {}
            '^' => push_str(line, "\u{200a}"),
            '|' => push_str(line, "\u{2006}"),
            '0' => push_str(line, "\u{2007}"),
            '~' => push_str(line, "\u{a0}"),
            't' => push_str(line, "\t"),
            'e' | 'E' | '\\' => push_str(line, "\\"),
            '(' => {
                let name: String = [self.name_char()?, self.name_char()?].iter().collect();
                push_str(line, &glyph(&name));
            }
            '[' => {
                self.pos -= 1;
                let name = self.escape_name()?;
                push_str(line, &glyph(&name));
            }
            '$' if self.in_macro && self.peek().is_some_and(|c| c.is_ascii_digit()) => {
                let n = self.next()? as usize - '0' as usize;
                line.push(Part::Arg(n));
            }
            '*' if self.mdoc => {}
            '*' => {
                let name = self.escape_name()?;
                if let Some(tokens) = self.macros.get(&name) {
                    for t in tokens.clone().iter() {
                        if let Token::Text(l) = t {
                            line.extend(l.iter().cloned());
                        }
                    }
                }
            }
            'f' => {
                if !self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == '(' || c == '[') {
                    match self.rest() {
                        ['\\', '*', ..] => {}
                        [] | ['\\', ..] => return Err(Stop::Silent),
                        _ => {
                            self.pos = start + 1;
                            return self.unexpected();
                        }
                    }
                }
                let name = self.escape_name()?;
                let next = font(&name).unwrap_or(self.fonts.1);
                self.fonts = (next, self.fonts.0);
                line.push(Part::Font(next));
            }
            'F' | 'M' | 'V' | 'Y' | 'g' | 'k' | 'm' => {
                self.escape_name()?;
            }
            'n' => {
                if matches!(self.peek(), Some('+' | '-')) {
                    self.pos += 1;
                }
                self.escape_name()?;
            }
            'z' => {
                self.next()?;
            }
            's' => self.font_size(),
            'A' => match self.quoted_name() {
                Some(name) => push_str(line, if self.macros.contains_key(&name) { "1" } else { "0" }),
                None => return self.unexpected(),
            },
            'C' => match self.quoted_name() {
                Some(name) => push_str(line, &glyph(&name)),
                None => return self.unexpected(),
            },
            'B' | 'D' | 'H' | 'L' | 'N' | 'O' | 'R' | 'S' | 'X' | 'Z' | 'b' | 'h' | 'l' | 'o' | 'v' | 'w' | 'x' => {
                self.quoted_name();
            }
            c => push_str(line, c.encode_utf8(&mut [0; 4])),
        }
        Ok(())
    }

    fn font_size(&mut self) {
        let rest = self.rest();
        let digits = |cs: &[char]| cs.iter().take_while(|c| c.is_ascii_digit()).count();
        let n = match rest {
            ['(', ..] => 3.min(rest.len()),
            ['[', ..] => rest.iter().position(|c| *c == ']').map_or(0, |n| n + 1),
            ['+' | '-', '(', ..] => 4.min(rest.len()),
            ['+' | '-', digit, ..] if digit.is_ascii_digit() => 1 + digits(&rest[1..]),
            _ => digits(rest),
        };
        self.pos += n;
    }

    // ---- requests ----

    fn control(&mut self, out: &mut Vec<Token>) -> Lex<()> {
        self.pos += 1;
        self.skip_blanks();
        if self.at_escape('"') || self.at_escape('#') {
            self.skip_line();
            return Ok(());
        }
        if self.at_line_end() {
            self.end_line();
            return Ok(());
        }
        if self.at_escape('}') {
            return Ok(());
        }
        let start = self.pos;
        while self.peek().is_some_and(|c| !is_blank(c) && c != '\n' && c != '\\') {
            self.pos += 1;
        }
        if !self.src[start].is_alphanumeric() {
            // Not a macro at all.
            self.skip_line();
            return Ok(());
        }
        let name: String = self.src[start..self.pos].iter().collect();
        match name.as_str() {
            "de" | "de1" | "dei" | "dei1" | "am" | "ami" => return self.define(&name, out),
            "ds" | "ds1" | "as" => return self.define_string(),
            "if" | "while" => return self.conditional(out),
            "ie" => return self.conditional(out),
            "el" => {
                let cond = self.condition.map(|c| !c);
                return self.branch(cond, out);
            }
            "ig" => {
                self.skip_line();
                return Ok(());
            }
            "TS" => {
                self.skip_line();
                let t = self.table()?;
                out.push(Token::Table(Rc::new(t)));
                return Ok(());
            }
            _ => {}
        }
        let args = self.args()?;
        if let Some(body) = self.macros.get(&name) {
            let body = body.clone();
            self.count += body.len();
            out.extend(expand(&body, &args));
            return Ok(());
        }
        match name.as_str() {
            "sp" => out.push(Token::Empty),
            "so" => {
                let Some(path) = args.first().map(plain) else { return Ok(()) };
                if self.depth < MAX_DEPTH {
                    let line = self.line();
                    if let Some(text) = (self.include)(&path, line) {
                        let chars: Vec<char> = text.chars().collect();
                        let counted = std::mem::replace(&mut self.counted, (0, line));
                        self.nested(&chars, false, out)?;
                        let lines = chars.iter().filter(|c| **c == '\n').count();
                        self.counted = (counted.0, line + lines);
                    }
                }
            }
            _ => out.push(Token::Control(name, args)),
        }
        Ok(())
    }

    /// Lexes other text with the macros defined so far.
    fn nested(&mut self, src: &[char], mid_line: bool, out: &mut Vec<Token>) -> Lex<()> {
        if self.depth >= MAX_DEPTH {
            return Err(Stop::Error(Error::not_implemented("roff input nested too deeply")));
        }
        let mut inner = Lexer {
            src,
            pos: 0,
            macros: std::mem::take(&mut self.macros),
            condition: self.condition,
            in_macro: self.in_macro,
            depth: self.depth + 1,
            count: self.count,
            include: self.include,
            mdoc: self.mdoc,
            fonts: self.fonts,
            pending: VecDeque::new(),
            counted: self.counted,
            mid_line,
        };
        let r = inner.tokens(out);
        self.macros = inner.macros;
        self.fonts = inner.fonts;
        self.condition = inner.condition;
        self.count = inner.count;
        match r {
            Err(Stop::Silent) => Ok(()),
            r => r,
        }
    }

    pub fn args(&mut self) -> Lex<Vec<Line>> {
        let mut args = Vec::new();
        loop {
            let start = self.pos;
            self.skip_blanks();
            while matches!(self.rest(), ['\\', '\n', ..]) {
                self.pos += 2;
                self.skip_blanks();
            }
            if self.at_line_end() || self.at_escape('}') {
                break;
            }
            if self.at_escape('"') {
                while !self.at_line_end() {
                    self.pos += 1;
                }
                // Blanks before a comment start an empty argument.
                if self.src[start] != '\\' {
                    args.push(Line::new());
                }
                break;
            }
            let arg = match self.quoted_arg()? {
                Some(a) => a,
                None => self.text(true)?,
            };
            args.push(arg);
        }
        self.end_line();
        Ok(args)
    }

    /// An argument in double quotes, in which `""` stands for one quote;
    /// `None` when the closing quote is missing.
    fn quoted_arg(&mut self) -> Lex<Option<Line>> {
        if self.peek() != Some('"') {
            return Ok(None);
        }
        let start = self.pos;
        self.pos += 1;
        let mut line = Line::new();
        loop {
            match self.rest() {
                [] | ['\n', ..] => {
                    self.pos = start;
                    return Ok(None);
                }
                ['"', '"', ..] => {
                    self.pos += 2;
                    push_str(&mut line, "\"");
                }
                ['"', ..] => {
                    self.pos += 1;
                    return Ok(Some(line));
                }
                ['\\', ..] => self.escape(&mut line)?,
                [c, ..] => {
                    push_str(&mut line, c.encode_utf8(&mut [0; 4]));
                    self.pos += 1;
                }
            }
        }
    }

    fn define(&mut self, request: &str, out: &mut Vec<Token>) -> Lex<()> {
        let append = request.starts_with("am");
        let mut args = self.args()?.into_iter().map(|a| plain(&a));
        let name = args.next();
        if append && !name.as_ref().is_some_and(|n| self.macros.contains_key(n)) {
            // Like any unknown macro. What follows is ordinary text.
            out.push(Token::Control(request.into(), Vec::new()));
            return Ok(());
        }
        let Some(name) = name else { return self.error("No argument to .de") };
        let end = args.next().unwrap_or_else(|| ".".into());
        let end: Vec<char> = end.chars().collect();
        let was_in_macro = std::mem::replace(&mut self.in_macro, true);
        let mut body = Vec::new();
        while !self.at_definition_end(&end) {
            if self.pos >= self.src.len() || self.at_escape('}') {
                return self.unexpected();
            }
            self.token(&mut body)?;
        }
        self.skip_line();
        self.in_macro = was_in_macro;
        if append {
            if let Some(old) = self.macros.get(&name) {
                body.extend(old.iter().cloned());
            }
        }
        self.macros.insert(name, Rc::new(body));
        Ok(())
    }

    /// Whether a control line starting with `end` is next.
    fn at_definition_end(&self, end: &[char]) -> bool {
        if !self.at_line_start() || !matches!(self.peek(), Some('.' | '\'')) {
            return false;
        }
        let rest = &self.src[self.pos + 1..];
        let blanks = rest.iter().take_while(|c| is_blank(**c)).count();
        rest[blanks..].starts_with(end)
    }

    fn define_string(&mut self) -> Lex<()> {
        let mut args = self.args()?.into_iter();
        let Some(name) = args.next() else { return Ok(()) };
        let mut line = Line::new();
        for (i, a) in args.enumerate() {
            if i > 0 {
                push_str(&mut line, " ");
            }
            line.extend(a);
        }
        self.macros.insert(plain(&name), Rc::new(vec![Token::Text(line)]));
        Ok(())
    }

    fn conditional(&mut self, out: &mut Vec<Token>) -> Lex<()> {
        self.skip_blanks();
        if self.at_escape('}') {
            return Ok(());
        }
        let start = self.pos;
        while self.peek().is_some_and(|c| !is_blank(c) && c != '\n') && !matches!(self.rest(), ['\\', '\n', ..]) {
            self.pos += 1;
        }
        let expr: String = self.src[start..self.pos].iter().collect();
        self.condition = match expr.as_str() {
            "n" | "1" | "(n)" | "(1)" => Some(true),
            "t" | "0" | "(t)" | "(0)" => Some(false),
            _ => None,
        };
        self.branch(self.condition, out)
    }

    /// The block or line governed by a condition.
    fn branch(&mut self, condition: Option<bool>, out: &mut Vec<Token>) -> Lex<()> {
        self.skip_blanks();
        while matches!(self.rest(), ['\\', '\n', ..]) {
            self.pos += 2;
            self.skip_blanks();
        }
        let saved = (condition != Some(true)).then(|| (self.macros.clone(), self.fonts));
        let mut inner = Vec::new();
        self.depth += 1;
        if self.depth >= MAX_DEPTH {
            return Err(Stop::Error(Error::not_implemented("roff conditionals nested too deeply")));
        }
        if self.at_escape('{') {
            self.pos += self.escape_len() + 1;
            self.skip_blanks();
            while matches!(self.rest(), ['\\', '\n', ..]) {
                self.pos += 2;
            }
            self.tokens(&mut inner)?;
            if !self.at_escape('}') {
                return self.unexpected();
            }
            self.pos += self.escape_len() + 1;
            self.skip_blanks();
        } else if self.pos >= self.src.len() {
            return self.unexpected();
        } else if self.peek() == Some('\n') {
            self.pos += 1;
        } else if matches!(self.peek(), Some('.' | '\'')) {
            self.control(&mut inner)?;
        } else {
            self.token(&mut inner)?;
        }
        self.depth -= 1;
        match saved {
            None => out.extend(inner),
            Some((macros, fonts)) => {
                self.macros = macros;
                self.fonts = fonts;
            }
        }
        Ok(())
    }

    // ---- tables ----

    fn table(&mut self) -> Lex<Table> {
        self.skip_table_blank_lines();
        let mut tab = '\t';
        let line_end = self.rest().iter().position(|c| *c == '\n').unwrap_or(self.rest().len());
        if let Some(semicolon) = self.options_end(line_end) {
            let options: String = self.rest()[..semicolon].iter().collect();
            if let Some((_, t)) = options.split_once("tab") {
                let mut cs = t.trim_start().chars();
                if let (Some('('), Some(c), Some(')')) = (cs.next(), cs.next(), cs.next()) {
                    tab = c;
                }
            }
            self.pos += semicolon + 1;
            self.skip_blanks();
            self.end_line();
            self.skip_table_blank_lines();
        }
        let (formats, simple) = self.table_formats()?;
        let mut rows = Vec::new();
        loop {
            if self.at_line_start() && matches!(self.rest(), ['.', 'T', 'E', ..]) {
                self.pos += 3;
                self.skip_blanks();
                if !self.at_line_end() {
                    return self.unexpected();
                }
                self.end_line();
                return Ok(Table { formats, simple, rows });
            }
            match self.rest() {
                [] => return self.unexpected(),
                ['.', '\\', '"', ..] => self.skip_line(),
                ['.', 'T', '&', ..] => {
                    self.skip_line();
                    self.table_formats()?;
                }
                ['\n', ..] => {
                    self.pos += 1;
                    if !rows.is_empty() {
                        rows.push(Row::Cells(Vec::new()));
                    }
                }
                [c @ ('_' | '='), '\n', ..] => {
                    rows.push(Row::Rule(*c));
                    self.pos += 2;
                }
                _ => {
                    let row = self.table_row(tab)?;
                    rows.push(Row::Cells(row));
                }
            }
        }
    }

    fn skip_table_blank_lines(&mut self) {
        loop {
            match self.rest() {
                ['\n', ..] => self.pos += 1,
                ['.', '\\', '"', ..] => self.skip_line(),
                _ => return,
            }
        }
    }

    /// Position of the semicolon ending a line of options.
    fn options_end(&self, line_end: usize) -> Option<usize> {
        let mut parens = false;
        for (i, c) in self.rest()[..line_end].iter().enumerate() {
            match c {
                '(' => parens = true,
                ')' => parens = false,
                ';' if !parens => return Some(i),
                c if parens || c.is_alphabetic() || is_blank(*c) || *c == ',' => {}
                _ => return None,
            }
        }
        None
    }

    /// Format lines up to the final period. Only the first line counts.
    fn table_formats(&mut self) -> Lex<(Vec<char>, bool)> {
        let mut first: Option<(Vec<char>, bool)> = None;
        loop {
            let mut formats = Vec::new();
            let mut simple = true;
            loop {
                self.skip_blanks();
                let Some(c) = self.peek() else { return self.unexpected() };
                match c {
                    '.' | '\n' | ',' => break,
                    '|' if matches!(self.rest(), ['|', '|', ..]) && formats.is_empty() => {
                        self.pos += 2;
                        formats.push('|');
                        simple = false;
                    }
                    '|' => {
                        self.pos += 1;
                        self.skip_blanks();
                        if self.peek() == Some('.') {
                            return self.unexpected();
                        }
                    }
                    c if "lLrRcCnNaAsS^_-=".contains(c) => {
                        self.pos += 1;
                        let c = c.to_ascii_lowercase();
                        simple &= !matches!(c, 's' | '^' | '_' | '-' | '=');
                        formats.push(c);
                        self.format_modifiers();
                    }
                    _ => return self.unexpected(),
                }
            }
            let end = self.peek();
            self.pos += 1;
            if !formats.is_empty() && first.is_none() {
                first = Some((formats, simple));
            }
            if end == Some('.') {
                self.skip_blanks();
                if !self.at_line_end() {
                    return self.unexpected();
                }
                self.end_line();
                return match first {
                    Some(f) => Ok(f),
                    None => {
                        self.pos = self.pos.saturating_sub(1);
                        self.unexpected()
                    }
                };
            }
        }
    }

    fn format_modifiers(&mut self) {
        while let Some(c) = self.peek() {
            match c {
                'w' | 'W' if self.src.get(self.pos + 1) == Some(&'(') => {
                    let n = self.rest().iter().position(|c| *c == ')');
                    self.pos += n.map_or(1, |n| n + 1);
                }
                c if c.is_ascii_digit() || "wWbBiIfFpPvVtTdDuUmMxXzZeE".contains(c) => self.pos += 1,
                _ => return,
            }
        }
    }

    fn table_row(&mut self, tab: char) -> Lex<Vec<Vec<Token>>> {
        let mut cells = Vec::new();
        let fonts = self.fonts;
        // Blanks at the start, even tabs between columns, do not count.
        self.skip_blanks();
        loop {
            let mut tokens = Vec::new();
            self.fonts = Default::default();
            if matches!(self.rest(), ['T', '{', ..]) {
                self.pos += 2;
                self.skip_blanks();
                self.end_line();
                while !(self.at_line_start() && matches!(self.rest(), ['T', '}', ..])) {
                    if self.pos >= self.src.len() {
                        return self.unexpected();
                    }
                    self.token(&mut tokens)?;
                }
                self.pos += 2;
                if !self.at_line_end() && self.peek() != Some(tab) {
                    self.skip_blanks();
                    if !self.at_line_end() {
                        return self.unexpected();
                    }
                }
            } else {
                // One backslash of every escape is lost before the cell is read as roff.
                let mid_line = !self.at_line_start();
                let mut text = Vec::new();
                while let Some(c) = self.peek().filter(|c| *c != '\n' && *c != tab) {
                    self.pos += 1;
                    if c == '\\' {
                        text.extend(self.peek());
                        self.pos += 1;
                    } else {
                        text.push(c);
                    }
                }
                self.nested(&text, mid_line, &mut tokens)?;
                if tokens.is_empty() {
                    tokens.push(Token::Text(Line::new()));
                }
            }
            cells.push(tokens);
            if self.peek() != Some(tab) {
                self.end_line();
                self.fonts = fonts;
                return Ok(cells);
            }
            self.pos += 1;
        }
    }
}

/// A token of mdoc input. Text lines are one token; macro lines are a macro,
/// its arguments and an end of line.
#[derive(Debug, Clone, PartialEq)]
pub enum Mdoc {
    Macro(String),
    Lit(String),
    Open(String),
    Middle(String),
    Close(String),
    Text(String),
    Blank,
    Eol,
}

/// Tokens of an mdoc document. `callable` tells whether an argument of a macro
/// is itself a macro.
pub fn tokenize_mdoc(src: &str, callable: &dyn Fn(&str, &str) -> bool) -> Result<Vec<Mdoc>> {
    let chars: Vec<char> = src.chars().collect();
    let include: Include = &|_, _| None;
    let mut lexer = Lexer::new(&chars, HashMap::new(), include, true);
    let mut out = Vec::new();
    match lexer.mdoc_tokens(&mut out, callable) {
        Ok(()) | Err(Stop::Silent) => Ok(out),
        Err(Stop::Error(e)) => Err(e),
    }
}

impl Lexer<'_> {
    fn mdoc_tokens(&mut self, out: &mut Vec<Mdoc>, callable: &dyn Fn(&str, &str) -> bool) -> Lex<()> {
        while let Some(c) = self.peek() {
            if c == '\n' {
                self.pos += 1;
                out.push(Mdoc::Blank);
            } else if c == '.' {
                self.pos += 1;
                if self.at_escape('"') {
                    self.skip_line();
                    continue;
                }
                self.mdoc_macro(out, callable)?;
            } else if self.at_escape('"') {
                self.skip_line();
                out.push(Mdoc::Blank);
            } else {
                let line = self.text(false)?;
                self.end_line();
                let text = plain(&line);
                out.push(if text.chars().all(is_blank) { Mdoc::Blank } else { Mdoc::Text(text) });
            }
        }
        Ok(())
    }

    fn mdoc_macro(&mut self, out: &mut Vec<Mdoc>, callable: &dyn Fn(&str, &str) -> bool) -> Lex<()> {
        let mut name = String::new();
        while let Some(c) = self.peek().filter(|c| c.is_alphanumeric() || *c == '%') {
            name.push(c);
            self.pos += 1;
        }
        if name.is_empty() {
            if self.at_line_end() {
                self.end_line();
                return Ok(());
            }
            return self.unexpected();
        }
        out.push(Mdoc::Macro(name.clone()));
        loop {
            self.skip_blanks();
            if self.at_line_end() {
                self.end_line();
                out.push(Mdoc::Eol);
                return Ok(());
            }
            let start = self.pos;
            let quoted = self.peek() == Some('"');
            let text = if quoted {
                match self.quoted_arg()? {
                    Some(l) => plain(&l),
                    None => return self.unexpected(),
                }
            } else {
                plain(&self.text(true)?)
            };
            // Escapes hide delimiters and macros.
            if self.src[start..self.pos].contains(&'\\') {
                out.push(Mdoc::Lit(text));
                continue;
            }
            out.push(match text.as_str() {
                "(" | "[" => Mdoc::Open(text),
                "|" => Mdoc::Middle(text),
                "." | "," | ":" | ";" | ")" | "]" | "?" | "!" => Mdoc::Close(text),
                t if callable(&name, t) => Mdoc::Macro(text),
                _ => Mdoc::Lit(text),
            });
        }
    }
}

/// Font selected by `\f`: the letters of its name decide.
fn font(name: &str) -> Option<Font> {
    if name.is_empty() || name == "P" {
        return None;
    }
    let has = |c: char| name.chars().any(|x| x.eq_ignore_ascii_case(&c));
    Some(Font { bold: has('b'), italic: has('i'), mono: has('c') })
}

/// The text of a line without fonts.
pub fn plain(line: &Line) -> String {
    line.iter()
        .filter_map(|p| match p {
            Part::Str(s) => Some(s.as_str()),
            _ => None,
        })
        .collect()
}
