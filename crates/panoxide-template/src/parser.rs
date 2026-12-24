//! Template parser.
//!
//! Ported from doctemplates 0.12 (`Text.DocTemplates.Parser`).
//! Copyright (C) 2009-2019 John MacFarlane. License: BSD-3-Clause
//! (see `licenses/doctemplates.txt`).

use crate::engine::{Align, Pipe, Template, Variable};
use panoxide_core::{Error, Result};
use panoxide_layout::{literal, Doc};

const RESERVED: &[&str] = &["if", "else", "endif", "elseif", "for", "endfor", "sep", "it"];

#[derive(Debug, Clone, Copy, PartialEq)]
struct Pos {
    i: usize,
    line: usize,
    col: usize,
}

/// Loads a partial, given its path relative to the main template's directory.
pub type Partials<'a> = &'a dyn Fn(&str) -> Result<String>;

struct Parser<'a> {
    src: Vec<char>,
    path: String,
    pos: Pos,
    depth: usize,
    breaking: bool,
    first_nonspace: (usize, usize),
    nested_col: Option<usize>,
    in_directive: bool,
    partials: Partials<'a>,
}

/// Closing delimiter of a directive.
#[derive(Clone, Copy, PartialEq)]
enum Closer {
    Dollar,
    Brace,
}

pub fn parse(path: &str, text: &str, partials: Partials) -> Result<Template> {
    parse_nested(path, text, partials, 1)
}

fn parse_nested(path: &str, text: &str, partials: Partials, depth: usize) -> Result<Template> {
    let mut p = Parser {
        src: text.chars().collect(),
        path: path.to_string(),
        pos: Pos { i: 0, line: 1, col: 1 },
        depth,
        breaking: false,
        first_nonspace: (1, 1),
        nested_col: None,
        in_directive: false,
        partials,
    };
    let t = p.template()?;
    if p.pos.i < p.src.len() {
        return Err(p.error(None));
    }
    Ok(t)
}

