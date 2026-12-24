// Ported from djot 0.1.4.3, module Djot.Inlines (https://hackage.haskell.org/package/djot).
// Copyright (c) 2023 John MacFarlane. MIT license; the text is in licenses/djot.txt.

//! Inline parsing.

use super::ast::{normalize_label, Attr, Inline, Inlines, Node, Pos, Target};
use super::attributes::{is_alnum, is_ws, parse_attributes};

/// A piece of the document with the position of its first character.
#[derive(Debug, Clone)]
pub struct Chunk {
    pub line: usize,
    pub column: usize,
    pub text: String,
}

fn is_special(b: u8) -> bool {
    matches!(
        b,
        b'[' | b']'
            | b'<'
            | b'>'
            | b'$'
            | b'!'
            | b'{'
            | b'}'
            | b':'
            | b'='
            | b'+'
            | b'-'
            | b'^'
            | b'~'
            | b'*'
            | b'_'
            | b'\''
            | b'"'
            | b'.'
            | b'|'
            | b'`'
            | b'\\'
            | b'\n'
            | b'\r'
    )
}

/// Characters that can close an open element, in the order they are tried.
const DELIMS: &[u8] = b"*+-=]^_~";

/// Set of open delimiters: bit `i` for `DELIMS[i]`, bit `i + 8` when it was
/// opened with a brace.
type Delims = u16;

fn delim_bit(brace: bool, c: u8) -> Delims {
    let i = DELIMS.iter().position(|d| *d == c).unwrap_or(0);
    1 << (i + if brace { 8 } else { 0 })
}

struct Parser<'a> {
    text: &'a str,
    s: &'a [u8],
    pos: usize,
    /// Offset, line and column of every chunk start.
    starts: Vec<(usize, usize, usize)>,
    delims: Delims,
    in_table: bool,
    sourcepos: bool,
}

pub fn parse_inlines(chunks: &[Chunk], sourcepos: bool) -> Inlines {
    let mut text = String::new();
    let mut starts = Vec::new();
    for (i, c) in chunks.iter().enumerate() {
        let t = if i + 1 == chunks.len() {
            c.text.trim_end_matches([' ', '\t', '\r', '\n'])
        } else {
            c.text.as_str()
        };
        if !t.is_empty() {
            starts.push((text.len(), c.line, c.column));
            text.push_str(t);
        }
    }
    let mut p = Parser::new(&text, starts, false, sourcepos);
    p.skip_ws();
    p.inlines()
}

/// Parses the cells of a table row, `None` if this is not a table row.
pub fn parse_table_cells(chunk: &Chunk, sourcepos: bool) -> Option<Vec<Inlines>> {
    let mut p = Parser::new(&chunk.text, vec![(0, chunk.line, chunk.column)], true, sourcepos);
    let mut cells = Vec::new();
    if !p.eat(b"|") {
        return None;
    }
    loop {
        let start = p.pos;
        p.skip_ws();
        let mut cell = p.inlines();
        if !p.eat(b"|") {
            p.pos = start;
            break;
        }
        if let Some(Node { x: Inline::Str(s), .. }) = cell.0.last_mut() {
            if s.ends_with(' ') {
                s.truncate(s.trim_end_matches(' ').len());
                if s.is_empty() {
                    cell.0.pop();
                }
            }
        }
        cells.push(cell);
    }
    p.skip_ws();
    (!cells.is_empty() && p.pos == p.s.len()).then_some(cells)
}

impl<'a> Parser<'a> {
    fn new(text: &'a str, starts: Vec<(usize, usize, usize)>, in_table: bool, sourcepos: bool) -> Self {
        Parser { text, s: text.as_bytes(), pos: 0, starts, delims: 0, in_table, sourcepos }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    fn at(&self, i: usize) -> Option<u8> {
        self.s.get(i).copied()
    }

    fn eat(&mut self, lit: &[u8]) -> bool {
        let ok = self.s[self.pos..].starts_with(lit);
        if ok {
            self.pos += lit.len();
        }
        ok
    }

    fn skip_while(&mut self, f: impl Fn(u8) -> bool) -> &'a str {
        let start = self.pos;
        while self.peek().is_some_and(&f) {
            self.pos += 1;
        }
        &self.text[start..self.pos]
    }

    fn skip_ws(&mut self) {
        self.skip_while(is_ws);
    }

    fn skip_blanks(&mut self) {
        self.skip_while(|b| b == b' ' || b == b'\t');
    }

    fn endline(&mut self) -> bool {
        if self.eat(b"\r") {
            self.eat(b"\n");
            true
        } else {
            self.eat(b"\n")
        }
    }