impl Parser<'_> {
    fn error(&self, extra: Option<String>) -> Error {
        let unexpected = match self.peek() {
            Some(c) => format!("unexpected {:?}", c.to_string()),
            None => "unexpected end of input".into(),
        };
        let name = if self.path.is_empty() { String::new() } else { format!("{:?} ", self.path) };
        let extra = extra.map(|e| format!("\n{e}")).unwrap_or_default();
        Error::Template(format!("{name}(line {}, column {}):\n{unexpected}{extra}", self.pos.line, self.pos.col))
    }

    fn peek(&self) -> Option<char> {
        self.src.get(self.pos.i).copied()
    }

    fn looking_at(&self, s: &str) -> bool {
        let mut it = self.src[self.pos.i..].iter();
        s.chars().all(|c| it.next() == Some(&c))
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos.i += 1;
        match c {
            '\n' => {
                self.pos.line += 1;
                self.pos.col = 1;
            }
            '\t' => self.pos.col += 8 - (self.pos.col - 1) % 8,
            _ => self.pos.col += 1,
        }
        Some(c)
    }

    fn eat(&mut self, s: &str) -> bool {
        let ok = self.looking_at(s);
        if ok {
            for _ in s.chars() {
                self.bump();
            }
        }
        ok
    }

    fn take_while(&mut self, f: impl Fn(char) -> bool) -> String {
        let mut s = String::new();
        while let Some(c) = self.peek().filter(|&c| f(c)) {
            s.push(c);
            self.bump();
        }
        s
    }

    fn skip_blanks(&mut self) {
        self.take_while(|c| c == ' ' || c == '\t');
    }

    fn here(&self) -> (usize, usize) {
        (self.pos.line, self.pos.col)
    }

    /// Runs `f`, restoring the position when it returns `None`.
    fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let start = self.pos;
        let r = f(self);
        if r.is_none() {
            self.pos = start;
        }
        r
    }

    fn line_ending(&mut self) -> Option<&'static str> {
        ["\n", "\r\n", "\r"].into_iter().find(|e| self.eat(e))
    }

    fn at_line_end(&self) -> bool {
        matches!(self.peek(), None | Some('\n' | '\r'))
    }

    /// A line ending plus the indentation belonging to an enclosing `$^$`.
    /// Fails when the next line is indented less, which ends the nested part.
    fn endline(&mut self) -> Option<&'static str> {
        self.attempt(|p| {
            let nl = p.line_ending()?;
            if let Some(col) = p.nested_col {
                while p.pos.col < col && matches!(p.peek(), Some(' ' | '\t')) {
                    p.bump();
                }
                if !p.in_directive && p.pos.col < col {
                    return None;
                }
            }
            Some(nl)
        })
    }

    fn skip_endline(&mut self) -> bool {
        if self.endline().is_none() {
            return false;
        }
        let start = self.pos;
        self.skip_blanks();
        self.first_nonspace = self.here();
        self.pos = start;
        true
    }

    fn template(&mut self) -> Result<Template> {
        let mut out = Vec::new();
        self.comments();
        loop {
            let t = if let Some(t) = self.lit() {
                t
            } else if let Some(t) = self.newline() {
                t
            } else if let Some(t) = self.directive()? {
                t
            } else if self.eat("$$") {
                self.pos.col -= 1;
                Template::Literal(literal("$"))
            } else {
                break;
            };
            out.push(t);
            self.comments();
        }
        Ok(seq(out))
    }

    fn comments(&mut self) {
        while self.looking_at("$--") {
            let col = self.pos.col;
            self.take_while(|c| c != '\n');
            // A comment starting in the first column includes its line ending.
            if col == 1 {
                self.line_ending();
            }
        }
    }

    fn newline(&mut self) -> Option<Template> {
        let nl = self.endline()?;
        let blanks = self.take_while(|c| c == ' ' || c == '\t');
        self.first_nonspace = self.here();
        Some(Template::Literal(if self.breaking { Doc::BreakingSpace } else { literal(&format!("{nl}{blanks}")) }))
    }

    fn lit(&mut self) -> Option<Template> {
        let s = self.take_while(|c| !matches!(c, '$' | '\n' | '\r'));
        if s.is_empty() {
            return None;
        }
        if s.chars().all(|c| c == ' ' || c == '\t') && self.pos.line == 1 {
            self.first_nonspace = self.here();
        }
        if !self.breaking {
            return Some(Template::Literal(literal(&s)));
        }
        let mut d = Doc::Empty;
        let mut rest = s.as_str();
        while !rest.is_empty() {
            let spacy = |c: char| c == ' ' || c == '\t';
            let n = rest.find(spacy).unwrap_or(rest.len());
            d += literal(&rest[..n]);
            let after = rest[n..].trim_start_matches(spacy);
            if after.len() < rest.len() - n {
                d += Doc::BreakingSpace;
            }
            rest = after;
        }
        Some(Template::Literal(d))
    }

    fn open(&mut self) -> Option<Closer> {
        if self.looking_at("$") && !self.looking_at("$$") && !self.looking_at("${") {
            self.bump();
            Some(Closer::Dollar)
        } else if self.looking_at("${") && !self.looking_at("${}") {
            self.eat("${");
            Some(Closer::Brace)
        } else {
            None
        }
    }

    fn close(&mut self, c: Closer) -> bool {
        self.eat(if c == Closer::Dollar { "$" } else { "}" })
    }

    /// `$keyword$`
    fn keyword(&mut self, kw: &str) -> bool {
        self.attempt(|p| {
            let c = p.open()?;
            p.skip_blanks();
            p.eat(kw).then_some(())?;
            p.skip_blanks();
            p.close(c).then_some(())
        })
        .is_some()
    }

    /// `$keyword(variable)$`. Malformed variables are errors once the parenthesis is open.
    fn keyword_with_var(&mut self, kw: &str) -> Result<Option<Variable>> {
        let start = self.pos;
        let Some(c) = self.open() else { return Ok(None) };
        self.skip_blanks();
        if !(self.eat(kw) && self.eat("(")) {
            self.pos = start;
            return Ok(None);
        }
        let v = self.var()?;
        let ok = v.is_some() && self.eat(")") && {
            self.skip_blanks();
            self.close(c)
        };
        if ok {
            Ok(v)
        } else {
            Err(self.error(None))
        }
    }

    fn directive(&mut self) -> Result<Option<Template>> {
        if let Some(v) = self.keyword_with_var("if")? {
            let old = std::mem::replace(&mut self.in_directive, true);
            let multiline = self.skip_endline();
            let then = self.template()?;
            let otherwise = self.else_branch(multiline)?;
            if !self.keyword("endif") {
                return Err(self.error(None));
            }
            if multiline {
                self.skip_endline();
            }
            self.in_directive = old;
            return Ok(Some(Template::Conditional(v, Box::new(then), Box::new(otherwise))));
        }
        if let Some(v) = self.keyword_with_var("for")? {
            let old = std::mem::replace(&mut self.in_directive, true);
            let multiline = self.skip_endline();
            let body = self.template()?;
            let mut sep = Template::Empty;
            if self.keyword("sep") {
                if multiline {
                    self.skip_endline();
                }
                sep = self.template()?;
            }
            if !self.keyword("endfor") {
                return Err(self.error(None));
            }
            if multiline {
                self.skip_endline();
            }
            self.in_directive = old;
            return Ok(Some(Template::Iterate(v, Box::new(body), Box::new(sep))));
        }
        if self.keyword("~") {
            self.breaking = !self.breaking;
            return Ok(Some(Template::Empty));
        }
        let col = self.pos.col;
        if self.keyword("^") {
            return self.nested(col).map(Some);
        }
        if let Some(t) = self.bare_partial()? {
            return Ok(Some(t));
        }
        self.interpolation()
    }

    fn else_branch(&mut self, multiline: bool) -> Result<Template> {
        if self.keyword("else") {
            if multiline {
                self.skip_endline();
            }
            return self.template();
        }
        if let Some(v) = self.keyword_with_var("elseif")? {
            let multiline = self.skip_endline();
            let then = self.template()?;
            let otherwise = self.else_branch(multiline)?;
            return Ok(Template::Conditional(v, Box::new(then), Box::new(otherwise)));
        }
        Ok(Template::Empty)
    }

    fn nested(&mut self, col: usize) -> Result<Template> {
        let old = self.nested_col.replace(col);
        let mut parts = vec![self.template()?];
        loop {
            // Blank lines continue the nested part if indented text follows.
            let (start, first_nonspace) = (self.pos, self.first_nonspace);
            let mut blanks = Vec::new();
            while let Some(nl) = self.attempt(|p| {
                let nl = p.line_ending()?;
                p.at_line_end().then_some(nl)
            }) {
                blanks.push(Template::Literal(literal(nl)));
            }
            if blanks.is_empty() {
                self.pos = start;
                self.first_nonspace = first_nonspace;
                break;
            }
            let before = self.pos;
            let more = self.template()?;
            parts.extend(blanks);
            parts.push(more);
            if self.pos == before && self.peek().is_none() {
                break;
            }
        }
        self.nested_col = old;
        Ok(Template::Nested(Box::new(seq(parts))))
    }

    fn interpolation(&mut self) -> Result<Option<Template>> {
        let start = self.pos;
        let begin = self.here();
        let Some(closer) = self.open() else { return Ok(None) };
        self.skip_blanks();
        let var = match self.var() {
            Ok(Some(v)) if self.peek() != Some('(') => v,
            Ok(_) => {
                self.pos = start;
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let t = if self.eat(":") {
            let Some(name) = self.partial_name() else { return Err(self.error(None)) };
            self.partial(Some(var), &name)?
        } else if let Some(sep) = self.separator() {
            let it = Variable { parts: vec!["it".into()], pipes: Vec::new() };
            Template::Iterate(var, Box::new(Template::Interpolate(it)), Box::new(sep))
        } else {
            Template::Interpolate(var)
        };
        let plain = matches!(&t, Template::Interpolate(v) if v.pipes.is_empty());
        self.skip_blanks();
        if !self.close(closer) {
            let expected = format!(
                "expecting \".\", \"/\", \"(\", \":\", \"[\" or \"{}\"",
                if closer == Closer::Brace { '}' } else { '$' }
            );
            return Err(self.error(plain.then_some(expected)));
        }
        Ok(Some(self.handle_nesting(false, begin, t)))
    }

    fn bare_partial(&mut self) -> Result<Option<Template>> {
        let begin = self.here();
        let Some((closer, name)) = self.attempt(|p| {
            let c = p.open()?;
            p.skip_blanks();
            Some((c, p.partial_name()?))
        }) else {
            return Ok(None);
        };
        let t = self.partial(None, &name)?;
        self.skip_blanks();
        if !self.close(closer) {
            return Err(self.error(None));
        }
        Ok(Some(self.handle_nesting(true, begin, t)))
    }

    /// A directive alone on its line indents all lines of its value.
    fn handle_nesting(&mut self, eat_endline: bool, begin: (usize, usize), t: Template) -> Template {
        let begins_line = self.first_nonspace == begin;
        let ends_line = self.at_line_end();
        if eat_endline && begins_line {
            self.skip_endline();
        }
        if !(begins_line && ends_line) || begin.1 == 1 || self.nested_col == Some(begin.1) {
            return t;
        }
        match t {
            Template::Nested(_) => t,
            t => Template::Nested(Box::new(t)),
        }
    }

    fn partial_name(&mut self) -> Option<String> {
        self.attempt(|p| {
            let s = p.take_while(|c| c.is_alphanumeric() || "_-./\\".contains(c));
            (!s.is_empty() && p.eat("()")).then_some(s)
        })
    }

    fn partial(&mut self, var: Option<Variable>, name: &str) -> Result<Template> {
        let sep = self.separator().unwrap_or(Template::Empty);
        let path = partial_path(&self.path, name);
        let t = if self.depth > 50 {
            Template::Literal(literal("(loop)"))
        } else {
            let text = (self.partials)(&path)?;
            let text = text.strip_suffix('\n').unwrap_or(&text);
            parse_nested(&path, text, self.partials, self.depth + 1)?
        };
        let mut pipes = Vec::new();
        while let Some(p) = self.pipe()? {
            pipes.push(p);
        }
        let t = Template::Partial(pipes, Box::new(t));
        Ok(match var {
            Some(v) => Template::Iterate(v, Box::new(t), Box::new(sep)),
            None => t,
        })
    }

    fn separator(&mut self) -> Option<Template> {
        self.attempt(|p| {
            p.eat("[").then_some(())?;
            let s = p.take_while(|c| c != ']');
            p.eat("]").then_some(Template::Literal(literal(&s)))
        })
    }

    fn ident(&mut self) -> Option<String> {
        self.attempt(|p| {
            p.peek().filter(|c| c.is_alphabetic())?;
            let s = p.take_while(|c| c.is_alphanumeric() || c == '_' || c == '-');
            (!RESERVED.contains(&s.as_str())).then_some(s)
        })
    }

    fn var(&mut self) -> Result<Option<Variable>> {
        let first = match self.ident() {
            Some(s) => s,
            None if self.eat("it") => "it".to_string(),
            None => return Ok(None),
        };
        let mut parts = vec![first];
        while self.eat(".") {
            match self.ident() {
                Some(s) => parts.push(s),
                None => return Err(self.error(None)),
            }
        }
        let mut pipes = Vec::new();
        while let Some(p) = self.pipe()? {
            pipes.push(p);
        }
        Ok(Some(Variable { parts, pipes }))
    }

    fn pipe(&mut self) -> Result<Option<Pipe>> {
        if !self.eat("/") {
            return Ok(None);
        }
        let name = self.take_while(char::is_alphabetic);
        Ok(Some(match name.as_str() {
            "uppercase" => Pipe::Uppercase,
            "lowercase" => Pipe::Lowercase,
            "pairs" => Pipe::Pairs,
            "length" => Pipe::Length,
            "alpha" => Pipe::Alpha,
            "roman" => Pipe::Roman,
            "reverse" => Pipe::Reverse,
            "first" => Pipe::First,
            "rest" => Pipe::Rest,
            "last" => Pipe::Last,
            "allbutlast" => Pipe::AllButLast,
            "chomp" => Pipe::Chomp,
            "nowrap" => Pipe::NoWrap,
            "left" => self.block(Align::Left)?,
            "right" => self.block(Align::Right)?,
            "center" => self.block(Align::Center)?,
            "" => return Err(self.error(None)),
            _ => return Err(self.error(Some(format!("Unknown pipe {name}")))),
        }))
    }

    fn block(&mut self, align: Align) -> Result<Pipe> {
        let blank = self.take_while(char::is_whitespace);
        let digits = self.take_while(|c| c.is_ascii_digit());
        let (false, Ok(width)) = (blank.is_empty(), digits.parse()) else {
            return Err(self.error(Some("expecting integer parameter for pipe".into())));
        };
        self.take_while(char::is_whitespace);
        let left = self.border()?;
        let right = self.border()?;
        Ok(Pipe::Block(align, width, left, right))
    }

    fn border(&mut self) -> Result<String> {
        let mut s = String::new();
        if self.eat("\"") {
            loop {
                match self.bump() {
                    Some('"') => break,
                    Some('\\') => s.extend(self.bump()),
                    Some(c) => s.push(c),
                    None => return Err(self.error(None)),
                }
            }
            self.take_while(char::is_whitespace);
        }
        Ok(s)
    }
}

fn seq(mut v: Vec<Template>) -> Template {
    v.retain(|t| !matches!(t, Template::Empty));
    match v.len() {
        0 => Template::Empty,
        1 => v.pop().unwrap(),
        _ => Template::Concat(v),
    }
}

/// Partials live next to the template and share its extension unless they name one.
fn partial_path(template: &str, name: &str) -> String {
    let dir = template.rfind(std::path::is_separator).map_or("", |i| &template[..=i]);
    let base = &template[dir.len()..];
    let has_ext = name.rsplit(std::path::is_separator).next().unwrap_or(name).contains('.');
    match base.rfind('.') {
        Some(i) if !has_ext => format!("{dir}{name}{}", &base[i..]),
        _ => format!("{dir}{name}"),
    }
}