    /// The previous byte within the current chunk.
    fn prev(&self) -> Option<u8> {
        if self.pos == 0 || self.starts.binary_search_by_key(&self.pos, |s| s.0).is_ok() {
            None
        } else {
            self.at(self.pos - 1)
        }
    }

    fn after_ws(&self) -> bool {
        self.prev().is_none_or(is_ws)
    }

    /// Line and column of an offset.
    fn position(&self, pos: usize) -> (usize, usize) {
        let i = self.starts.partition_point(|s| s.0 <= pos);
        let Some(&(start, mut line, mut col)) = i.checked_sub(1).and_then(|i| self.starts.get(i)) else {
            return (1, 0);
        };
        for c in self.text[start..pos].chars() {
            match c {
                '\n' => {
                    line += 1;
                    col = 1;
                }
                '\t' => col += 4 - (col.max(1) - 1) % 4,
                _ => col += 1,
            }
        }
        (line, col)
    }

    fn inlines(&mut self) -> Inlines {
        let mut out = Inlines::default();
        while let Some(x) = self.inline() {
            out.append(x);
        }
        out
    }

    /// Runs `f`, going back to where it started when it returns `None`.
    fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let (pos, delims) = (self.pos, self.delims);
        let r = f(self);
        if r.is_none() {
            self.pos = pos;
            self.delims = delims;
        }
        r
    }

    fn inline(&mut self) -> Option<Inlines> {
        let start = self.pos;
        let mut res = self.inline_without_attributes()?;
        if self.sourcepos {
            let (l1, c1) = self.position(start);
            let (l2, c2) = self.position(self.pos);
            let pos = Some(Pos(l1, c1, l2, c2.wrapping_sub(1)));
            res.0.iter_mut().for_each(|n| n.pos = pos);
        }
        Some(self.optional_attributes(res).unwrap_or_else(|r| r))
    }

    /// Attributes following an element. `Err` gives back the elements when
    /// there are none.
    fn optional_attributes(&mut self, mut ils: Inlines) -> Result<Inlines, Inlines> {
        let mut attr = Attr::default();
        let mut found = false;
        while let Some(a) = self.attributes() {
            attr = attr.combine(a);
            found = true;
        }
        if !found {
            return Err(ils);
        }
        if attr.0.is_empty() {
            return Ok(ils);
        }
        let Some(last) = ils.0.last_mut() else {
            return Ok(ils);
        };
        match &mut last.x {
            Inline::Str(s) if s.bytes().any(is_ws) => {
                let cut = s.rfind([' ', '\t', '\r', '\n']).map_or(0, |i| i + 1);
                if cut < s.len() {
                    let word = s.split_off(cut);
                    let mut node = Node::new(Inline::Str(word));
                    if let Some(Pos(sl, sc, el, ec)) = last.pos {
                        let len = super::ast::width(s);
                        last.pos = Some(Pos(sl, sc, sl, sc + len));
                        node.pos = Some(Pos(sl, sc + len + 1, el, ec));
                    }
                    node.attr = attr;
                    ils.0.push(node);
                }
            }
            _ => last.attr = std::mem::take(&mut last.attr).combine(attr),
        }
        Ok(ils)
    }

    fn attributes(&mut self) -> Option<Attr> {
        if self.peek() != Some(b'{') {
            return None;
        }
        let (a, n) = parse_attributes(&self.s[self.pos..])?;
        self.pos += n;
        Some(a)
    }

    fn inline_without_attributes(&mut self) -> Option<Inlines> {
        let c = self.peek()?;
        if !is_special(c) {
            return Some(Inlines::str(self.skip_while(|b| !is_special(b))));
        }
        if self.closer() {
            return None;
        }
        let parsed = match c {
            b'\\' => Some(self.escaped()),
            b'[' => self.footnote_reference().or_else(|| self.link_or_span()),
            b'<' => self.attempt(Self::autolink),
            b'!' => self.attempt(Self::image),
            b'_' | b'*' | b'^' | b'~' => self.between(c),
            b'{' => self.braced(),
            b'`' => Some(self.verbatim()),
            b':' => self.attempt(Self::symbol),
            b'$' => self.attempt(Self::math),
            b'"' => Some(self.double_quote()),
            b'\'' => Some(self.single_quote()),
            b'-' => self.hyphens(),
            b'.' => self.eat(b"...").then(|| Inlines::str("\u{2026}")),
            b'\n' | b'\r' => {
                self.endline();
                self.skip_blanks();
                Some(if self.pos == self.s.len() { Inlines::default() } else { Inline::SoftBreak.into() })
            }
            _ => None,
        };
        parsed.or_else(|| {
            if self.in_table && c == b'|' {
                return None;
            }
            self.pos += 1;
            Some(if c == b'\r' { Inlines::default() } else { Inlines::str(&self.text[self.pos - 1..self.pos]) })
        })
    }

    fn braced(&mut self) -> Option<Inlines> {
        if let Some(c @ (b'_' | b'*' | b'=' | b'+' | b'-' | b'^' | b'~')) = self.at(self.pos + 1) {
            if let Some(x) = self.between(c) {
                return Some(x);
            }
        }
        match self.at(self.pos + 1) {
            Some(b'"') => return Some(self.double_quote()),
            Some(b'\'') => return Some(self.single_quote()),
            _ => {}
        }
        self.attributes().map(|_| Inlines::default())
    }

    fn escaped(&mut self) -> Inlines {
        self.pos += 1;
        match self.peek() {
            Some(c) if c.is_ascii_punctuation() => {
                self.pos += 1;
                Inlines::str(&self.text[self.pos - 1..self.pos])
            }
            Some(c @ (b' ' | b'\t')) => {
                self.pos += 1;
                let mark = self.pos;
                self.skip_blanks();
                if self.endline() {
                    self.skip_blanks();
                    return Inline::HardBreak.into();
                }
                self.pos = mark;
                if c == b' ' {
                    Inline::NonBreakingSpace.into()
                } else {
                    Inlines::str("\\\t")
                }
            }
            Some(b'\r' | b'\n') => {
                self.endline();
                self.skip_blanks();
                Inline::HardBreak.into()
            }
            _ => Inlines::str("\\"),
        }
    }

    fn symbol(&mut self) -> Option<Inlines> {
        self.pos += 1;
        let name = self.skip_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'_'));
        (!name.is_empty() && self.eat(b":")).then(|| Inline::Symbol(name.to_string()).into())
    }

    fn math(&mut self) -> Option<Inlines> {
        self.pos += 1;
        let display = self.eat(b"$");
        if self.peek() != Some(b'`') {
            return None;
        }
        let mut verb = self.verbatim();
        match verb.0.pop() {
            Some(Node { x: Inline::Verbatim(s), .. }) => Some(Inline::Math(display, s).into()),
            Some(other) => {
                let mut out = Inlines::str(if display { "$$" } else { "$" });
                out.push(other);
                Some(out)
            }
            None => None,
        }
    }

    /// Whether an open element is closed here.
    fn closer(&self) -> bool {
        let Some(c) = self.peek() else { return false };
        if self.delims == 0 || !DELIMS.contains(&c) {
            return false;
        }
        let brace = if self.delims & delim_bit(false, c) != 0 {
            false
        } else if self.delims & delim_bit(true, c) != 0 {
            true
        } else {
            return false;
        };
        !brace || self.at(self.pos + 1) == Some(b'}')
    }

    fn between(&mut self, c: u8) -> Option<Inlines> {
        let start = self.pos;
        let left_brace = self.eat(b"{");
        let next = self.at(self.pos + 1);
        let ok = self.peek() == Some(c)
            && next != Some(b'}')
            && (left_brace || (!matches!(c, b'=' | b'+' | b'-') && !next.is_some_and(is_ws)));
        if ok {
            self.pos += 1;
        }
        // `*{.foo}` does not start emphasis.
        if !ok || (self.peek() == Some(b'{') && parse_attributes(&self.s[self.pos..]).is_some()) {
            self.pos = start;
            return None;
        }
        let starter = &self.text[start..self.pos];
        let old = self.delims;
        self.delims |= delim_bit(left_brace, c);
        let Some(mut ils) = self.inline().or_else(|| self.between(c)) else {
            self.delims = old;
            self.pos = start;
            return None;
        };
        while let Some(x) = self.inline() {
            ils.append(x);
        }
        self.delims = old;
        let after_ws = self.after_ws();
        let next = self.at(self.pos + 1);
        if self.peek() == Some(c) && (if left_brace { next == Some(b'}') } else { !after_ws && next != Some(b'}') }) {
            self.pos += if left_brace { 2 } else { 1 };
            let x = match c {
                b'_' => Inline::Emph(ils),
                b'*' => Inline::Strong(ils),
                b'^' => Inline::Superscript(ils),
                b'~' => Inline::Subscript(ils),
                b'=' => Inline::Highlight(ils),
                b'+' => Inline::Insert(ils),
                _ => Inline::Delete(ils),
            };
            return Some(x.into());
        }
        let mut out = Inlines::str(starter);
        out.append(ils);
        Some(out)
    }

    fn verbatim(&mut self) -> Inlines {
        let ticks = self.skip_while(|b| b == b'`').len();
        let start = self.pos;
        let mut end;
        loop {
            self.skip_while(|b| b != b'`');
            end = self.pos;
            let n = self.skip_while(|b| b == b'`').len();
            if n == ticks || n == 0 {
                break;
            }
        }
        let mut s = &self.text[start..end];
        if s.ends_with(' ') && s.trim_end_matches(' ').ends_with('`') {
            s = &s[..s.len() - 1];
        }
        if s.starts_with(' ') && s.trim_start_matches(' ').starts_with('`') {
            s = &s[1..];
        }
        let raw = self.attempt(|p| {
            if !p.eat(b"{=") {
                return None;
            }
            let f = p.skip_while(|b| b != b'}' && !is_ws(b));
            p.eat(b"}").then_some(f)
        });
        match raw {
            Some(f) => Inline::RawInline(f.to_string(), s.to_string()),
            None => Inline::Verbatim(s.to_string()),
        }
        .into()
    }

    fn footnote_reference(&mut self) -> Option<Inlines> {
        self.attempt(|p| {
            if !p.eat(b"[^") {
                return None;
            }
            let label = p.skip_while(|b| b != b']');
            p.eat(b"]").then(|| Inline::FootnoteReference(label.to_string()).into())
        })
    }

    /// Bracketed content; `Err` holds it as text when the bracket never closes.
    fn bracketed(&mut self) -> Option<Result<Inlines, Inlines>> {
        if !self.eat(b"[") {
            return None;
        }
        let old = self.delims;
        self.delims |= delim_bit(false, b']');
        let ils = self.inlines();
        self.delims = old;
        Some(if self.eat(b"]") {
            Ok(ils)
        } else {
            let mut out = Inlines::str("[");
            out.append(ils);
            Err(out)
        })
    }

    fn image(&mut self) -> Option<Inlines> {
        self.pos += 1;
        let prefixed = |s: &str, x: Inlines| {
            let mut out = Inlines::str(s);
            out.append(x);
            out
        };
        Some(match self.bracketed()? {
            Err(ils) => prefixed("!", ils),
            Ok(ils) => {
                if self.peek() == Some(b'{') {
                    return Some(match self.optional_attributes(Inline::Span(ils).into()) {
                        Ok(span) => prefixed("!", span),
                        Err(mut span) => match span.0.pop().map(|n| n.x) {
                            Some(Inline::Span(ils)) => closed_brackets("![", ils),
                            _ => span,
                        },
                    });
                }
                match self.target(&ils) {
                    Some(t) => Inline::Image(ils, t).into(),
                    None => closed_brackets("![", ils),
                }
            }
        })
    }

    fn link_or_span(&mut self) -> Option<Inlines> {
        Some(match self.bracketed()? {
            Err(ils) => ils,
            Ok(ils) if self.peek() == Some(b'{') => Inline::Span(ils).into(),
            Ok(ils) => match self.target(&ils) {
                Some(t) => Inline::Link(ils, t).into(),
                None => closed_brackets("[", ils),
            },
        })
    }

    fn autolink(&mut self) -> Option<Inlines> {
        self.pos += 1;
        let s = self.skip_while(|b| b != b'>' && b != b'<');
        if s.is_empty() || !self.eat(b">") {
            return None;
        }
        let url = s.replace(['\n', '\r'], "");
        let is_email = url.as_bytes().windows(2).any(|w| w[1] == b'@' && w[0] != b':');
        if is_email {
            Some(Inline::EmailLink(url).into())
        } else {
            url.contains([':', '.']).then(|| Inline::UrlLink(url).into())
        }
    }

    fn target(&mut self, description: &Inlines) -> Option<Target> {
        self.attempt(Self::destination).or_else(|| self.attempt(|p| p.reference(description)))
    }

    /// A parenthesized URL, which may contain balanced parentheses.
    fn destination(&mut self) -> Option<Target> {
        if !self.eat(b"(") {
            return None;
        }
        let start = self.pos;
        let mut level = 0i64;
        loop {
            match self.peek()? {
                b')' if level == 0 => break,
                b')' => level -= 1,
                b'(' => level += 1,
                b'\\' => {
                    self.pos += 1;
                    // Continuation bytes are skipped as ordinary characters.
                    self.peek()?;
                }
                _ => {}
            }
            self.pos += 1;
        }
        let mut url = String::new();
        let mut escaped = false;
        for c in self.text[start..self.pos].chars() {
            match c {
                '\n' | '\r' => {}
                '\\' if !escaped => escaped = true,
                _ => {
                    url.push(c);
                    escaped = false;
                }
            }
        }
        self.pos += 1;
        Some(Target::Direct(url))
    }

    fn reference(&mut self, description: &Inlines) -> Option<Target> {
        if !self.eat(b"[") {
            return None;
        }
        let start = self.pos;
        while self.pos - start < 400 && self.peek().is_some_and(|b| b != b'[' && b != b']') {
            self.pos += 1;
        }
        if self.peek() != Some(b']') {
            return None;
        }
        let label = &self.text[start..self.pos];
        self.pos += 1;
        Some(Target::Reference(if label.is_empty() {
            normalize_label(&description.plain_text())
        } else {
            normalize_label(label)
        }))
    }

    /// Length of a quote mark with optional braces, whether each brace is there.
    fn quote_mark(&self, q: u8) -> Option<(usize, bool, bool)> {
        let left = self.peek() == Some(b'{');
        let i = self.pos + usize::from(left);
        if self.at(i) != Some(q) {
            return None;
        }
        let right = self.at(i + 1) == Some(b'}');
        Some((i + 1 + usize::from(right) - self.pos, left, right))
    }

    fn closes_double(&self) -> Option<usize> {
        let (n, left, right) = self.quote_mark(b'"')?;
        let ws_after = self.at(self.pos + n).is_some_and(is_ws);
        (!left && (right || !self.after_ws() || ws_after)).then_some(n)
    }

    fn double_quote(&mut self) -> Inlines {
        if let Some((n, left, right)) = self.quote_mark(b'"') {
            if left || !right {
                self.pos += n;
                return self.quoted(Self::closes_double, Inline::DoubleQuoted, "\u{201C}");
            }
        }
        self.pos += 1;
        Inlines::str("\u{201D}")
    }

    fn quoted(
        &mut self,
        closes: impl Fn(&Self) -> Option<usize>,
        build: impl Fn(Inlines) -> Inline,
        unclosed: &str,
    ) -> Inlines {
        let mut content = Inlines::default();
        loop {
            if let Some(n) = closes(self) {
                self.pos += n;
                return build(content).into();
            }
            match self.inline() {
                Some(x) => content.append(x),
                None => break,
            }
        }
        let mut out = Inlines::str(unclosed);
        out.append(content);
        out
    }

    fn closes_single(&self) -> Option<usize> {
        let (n, left, right) = self.quote_mark(b'\'')?;
        let alnum_after = self.text[self.pos + n..].chars().next().is_some_and(char::is_alphanumeric);
        (!left && (right || !(self.after_ws() || alnum_after))).then_some(n)
    }

    fn single_quote(&mut self) -> Inlines {
        let open_context = matches!(
            self.prev().unwrap_or(b'\n'),
            b'\t' | b'\r' | b'\n' | b' ' | b'"' | b'\'' | b'(' | b'[' | 0
        );
        if let Some((n, left, right)) = self.quote_mark(b'\'') {
            if left || (open_context && !right) {
                self.pos += n;
                return self.quoted(Self::closes_single, Inline::SingleQuoted, "\u{2019}");
            }
        }
        self.pos += self.closes_single().unwrap_or(1);
        Inlines::str("\u{2019}")
    }

    fn hyphens(&mut self) -> Option<Inlines> {
        let start = self.pos;
        while self.peek() == Some(b'-') && self.at(self.pos + 1) != Some(b'}') {
            self.pos += 1;
        }
        let n = self.pos - start;
        let (em, en) = match n {
            0 => return None,
            1 => return Some(Inlines::str("-")),
            _ if n.is_multiple_of(3) => (n / 3, 0),
            _ if n.is_multiple_of(2) => (0, n / 2),
            _ if n % 3 == 2 => (n / 3, 1),
            _ => (n / 3 - 1, 2),
        };
        Some(Inlines::str(&("\u{2014}".repeat(em) + &"\u{2013}".repeat(en))))
    }
}

fn closed_brackets(open: &str, content: Inlines) -> Inlines {
    let mut out = Inlines::str(open);
    out.append(content);
    out.append(Inlines::str("]"));
    out
}

/// Whether `b` may appear in an ordered list marker.
pub fn is_marker_byte(b: u8) -> bool {
    b.is_ascii() && is_alnum(b)
}
