//! Parser for typst source.
//!
//! Ported from typst-hs 0.12 (module `Typst.Parse`), including its
//! committed-choice behaviour: a parser that fails after consuming input makes
//! the enclosing alternative fail too, unless wrapped in [`Parser::attempt`].
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.

use super::chars::{is_alnum, is_ident_continue, is_ident_start, is_letter, is_space};
use super::syntax::*;
use std::collections::HashMap;
use std::rc::Rc;

/// Failure marker; the parser records where it happened.
#[derive(Debug, Clone, Copy)]
pub struct Fail;
type P<T> = Result<T, Fail>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct State {
    at_start: bool,
    /// Newlines count as whitespace when positive.
    allow_newlines: u32,
    /// Where the whitespace skipped last began.
    space_before: Option<u32>,
    /// End of the last math token, and whether it can be called like a function.
    last_math: Option<(u32, bool)>,
    content_nesting: u32,
    bracket_nesting: i32,
}

type Memo<T> = HashMap<(u32, State), (P<T>, u32, State)>;

struct Parser<'a> {
    src: &'a str,
    file: Rc<str>,
    pos: usize,
    st: State,
    furthest: usize,
    /// Set when the input needs something panoxide cannot represent.
    unsupported: Option<String>,
    column_cache: (usize, usize),
    line_starts: Vec<usize>,
    math_memo: Memo<Markup>,
    paren_memo: Memo<Expr>,
    depth: u32,
}

/// Nesting beyond this is reported as a parse error.
const MAX_DEPTH: u32 = 2000;

pub enum ParseError {
    /// Byte offset of the failure.
    At(usize),
    Unsupported(String),
}

/// Parses a whole typst document; `file` is recorded in code tokens.
pub fn parse_typst(src: &str, file: &str) -> Result<Vec<Markup>, ParseError> {
    let mut p = Parser {
        src,
        file: file.into(),
        pos: 0,
        st: State {
            at_start: true,
            allow_newlines: 0,
            space_before: None,
            last_math: None,
            content_nesting: 0,
            bracket_nesting: 0,
        },
        furthest: 0,
        unsupported: None,
        column_cache: (0, 1),
        line_starts: std::iter::once(0).chain(src.match_indices('\n').map(|(i, _)| i + 1)).collect(),
        math_memo: HashMap::new(),
        paren_memo: HashMap::new(),
        depth: 0,
    };
    let r = p.document();
    if let Some(m) = p.unsupported {
        return Err(ParseError::Unsupported(m));
    }
    r.map_err(|_| ParseError::At(p.furthest.max(p.pos)))
}

/// Line and column (1-based) of a byte offset.
pub fn line_column(src: &str, offset: usize) -> (usize, usize) {
    let before = &src[..offset.min(src.len())];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (line, col)
}

const SPECIAL: &str = "\\[]#-.\"'*_`$<>@/:~=(";

fn is_special(c: char) -> bool {
    c.is_ascii() && SPECIAL.contains(c)
}

fn is_newline(c: char) -> bool {
    c == '\n' || c == '\r'
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x2e80..=0x2fdf | 0x2ff0..=0x303f | 0x3040..=0x30ff | 0x3100..=0x319f | 0x31c0..=0x31ff
        | 0x3200..=0x4dbf | 0x4e00..=0xa4cf | 0xf900..=0xfaff | 0xfe10..=0xfe1f | 0xfe30..=0xfe6f
        | 0xff00..=0xffee | 0x1b000..=0x1b16f | 0x20000..=0x2a6df | 0x2a700..=0x2ebef
        | 0x2f800..=0x2fa1f | 0x30000..=0x3134f)
}

/// Math shorthands, longest first.
const SHORTHANDS: &[(&str, &str)] = &[
    ("<-->", "\u{27f7}"),
    ("<==>", "\u{27fa}"),
    ("-->", "\u{27f6}"),
    ("...", "\u{2026}"),
    ("::=", "\u{2a74}"),
    ("<<<", "\u{22d8}"),
    (">>>", "\u{22d9}"),
    ("|->", "\u{21a6}"),
    (">->", "\u{21a3}"),
    ("->>", "\u{21a0}"),
    ("<--", "\u{27f5}"),
    ("<-<", "\u{21a2}"),
    ("<<-", "\u{219e}"),
    ("<->", "\u{2194}"),
    ("~~>", "\u{27ff}"),
    ("<~~", "\u{2b33}"),
    ("|=>", "\u{2907}"),
    ("==>", "\u{27f9}"),
    ("<==", "\u{27f8}"),
    ("<=>", "\u{21d4}"),
    ("!=", "\u{2260}"),
    (":=", "\u{2254}"),
    ("=:", "\u{2255}"),
    ("<<", "\u{226a}"),
    (">>", "\u{226b}"),
    ("<=", "\u{2264}"),
    (">=", "\u{2265}"),
    ("->", "\u{2192}"),
    ("<-", "\u{2190}"),
    ("~>", "\u{21dd}"),
    ("<~", "\u{21dc}"),
    ("=>", "\u{21d2}"),
    ("[|", "\u{27e6}"),
    ("|]", "\u{27e7}"),
    ("||", "\u{2016}"),
    ("-", "\u{2212}"),
    ("*", "\u{2217}"),
    ("~", "\u{223c}"),
];

fn text(s: &str) -> Markup {
    Markup::Text(Rc::from(s))
}

fn group(ms: Vec<Markup>) -> Markup {
    Markup::MGroup(None, None, ms.into())
}

fn hide_outer_parens(m: Markup) -> Markup {
    match m {
        Markup::MGroup(Some('('), Some(')'), x) => Markup::MGroup(None, None, x),
        m => m,
    }
}

fn attach_bottom(a: Markup, b: Markup) -> Markup {
    match (a, b) {
        (Markup::MAttach(None, y, x), z) => Markup::MAttach(Some(Rc::new(hide_outer_parens(z))), y, x),
        (z, Markup::MAttach(None, y, x)) => {
            Markup::MAttach(Some(Rc::new(hide_outer_parens((*x).clone()))), y, Rc::new(z))
        }
        (base, x) => Markup::MAttach(Some(Rc::new(hide_outer_parens(x))), None, Rc::new(base)),
    }
}

fn attach_top(a: Markup, b: Markup) -> Markup {
    match (a, b) {
        (Markup::MAttach(x, None, y), z) => Markup::MAttach(x, Some(Rc::new(hide_outer_parens(z))), y),
        (z, Markup::MAttach(x, None, y)) => {
            Markup::MAttach(x, Some(Rc::new(hide_outer_parens((*y).clone()))), Rc::new(z))
        }
        (base, x) => Markup::MAttach(None, Some(Rc::new(hide_outer_parens(x))), Rc::new(base)),
    }
}

/// Tries alternatives in order; the first that succeeds or consumes input wins.
macro_rules! alt {
    ($p:ident; $($e:expr),+ $(,)?) => {{
        let start = $p.pos;
        let st = $p.st;
        #[allow(clippy::redundant_closure_call)]
        (|| {
            $(
                match $e {
                    Ok(v) => return Ok(v),
                    Err(e) if $p.pos != start => return Err(e),
                    Err(_) => $p.st = st,
                }
            )+
            Err(Fail)
        })()
    }};
}

impl<'a> Parser<'a> {
    // ---- primitives ----

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn fail<T>(&mut self) -> P<T> {
        self.furthest = self.furthest.max(self.pos);
        Err(Fail)
    }

    fn satisfy(&mut self, f: impl Fn(char) -> bool) -> P<char> {
        match self.peek() {
            Some(c) if f(c) => {
                self.pos += c.len_utf8();
                Ok(c)
            }
            _ => self.fail(),
        }
    }

    fn char(&mut self, c: char) -> P<char> {
        self.satisfy(|x| x == c)
    }

    fn string(&mut self, s: &str) -> P<()> {
        if self.rest().starts_with(s) {
            self.pos += s.len();
            Ok(())
        } else {
            self.fail()
        }
    }

    fn at_eof(&self) -> bool {
        self.pos == self.src.len()
    }

    fn guard(&mut self, b: bool) -> P<()> {
        if b {
            Ok(())
        } else {
            self.fail()
        }
    }

    /// Backtracks when `f` fails.
    fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> P<T>) -> P<T> {
        let (pos, st) = (self.pos, self.st);
        let r = f(self);
        if r.is_err() {
            self.furthest = self.furthest.max(self.pos);
            self.pos = pos;
            self.st = st;
        }
        r
    }

    /// `None` when `f` fails without consuming input.
    fn optional<T>(&mut self, f: impl FnOnce(&mut Self) -> P<T>) -> P<Option<T>> {
        let (pos, st) = (self.pos, self.st);
        match f(self) {
            Ok(v) => Ok(Some(v)),
            Err(e) if self.pos != pos => Err(e),
            Err(_) => {
                self.st = st;
                Ok(None)
            }
        }
    }

    fn many<T>(&mut self, mut f: impl FnMut(&mut Self) -> P<T>) -> P<Vec<T>> {
        let mut out = Vec::new();
        while let Some(v) = self.optional(&mut f)? {
            out.push(v);
        }
        Ok(out)
    }

    fn many1<T>(&mut self, mut f: impl FnMut(&mut Self) -> P<T>) -> P<Vec<T>> {
        let mut out = vec![f(self)?];
        while let Some(v) = self.optional(&mut f)? {
            out.push(v);
        }
        Ok(out)
    }

    fn sep_end_by<T>(
        &mut self,
        mut f: impl FnMut(&mut Self) -> P<T>,
        mut sep: impl FnMut(&mut Self) -> P<()>,
    ) -> P<Vec<T>> {
        let mut out = Vec::new();
        while let Some(v) = self.optional(&mut f)? {
            out.push(v);
            if self.optional(&mut sep)?.is_none() {
                break;
            }
        }
        Ok(out)
    }

    fn look_ahead<T>(&mut self, f: impl FnOnce(&mut Self) -> P<T>) -> P<T> {
        let (pos, st) = (self.pos, self.st);
        let v = f(self)?;
        self.pos = pos;
        self.st = st;
        Ok(v)
    }

    fn not_followed_by<T>(&mut self, f: impl FnOnce(&mut Self) -> P<T>) -> P<()> {
        let (pos, st) = (self.pos, self.st);
        let r = f(self);
        self.pos = pos;
        self.st = st;
        if r.is_ok() {
            self.fail()
        } else {
            Ok(())
        }
    }

    fn take_while(&mut self, f: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest.find(|c| !f(c)).unwrap_or(rest.len());
        self.pos += end;
        &rest[..end]
    }

    fn take_while1(&mut self, f: impl Fn(char) -> bool) -> P<&'a str> {
        let s = self.take_while(f);
        if s.is_empty() {
            self.fail()
        } else {
            Ok(s)
        }
    }

    /// Column of the current position, counting tabs like parsec does.
    fn column(&mut self) -> usize {
        let (mut from, mut col) = self.column_cache;
        if from > self.pos {
            from = self.src[..self.pos].rfind('\n').map_or(0, |i| i + 1);
            col = 1;
        }
        let seg = &self.src[from..self.pos];
        let seg = match seg.rfind('\n') {
            Some(i) => {
                col = 1;
                &seg[i + 1..]
            }
            None => seg,
        };
        for c in seg.chars() {
            col = if c == '\t' { col + 8 - ((col - 1) % 8) } else { col + 1 };
        }
        self.column_cache = (self.pos, col);
        col
    }

    fn position(&mut self) -> Pos {
        let line = self.line_starts.partition_point(|s| *s <= self.pos) as u32;
        Pos { file: self.file.clone(), line, column: self.column() as u32 }
    }

    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> P<T>) -> P<T> {
        if self.depth >= MAX_DEPTH {
            self.unsupported = Some("typst source nested too deeply".into());
            return self.fail();
        }
        self.depth += 1;
        let r = f(self);
        self.depth -= 1;
        r
    }

    // ---- lexical helpers ----

    fn ws(&mut self) -> P<()> {
        let start = self.pos;
        let newlines = self.st.allow_newlines > 0;
        loop {
            self.take_while(|c| is_space(c) && (newlines || !is_newline(c)));
            if self.optional(Self::comment)?.is_none() {
                break;
            }
        }
        self.st.space_before = (self.pos != start).then_some(start as u32);
        Ok(())
    }

    fn sym(&mut self, s: &str) -> P<()> {
        self.string(s)?;
        self.ws()
    }

    fn op(&mut self, s: &str) -> P<()> {
        self.attempt(|p| {
            p.string(s)?;
            let next = p.peek();
            let bad = match s {
                "+" | "*" | "/" | "!" => next == Some('='),
                "-" => matches!(next, Some('=' | '>')),
                "<" => matches!(next, Some('=' | '-')),
                ">" => next == Some('='),
                "=" => matches!(next, Some('=' | '>')),
                _ => false,
            };
            p.guard(!bad)?;
            p.ws()
        })
    }

    fn with_newlines<T>(&mut self, f: impl FnOnce(&mut Self) -> P<T>) -> P<T> {
        self.st.allow_newlines += 1;
        let r = f(self)?;
        self.st.allow_newlines = self.st.allow_newlines.saturating_sub(1);
        Ok(r)
    }

    fn enclosed<T>(&mut self, open: &str, close: char, f: impl FnOnce(&mut Self) -> P<T>) -> P<T> {
        let r = self.with_newlines(|p| {
            p.sym(open)?;
            let r = f(p)?;
            p.char(close)?;
            Ok(r)
        })?;
        self.ws()?;
        Ok(r)
    }

    fn in_parens<T>(&mut self, f: impl FnOnce(&mut Self) -> P<T>) -> P<T> {
        self.enclosed("(", ')', f)
    }

    // ---- markup ----

    fn document(&mut self) -> P<Vec<Markup>> {
        self.take_while(is_space);
        let ms = self.many(Self::markup)?;
        self.end_of_content()?;
        Ok(ms)
    }

    fn markup(&mut self) -> P<Markup> {
        alt!(self; self.trivia(), self.non_trivia())
    }

    fn trivia(&mut self) -> P<Markup> {
        alt!(self; self.trivia_without_eol(), self.eol())
    }

    fn trivia_without_eol(&mut self) -> P<Markup> {
        alt!(self; self.space(), self.comment())
    }

    fn non_trivia(&mut self) -> P<Markup> {
        let r = self.nested(|p| {
            alt!(p;
                p.heading(),
                p.hard_break(),
                p.strong(),
                p.emph(),
                p.equation(),
                p.list_item(),
                p.url(),
                p.text_run(),
                p.raw_block(),
                p.raw_inline(),
                p.escape().map(|c| text(c.encode_utf8(&mut [0; 4]))),
                p.char('~').map(|_| Markup::Nbsp),
                p.dash(),
                p.ellipsis(),
                p.satisfy(|c| c == '\'' || c == '"').map(Markup::Quote),
                {
                    let pos = p.position();
                    p.label().map(|e| Markup::Code(pos, Rc::new(e)))
                },
                p.reference(),
                p.hash(),
                p.symbol(),
            )
        })?;
        self.st.at_start = false;
        Ok(r)
    }

    fn symbol(&mut self) -> P<Markup> {
        let nesting = self.st.bracket_nesting;
        let c = self.satisfy(|c| is_special(c) && (c != ']' || nesting > 0))?;
        match c {
            '[' => self.st.bracket_nesting += 1,
            ']' => self.st.bracket_nesting -= 1,
            _ => {}
        }
        Ok(text(c.encode_utf8(&mut [0; 4])))
    }

    fn equation(&mut self) -> P<Markup> {
        self.char('$')?;
        self.with_newlines(|p| {
            let display = p.peek().is_some_and(is_space);
            p.ws()?;
            let ms = p.many(Self::math)?;
            p.char('$')?;
            Ok(Markup::Equation(display, ms.into()))
        })
    }

    /// Leading trivia is dropped, trailing trivia left unparsed; `stop` is
    /// tested before every piece of markup.
    fn single_line_until(&mut self, mut stop: impl FnMut(&mut Self) -> P<()>) -> P<Vec<Markup>> {
        let mut out = Vec::new();
        let mut first = true;
        loop {
            let chunk = self.optional(|p| {
                p.attempt(|p| {
                    let trivia = p.many1(Self::trivia_without_eol)?;
                    let ms = p.many1(|p| {
                        p.not_followed_by(&mut stop)?;
                        p.non_trivia()
                    })?;
                    Ok((trivia, ms))
                })
            })?;
            let Some((trivia, ms)) = chunk else { return Ok(out) };
            if !first {
                out.extend(trivia);
            }
            first = false;
            out.extend(ms);
        }
    }

    fn list_item(&mut self) -> P<Markup> {
        self.guard(self.st.at_start)?;
        if !matches!(self.peek(), Some(c) if c.is_ascii_digit() || matches!(c, '-' | '+' | '/')) {
            return self.fail();
        }
        let col = self.column();
        alt!(self;
            self.attempt(|p| {
                p.char('-')?;
                p.guard_after_marker()?;
                Ok(Markup::BulletListItem(p.indented(col)?.into()))
            }),
            self.attempt(|p| {
                let start = if p.optional(|p| p.char('+'))?.is_some() { None } else { Some(p.enum_start()?) };
                p.guard_after_marker()?;
                Ok(Markup::EnumListItem(start, p.indented(col)?.into()))
            }),
            self.description_item(col),
        )
    }

    fn description_item(&mut self, col: usize) -> P<Markup> {
        self.attempt(|p| {
            p.char('/')?;
            p.guard_after_marker()
        })?;
        self.st.at_start = false;
        let term = self.single_line_until(|p| p.char(':').map(|_| ()))?;
        self.many(Self::trivia_without_eol)?;
        self.char(':')?;
        self.st.at_start = true;
        Ok(Markup::DescListItem(term.into(), self.indented(col)?.into()))
    }

    fn indented(&mut self, indent: usize) -> P<Vec<Markup>> {
        let mut out = Vec::new();
        let mut first = true;
        loop {
            let chunk = self.optional(|p| {
                p.attempt(|p| {
                    let trivia = p.many(Self::trivia)?;
                    let eol = trivia.iter().any(|m| matches!(m, Markup::SoftBreak | Markup::ParBreak));
                    let ok = !eol || p.column() > indent;
                    p.guard(ok)?;
                    Ok((trivia, p.many1(Self::non_trivia)?))
                })
            })?;
            let Some((trivia, ms)) = chunk else { return Ok(out) };
            if !first {
                out.extend(trivia);
            }
            first = false;
            out.extend(ms);
        }
    }

    fn guard_after_marker(&mut self) -> P<()> {
        let rest = self.rest();
        let ok = rest.is_empty() || rest.starts_with(is_space) || rest.starts_with("//") || rest.starts_with("/*");
        self.guard(ok)
    }

    fn enum_start(&mut self) -> P<i64> {
        let ds = self.take_while1(|c| c.is_ascii_digit())?;
        self.char('.')?;
        match ds.parse() {
            Ok(n) => Ok(n),
            Err(_) => {
                self.unsupported = Some("typst list number out of range".into());
                self.fail()
            }
        }
    }

    fn comment(&mut self) -> P<Markup> {
        let rest = self.rest();
        if rest.starts_with("*/") {
            // An unmatched end of comment is an error wherever it appears.
            self.pos += 2;
            return self.fail();
        }
        if rest.starts_with("//") {
            self.take_while(|c| !is_newline(c));
            return Ok(Markup::Comment);
        }
        if !rest.starts_with("/*") {
            return self.fail();
        }
        let mut depth = 0usize;
        loop {
            let rest = self.rest();
            if rest.is_empty() {
                return Ok(Markup::Comment);
            } else if depth > 0 && rest.starts_with("*/") {
                self.pos += 2;
                depth -= 1;
                if depth == 0 {
                    return Ok(Markup::Comment);
                }
            } else if rest.starts_with("/*") {
                self.pos += 2;
                depth += 1;
            } else {
                self.pos += rest.chars().next().map_or(0, char::len_utf8);
            }
        }
    }

    fn space(&mut self) -> P<Markup> {
        self.take_while1(|c| is_space(c) && !is_newline(c))?;
        Ok(Markup::Space)
    }

    fn eol(&mut self) -> P<Markup> {
        self.base_eol()?;
        self.st.at_start = true;
        if !self.many(Self::base_eol)?.is_empty() {
            return Ok(Markup::ParBreak);
        }
        if self.optional(Self::end_of_content)?.is_some() {
            return Ok(Markup::ParBreak);
        }
        Ok(Markup::SoftBreak)
    }

    fn base_eol(&mut self) -> P<()> {
        self.attempt(|p| {
            if p.rest().starts_with("\r\n") {
                p.pos += 2;
            } else {
                p.char('\n')?;
            }
            p.take_while(|c| c == ' ' || c == '\t');
            Ok(())
        })
    }

    fn hard_break(&mut self) -> P<Markup> {
        self.attempt(|p| {
            p.char('\\')?;
            if p.optional(|p| p.satisfy(|c| c == ' ' || c == '\t'))?.is_none() {
                p.base_eol()?;
            }
            p.take_while(|c| c == ' ' || c == '\t');
            Ok(Markup::HardBreak)
        })
    }

    fn raw_inline(&mut self) -> P<Markup> {
        self.char('`')?;
        let s = self.take_while(|c| c != '`');
        if !self.at_eof() {
            self.pos += 1;
        }
        Ok(Markup::RawInline(s.into()))
    }

    fn raw_block(&mut self) -> P<Markup> {
        self.string("```")?;
        let ticks = 3 + self.take_while(|c| c == '`').len();
        let lang = if self.peek().is_some_and(is_ident_start) { self.take_while(is_ident_continue) } else { "" };
        let rest = self.rest();
        let Some(end) = rest.find(&"`".repeat(ticks)) else {
            self.pos = self.src.len();
            return self.fail();
        };
        self.pos += end + ticks;
        Ok(Markup::RawBlock(lang.into(), dedent_raw(&rest[..end]).into()))
    }

    fn strong(&mut self) -> P<Markup> {
        self.char('*')?;
        self.st.at_start = false;
        Ok(Markup::Strong(self.many_till(Self::markup, '*')?.into()))
    }

    fn emph(&mut self) -> P<Markup> {
        self.char('_')?;
        self.st.at_start = false;
        Ok(Markup::Emph(self.many_till(Self::markup, '_')?.into()))
    }

    fn many_till<T>(&mut self, mut f: impl FnMut(&mut Self) -> P<T>, end: char) -> P<Vec<T>> {
        let mut out = Vec::new();
        while self.optional(|p| p.char(end))?.is_none() {
            out.push(f(self)?);
        }
        Ok(out)
    }

    fn heading(&mut self) -> P<Markup> {
        self.attempt(|p| {
            p.guard(p.st.at_start)?;
            let level = p.take_while1(|c| c == '=')?.len();
            p.guard_after_marker()?;
            p.st.at_start = false;
            let ms = p.single_line_until(|p| p.label().map(|_| ()))?;
            Ok(Markup::Heading(level as i64, ms.into()))
        })
    }

    fn url(&mut self) -> P<Markup> {
        let rest = self.rest();
        let prefix = ["http://", "https://"].into_iter().find(|p| rest.starts_with(p));
        let Some(prefix) = prefix else { return self.fail() };
        let mut url = String::from(prefix);
        self.pos += prefix.len();
        let (mut parens, mut brackets, mut braces) = (0, 0, 0);
        while let Some(c) = self.peek() {
            match c {
                '(' => parens += 1,
                ')' if parens > 0 => parens -= 1,
                '[' => brackets += 1,
                ']' if brackets > 0 => brackets -= 1,
                '{' => braces += 1,
                '}' if braces > 0 => braces -= 1,
                ')' | ']' | '}' | ' ' | '\t' | '\r' | '\n' => break,
                _ => {}
            }
            // typst-hs loses closing braces here.
            if c != '}' {
                url.push(c);
            }
            self.pos += c.len_utf8();
        }
        Ok(Markup::Url(url.into()))
    }

    fn text_run(&mut self) -> P<Markup> {
        let start = self.pos;
        loop {
            if !self.take_while(is_alnum).is_empty() {
                let rest = self.rest();
                let after = rest.trim_start_matches(['*', '_']);
                if after.len() < rest.len() && after.starts_with(|c| is_alnum(c) && !is_cjk(c)) {
                    self.pos += rest.len() - after.len();
                }
            } else if self.take_while(|c| !is_space(c) && !is_special(c) && !is_alnum(c)).is_empty() {
                break;
            } else {
                // The run of other characters may absorb alphanumerics that follow it.
                self.take_while(|c| !is_space(c) && !is_special(c));
            }
        }
        if self.pos == start {
            return self.fail();
        }
        Ok(text(&self.src[start..self.pos]))
    }

    fn escape(&mut self) -> P<char> {
        self.char('\\')?;
        alt!(self; self.unicode_escape(), self.satisfy(|c| !is_space(c)))
    }

    fn unicode_escape(&mut self) -> P<char> {
        self.char('u')?;
        self.char('{')?;
        let ds = self.take_while1(|c| c.is_ascii_hexdigit())?;
        self.char('}')?;
        Ok(u32::from_str_radix(ds, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'))
    }

    fn string_escape(&mut self) -> P<char> {
        self.attempt(|p| {
            p.char('\\')?;
            alt!(p;
                p.unicode_escape(),
                p.char('\\'),
                p.char('"'),
                p.char('n').map(|_| '\n'),
                p.char('t').map(|_| '\t'),
                p.char('r').map(|_| '\r'),
            )
        })
    }

    fn dash(&mut self) -> P<Markup> {
        self.char('-')?;
        Ok(match self.peek() {
            Some('?') => {
                self.pos += 1;
                Markup::Shy
            }
            Some('-') => {
                self.pos += 1;
                if self.peek() == Some('-') {
                    self.pos += 1;
                    Markup::EmDash
                } else {
                    Markup::EnDash
                }
            }
            _ => text("-"),
        })
    }

    fn ellipsis(&mut self) -> P<Markup> {
        self.char('.')?;
        if self.rest().starts_with("..") {
            self.pos += 2;
            return Ok(Markup::Ellipsis);
        }
        Ok(text("."))
    }

    fn label(&mut self) -> P<Expr> {
        let l = self.attempt(|p| {
            p.char('<')?;
            let l = p.take_while1(|c| is_ident_continue(c) || matches!(c, '.' | ':'))?;
            p.char('>')?;
            Ok(l)
        })?;
        self.ws()?;
        Ok(Expr::Label(l.into()))
    }

    fn reference(&mut self) -> P<Markup> {
        self.char('@')?;
        let target = self.take_while1(is_ident_continue)?;
        let supplement = self.optional(Self::content)?.unwrap_or(Expr::Literal(Literal::Auto));
        Ok(Markup::Ref(target.into(), Rc::new(supplement)))
    }

    fn hash(&mut self) -> P<Markup> {
        self.char('#')?;
        let pos = self.position();
        let e = self.basic_expr()?;
        self.optional(|p| p.sym(";"))?;
        // Whitespace after the expression belongs to the markup.
        if let Some(pos) = self.st.space_before {
            self.pos = pos as usize;
        }
        Ok(Markup::Code(pos, Rc::new(e)))
    }

    fn end_of_content(&mut self) -> P<()> {
        let ok = self.at_eof() || (self.st.content_nesting > 0 && self.peek() == Some(']'));
        self.guard(ok)
    }

    // ---- math ----

    fn math(&mut self) -> P<Markup> {
        let key = (self.pos as u32, self.st);
        if let Some((r, pos, st)) = self.math_memo.get(&key) {
            self.pos = *pos as usize;
            self.st = *st;
            return r.clone();
        }
        let r = self.nested(Self::math_fraction);
        self.math_memo.insert(key, (r.clone(), self.pos as u32, self.st));
        r
    }

    fn math_fraction(&mut self) -> P<Markup> {
        let mut x = self.math_attachment()?;
        while self.optional(|p| p.op("/"))?.is_some() {
            let y = self.math_attachment()?;
            x = Markup::MFrac(Rc::new(x), Rc::new(hide_outer_parens(y)));
        }
        Ok(x)
    }

    fn math_attachment(&mut self) -> P<Markup> {
        let mut x = self.math_postfix()?;
        loop {
            if self.optional(|p| p.op("_"))?.is_some() {
                x = attach_bottom(x, self.math_postfix()?);
            } else if self.optional(|p| p.op("^"))?.is_some() {
                x = attach_top(x, self.math_postfix()?);
            } else {
                return Ok(x);
            }
        }
    }

    /// Function-call arguments and factorials.
    fn math_postfix(&mut self) -> P<Markup> {
        let mut x = self.math_tight_attachment()?;
        let args = self.optional(|p| {
            p.attempt(|p| {
                let callable = match p.st.last_math {
                    Some((pos, ok)) if pos as usize == p.pos => ok,
                    _ => true,
                };
                p.guard(p.st.space_before.is_none() && callable)?;
                p.math_grouped('(', ')', true)
            })
        })?;
        if let Some(args) = args {
            x = group(vec![x, args]);
        }
        let factorial = self.optional(|p| {
            p.attempt(|p| {
                p.guard(p.st.space_before.is_none())?;
                p.char('!')?;
                p.guard(p.peek() != Some('='))?;
                p.ws()
            })
        })?;
        if factorial.is_some() {
            x = group(vec![x, text("!")]);
        }
        Ok(x)
    }

    /// Attachments that are numbers or groups bind more tightly.
    fn math_tight_attachment(&mut self) -> P<Markup> {
        let mut x = self.base_math()?;
        loop {
            let mut tight = |op: &str| {
                self.optional(|p| {
                    p.attempt(|p| {
                        p.op(op)?;
                        p.look_ahead(|p| alt!(p; p.math_number(), p.math_group()))
                    })
                })
            };
            if tight("_")?.is_some() {
                x = attach_bottom(x, self.base_math()?);
            } else if tight("^")?.is_some() {
                x = attach_top(x, self.base_math()?);
            } else {
                return Ok(x);
            }
        }
    }

    fn base_math(&mut self) -> P<Markup> {
        let tok = alt!(self;
            self.math_number(),
            self.math_literal(),
            self.math_escaped(),
            self.math_shorthand(),
            self.math_break(),
            self.sym("&").map(|_| Markup::MAlignPoint),
            {
                let pos = self.position();
                self.math_expr().map(|e| Markup::Code(pos, Rc::new(e)))
            },
            self.math_group(),
            self.math_code(),
            self.math_mid(),
            self.math_symbol(),
        )?;
        let callable = match &tok {
            Markup::MGroup(_, Some(c), _) => is_letter(*c),
            Markup::Text(t) => t.chars().last().is_none_or(is_letter),
            _ => true,
        };
        self.st.last_math = Some((self.pos as u32, callable));
        Ok(tok)
    }

    fn math_group(&mut self) -> P<Markup> {
        alt!(self;
            self.math_grouped('(', ')', false),
            self.math_grouped('{', '}', false),
            self.math_grouped('[', ']', false),
        )
    }

    fn math_grouped(&mut self, open: char, close: char, require_match: bool) -> P<Markup> {
        self.with_newlines(|p| {
            p.attempt(|p| {
                p.char(open)?;
                p.ws()?;
                let ms = p.many(|p| {
                    p.guard(p.peek() != Some(close))?;
                    p.math()
                })?;
                let closed = p.optional(|p| {
                    p.char(close)?;
                    p.ws()
                })?;
                p.guard(closed.is_some() || !require_match)?;
                Ok(Markup::MGroup(Some(open), closed.map(|_| close), ms.into()))
            })
        })
    }

    fn math_number(&mut self) -> P<Markup> {
        let start = self.pos;
        self.take_while1(|c| c.is_ascii_digit())?;
        if self.peek() == Some('.') {
            self.pos += 1;
            self.take_while(|c| c.is_ascii_digit());
        }
        let t = text(&self.src[start..self.pos]);
        self.ws()?;
        Ok(t)
    }

    fn math_literal(&mut self) -> P<Markup> {
        let before = self.st.space_before.is_some();
        let s = self.string_literal()?;
        let after = self.st.space_before.is_some();
        // Keep the spaces of e.g. `x "is natural"`.
        let mut t = String::with_capacity(s.len() + 2);
        if before {
            t.push(' ');
        }
        t.push_str(&s);
        if after {
            t.push(' ');
        }
        Ok(Markup::Text(t.into()))
    }

    fn math_escaped(&mut self) -> P<Markup> {
        let c = self.attempt(Self::escape)?;
        self.ws()?;
        Ok(text(c.encode_utf8(&mut [0; 4])))
    }

    fn math_shorthand(&mut self) -> P<Markup> {
        let rest = self.rest();
        let Some((short, t)) = SHORTHANDS.iter().find(|(s, _)| rest.starts_with(s)) else {
            return self.fail();
        };
        let pos = self.position();
        self.pos += short.len();
        self.ws()?;
        Ok(Markup::Code(pos, Rc::new(Expr::Literal(Literal::String((*t).into())))))
    }

    fn math_break(&mut self) -> P<Markup> {
        self.char('\\')?;
        self.take_while(is_space);
        self.ws()?;
        Ok(Markup::HardBreak)
    }

    fn math_mid(&mut self) -> P<Markup> {
        self.attempt(|p| {
            p.guard(p.st.space_before.is_some())?;
            p.char('|')?;
            p.satisfy(is_space)?;
            p.ws()?;
            Ok(group(vec![Markup::Nbsp, text("|"), Markup::Nbsp]))
        })
    }

    fn math_symbol(&mut self) -> P<Markup> {
        let c = self.satisfy(|c| !is_space(c) && c != '$' && c != '\\')?;
        self.ws()?;
        Ok(text(c.encode_utf8(&mut [0; 4])))
    }

    fn math_code(&mut self) -> P<Markup> {
        self.char('#')?;
        let pos = self.position();
        let e = self.basic_expr()?;
        self.ws()?;
        Ok(Markup::Code(pos, Rc::new(e)))
    }

    /// An identifier followed by field accesses and function calls.
    fn math_expr(&mut self) -> P<Expr> {
        let mut e = self.math_ident()?;
        for i in 0..16 {
            if i % 2 == 0 {
                let field = self.optional(|p| {
                    p.attempt(|p| {
                        p.sym(".")?;
                        let start = p.pos;
                        p.satisfy(|c| is_ident_start(c) && c != '_')?;
                        p.take_while(|c| is_ident_continue(c) && c != '_' && c != '-');
                        let id: Ident = p.src[start..p.pos].into();
                        p.ws()?;
                        Ok(id)
                    })
                })?;
                if let Some(f) = field {
                    e = Expr::FieldAccess(f, Rc::new(e));
                }
            } else {
                let args = self.optional(|p| {
                    p.guard(p.st.space_before.is_none())?;
                    p.math_args()
                })?;
                if let Some(args) = args {
                    e = Expr::FuncCall(Rc::new(e), args.into());
                }
            }
        }
        Ok(e)
    }

    fn math_ident(&mut self) -> P<Expr> {
        if self.peek() == Some('√') {
            self.pos += '√'.len_utf8();
            let root = Expr::Ident("root".into());
            if self.peek() == Some('(') {
                return Ok(root);
            }
            let x = self.math()?;
            return Ok(Expr::FuncCall(
                Rc::new(root),
                vec![Arg::Normal(Expr::Content(vec![x].into()))].into(),
            ));
        }
        let id = self.attempt(|p| {
            let start = p.pos;
            p.satisfy(|c| is_ident_start(c) && c != '_')?;
            p.take_while1(|c| is_ident_continue(c) && c != '_' && c != '-')?;
            Ok(Ident::from(&p.src[start..p.pos]))
        })?;
        self.ws()?;
        Ok(Expr::Ident(id))
    }

    fn math_args(&mut self) -> P<Vec<Arg>> {
        self.in_parens(|p| {
            // Up to here a row was already found not to end in a semicolon.
            let mut no_rows_before = 0;
            p.many(|p| {
                alt!(p;
                    p.math_key_val_arg(),
                    {
                        if p.pos < no_rows_before {
                            p.fail()
                        } else {
                            p.math_array_arg(&mut no_rows_before)
                        }
                    },
                    p.attempt(|p| {
                        p.char('#')?;
                        let e = p.expr()?;
                        p.math_arg_sep()?;
                        Ok(Arg::Normal(e))
                    }),
                    p.math_content().map(|ms| Arg::Block(ms.into())),
                )
            })
        })
    }

    fn math_arg_sep(&mut self) -> P<()> {
        if self.peek() == Some(')') {
            return Ok(());
        }
        self.sym(",")
    }

    fn math_key_val_arg(&mut self) -> P<Arg> {
        let id = self.attempt(|p| {
            let id = p.identifier()?;
            p.sym(":")?;
            Ok(id)
        })?;
        if self.peek() == Some('#') {
            self.pos += 1;
            let e = self.expr()?;
            self.math_arg_sep()?;
            return Ok(Arg::KeyVal(id, e));
        }
        self.ws()?;
        Ok(Arg::KeyVal(id, Expr::Content(self.math_content()?.into())))
    }

    fn math_run(&mut self) -> P<Vec<Markup>> {
        self.many(|p| {
            p.guard(!matches!(p.peek(), Some(',' | ';' | ')')))?;
            if p.peek().is_some_and(is_ident_start) {
                p.not_followed_by(Self::math_key_val_arg)?;
            }
            p.math()
        })
    }

    fn math_content(&mut self) -> P<Vec<Markup>> {
        let ms = self.math_run()?;
        if ms.is_empty() {
            self.sym(",")?;
        } else {
            self.math_arg_sep()?;
        }
        Ok(ms)
    }

    fn math_array_arg(&mut self, no_rows_before: &mut usize) -> P<Arg> {
        fn to_group(mut ms: Vec<Markup>) -> Markup {
            if ms.len() == 1 {
                ms.remove(0)
            } else {
                group(ms)
            }
        }
        self.attempt(|p| {
            let mut rows = Vec::new();
            loop {
                let row = p.optional(|p| {
                    p.attempt(|p| {
                        let mut row = vec![to_group(p.math_run()?)];
                        while let Some(cell) = p.optional(|p| {
                            p.attempt(|p| {
                                p.sym(",")?;
                                Ok(to_group(p.math_run()?))
                            })
                        })? {
                            row.push(cell);
                        }
                        if p.peek() != Some(';') {
                            *no_rows_before = p.pos;
                        }
                        p.sym(";")?;
                        Ok(row)
                    })
                })?;
                match row {
                    Some(r) => rows.push(r),
                    None => break,
                }
            }
            p.guard(!rows.is_empty())?;
            let last: Vec<Markup> = p.many(Self::math_content)?.into_iter().map(to_group).collect();
            if !last.is_empty() {
                rows.push(last);
            }
            Ok(Arg::Array(rows))
        })
    }

    // ---- code ----

    fn keyword(&mut self, k: &str) -> P<()> {
        self.attempt(|p| {
            p.string(k)?;
            p.guard(!p.peek().is_some_and(is_ident_continue))
        })?;
        self.ws()
    }

    fn identifier_or_underscore(&mut self) -> P<Ident> {
        if !self.peek().is_some_and(is_ident_start) {
            return self.fail();
        }
        let id = self.take_while(is_ident_continue);
        self.ws()?;
        Ok(id.into())
    }

    fn identifier(&mut self) -> P<Ident> {
        let id = self.identifier_or_underscore()?;
        self.guard(&*id != "_")?;
        Ok(id)
    }

    fn expr(&mut self) -> P<Expr> {
        self.nested(Self::assignment)
    }

    fn assignment(&mut self) -> P<Expr> {
        let x = self.disjunction()?;
        for (op, bin) in [
            ("=", None),
            ("+=", Some(BinOp::Plus)),
            ("-=", Some(BinOp::Minus)),
            ("*=", Some(BinOp::Times)),
            ("/=", Some(BinOp::Divided)),
        ] {
            if self.optional(|p| p.op(op))?.is_some() {
                let x = Rc::new(x);
                let y = Rc::new(self.nested(Self::assignment)?);
                let y = match bin {
                    None => y,
                    Some(b) => Rc::new(Expr::Binary(b, x.clone(), y)),
                };
                return Ok(Expr::Assign(x, y));
            }
        }
        Ok(x)
    }

    fn left_assoc(
        &mut self,
        mut term: impl FnMut(&mut Self) -> P<Expr>,
        mut op: impl FnMut(&mut Self) -> P<BinOp>,
    ) -> P<Expr> {
        let mut x = term(self)?;
        while let Some(b) = self.optional(&mut op)? {
            let y = term(self)?;
            x = Expr::Binary(b, Rc::new(x), Rc::new(y));
        }
        Ok(x)
    }

    fn disjunction(&mut self) -> P<Expr> {
        self.left_assoc(Self::conjunction, |p| p.keyword("or").map(|_| BinOp::Or))
    }

    fn conjunction(&mut self) -> P<Expr> {
        self.left_assoc(
            |p| {
                let negated = p.optional(|p| p.keyword("not"))?.is_some();
                let e = p.comparison()?;
                Ok(if negated { Expr::Not(Rc::new(e)) } else { e })
            },
            |p| p.keyword("and").map(|_| BinOp::And),
        )
    }

    fn comparison(&mut self) -> P<Expr> {
        self.left_assoc(Self::sum, |p| {
            alt!(p;
                p.op("==").map(|_| BinOp::Equals),
                p.op("!=").map(|_| BinOp::NotEquals),
                p.op("<").map(|_| BinOp::LessThan),
                p.op("<=").map(|_| BinOp::LessThanOrEqual),
                p.op(">").map(|_| BinOp::GreaterThan),
                p.op(">=").map(|_| BinOp::GreaterThanOrEqual),
                p.keyword("in").map(|_| BinOp::In),
                p.attempt(|p| {
                    p.keyword("not")?;
                    p.keyword("in")
                })
                .map(|_| BinOp::NotIn),
            )
        })
    }

    fn sum(&mut self) -> P<Expr> {
        self.left_assoc(Self::product, |p| {
            alt!(p; p.op("+").map(|_| BinOp::Plus), p.op("-").map(|_| BinOp::Minus))
        })
    }

    fn product(&mut self) -> P<Expr> {
        self.left_assoc(Self::signed, |p| {
            alt!(p; p.op("*").map(|_| BinOp::Times), p.op("/").map(|_| BinOp::Divided))
        })
    }

    fn signed(&mut self) -> P<Expr> {
        let mut negations = 0;
        for _ in 0..6 {
            if self.optional(|p| p.op("-"))?.is_some() {
                negations += 1;
            } else if self.optional(|p| p.op("+"))?.is_none() {
                break;
            }
        }
        let mut e = self.postfix_expr(true)?;
        for i in 0..12 {
            e = if i % 2 == 0 { self.field_access(e, true)? } else { self.function_call(e)? };
        }
        for _ in 0..negations {
            e = Expr::Negated(Rc::new(e));
        }
        Ok(e)
    }

    /// An expression without operators, as allowed after `#`.
    fn basic_expr(&mut self) -> P<Expr> {
        self.nested(|p| p.postfix_expr(false))
    }

    fn postfix_expr(&mut self, allow_underscore: bool) -> P<Expr> {
        let mut e = self.base_expr(allow_underscore)?;
        for i in 0..16 {
            e = if i % 2 == 0 { self.field_access(e, false)? } else { self.function_call(e)? };
        }
        Ok(e)
    }

    fn field_access(&mut self, e: Expr, allow_space: bool) -> P<Expr> {
        if self.peek() != Some('.') {
            return Ok(e);
        }
        let field = self.optional(|p| {
            p.attempt(|p| {
                p.char('.')?;
                if allow_space {
                    p.ws()?;
                }
                p.identifier()
            })
        })?;
        Ok(match field {
            Some(f) => Expr::FieldAccess(f, Rc::new(e)),
            None => e,
        })
    }

    fn function_call(&mut self, e: Expr) -> P<Expr> {
        if self.st.space_before.is_some() || !matches!(self.peek(), Some('(' | '[')) {
            return Ok(e);
        }
        let args = self.args()?;
        Ok(Expr::FuncCall(Rc::new(e), args.into()))
    }

    fn base_expr(&mut self, allow_underscore: bool) -> P<Expr> {
        if self.peek() == Some('(') {
            return self.parenthesized();
        }
        alt!(self;
            self.literal().map(Expr::Literal),
            self.keyword_expr(),
            self.func_expr(),
            {
                self.identifier_or_underscore().and_then(|id| {
                    if &*id != "_" {
                        Ok(Expr::Ident(id))
                    } else if allow_underscore {
                        Ok(Expr::Underscore)
                    } else {
                        self.fail()
                    }
                })
            },
            self.label(),
            self.markup_literal(),
            self.code_block(),
            self.content(),
        )
    }

    /// Function parameters, arrays, dictionaries, groups and patterns all start
    /// with a parenthesis; results are remembered so nesting stays linear.
    fn parenthesized(&mut self) -> P<Expr> {
        let key = (self.pos as u32, self.st);
        if let Some((r, pos, st)) = self.paren_memo.get(&key) {
            self.pos = *pos as usize;
            self.st = *st;
            return r.clone();
        }
        let r = alt!(self;
            self.func_expr(),
            self.array_expr(),
            self.dict_expr(),
            self.attempt(|p| p.in_parens(Self::expr)),
            self.destructuring_bind(true).map(|b| Expr::Binding(Rc::new(b))),
        );
        self.paren_memo.insert(key, (r.clone(), self.pos as u32, self.st));
        r
    }

    fn markup_literal(&mut self) -> P<Expr> {
        let m = alt!(self; self.raw_block(), self.raw_inline(), self.equation())?;
        self.ws()?;
        Ok(Expr::Content(vec![m].into()))
    }

    fn literal(&mut self) -> P<Literal> {
        alt!(self;
            self.keyword("none").map(|_| Literal::None),
            self.keyword("auto").map(|_| Literal::Auto),
            self.keyword("true").map(|_| Literal::Boolean(true)),
            self.keyword("false").map(|_| Literal::Boolean(false)),
            self.numeric(),
            self.string_literal().map(|s| Literal::String(s.into())),
        )
    }

    fn number(&mut self) -> P<Literal> {
        self.attempt(|p| {
            for (prefix, radix) in [("0b", 2), ("0x", 16), ("0o", 8)] {
                if p.rest().starts_with(prefix) {
                    p.pos += 2;
                    let ds = p.take_while1(|c| c.is_digit(radix))?;
                    return match i128::from_str_radix(ds, radix) {
                        Ok(n) => Ok(Literal::Int(n)),
                        Err(_) => p.integer_overflow(),
                    };
                }
            }
            let start = p.pos;
            let mut num = String::from(p.take_while(|c| c.is_ascii_digit()));
            if num.is_empty() {
                let b = p.rest().as_bytes();
                p.guard(b.len() > 1 && b[0] == b'.' && b[1].is_ascii_digit())?;
                num.push('0');
            }
            let int_end = p.pos;
            if let Some(after) = p.rest().strip_prefix('.') {
                if !after.starts_with(|c| c == '.' || is_ident_start(c)) {
                    p.pos += 1;
                    num.push('.');
                }
            }
            let frac = p.take_while(|c| c.is_ascii_digit());
            num.push_str(frac);
            if p.rest().starts_with(['e', 'E'])
                && p.rest()[1..].starts_with(|c: char| c.is_ascii_digit() || c == '+' || c == '-')
            {
                p.pos += 1;
                num.push('e');
                if let Some(c) = p.peek().filter(|c| matches!(c, '+' | '-')) {
                    p.pos += 1;
                    num.push(c);
                }
                num.push_str(p.take_while1(|c| c.is_ascii_digit())?);
            }
            if p.pos == int_end && int_end > start {
                return match num.parse() {
                    Ok(n) => Ok(Literal::Int(n)),
                    Err(_) => p.integer_overflow(),
                };
            }
            match num.parse() {
                Ok(x) => Ok(Literal::Float(x)),
                Err(_) => p.fail(),
            }
        })
    }

    fn integer_overflow<T>(&mut self) -> P<T> {
        self.unsupported = Some("typst integer out of range".into());
        self.fail()
    }

    fn numeric(&mut self) -> P<Literal> {
        const UNITS: [(&str, Unit); 9] = [
            ("%", Unit::Percent),
            ("pt", Unit::Pt),
            ("mm", Unit::Mm),
            ("cm", Unit::Cm),
            ("in", Unit::In),
            ("deg", Unit::Deg),
            ("rad", Unit::Rad),
            ("em", Unit::Em),
            ("fr", Unit::Fr),
        ];
        let n = self.number()?;
        let rest = self.rest();
        let n = match UNITS.iter().find(|(s, _)| rest.starts_with(s)) {
            Some((s, unit)) => {
                self.pos += s.len();
                self.ws()?;
                match n {
                    Literal::Int(i) => Literal::Numeric(i as f64, *unit),
                    Literal::Float(x) => Literal::Numeric(x, *unit),
                    n => n,
                }
            }
            None => n,
        };
        self.ws()?;
        Ok(n)
    }

    fn string_literal(&mut self) -> P<String> {
        self.char('"')?;
        let mut s = String::new();
        loop {
            s.push_str(self.take_while(|c| c != '"' && c != '\\'));
            match self.peek() {
                Some('"') => {
                    self.pos += 1;
                    self.ws()?;
                    return Ok(s);
                }
                Some(_) => match self.optional(Self::string_escape)? {
                    Some(c) => s.push(c),
                    None => {
                        self.pos += 1;
                        s.push('\\');
                    }
                },
                None => return self.fail(),
            }
        }
    }

    fn code_block(&mut self) -> P<Expr> {
        let es = self.enclosed("{", '}', |p| {
            p.sep_end_by(Self::expr, |p| {
                if p.peek() == Some(';') {
                    p.sym(";")
                } else {
                    p.ws()
                }
            })
        })?;
        Ok(Expr::CodeBlock(es.into()))
    }

    fn content(&mut self) -> P<Expr> {
        Ok(Expr::Content(self.content_block()?))
    }

    fn content_block(&mut self) -> P<Ms> {
        self.char('[')?;
        let old_nesting = self.st.bracket_nesting;
        self.st.at_start = true;
        self.st.content_nesting += 1;
        self.st.bracket_nesting = 0;
        let ms = self.many(Self::markup)?;
        self.char(']')?;
        self.ws()?;
        self.st.at_start = false;
        self.st.content_nesting = self.st.content_nesting.saturating_sub(1);
        self.st.bracket_nesting = old_nesting;
        Ok(ms.into())
    }

    fn block(&mut self) -> P<Expr> {
        alt!(self; self.code_block(), self.content())
    }

    fn array_expr(&mut self) -> P<Expr> {
        fn item(p: &mut Parser) -> P<Spreadable<Expr>> {
            alt!(p; p.spread(), p.expr().map(Spreadable::Reg))
        }
        self.attempt(|p| {
            p.in_parens(|p| {
                let Some(first) = p.optional(item)? else {
                    p.optional(|p| p.sym(","))?;
                    return Ok(Expr::Array(Rc::from([])));
                };
                let mut items = vec![first];
                while let Some(x) = p.optional(|p| {
                    p.attempt(|p| {
                        p.sym(",")?;
                        item(p)
                    })
                })? {
                    items.push(x);
                }
                if items.len() == 1 && matches!(items[0], Spreadable::Reg(_)) {
                    p.sym(",")?;
                } else {
                    p.optional(|p| p.sym(","))?;
                }
                Ok(Expr::Array(items.into()))
            })
        })
    }

    fn dict_expr(&mut self) -> P<Expr> {
        self.attempt(|p| {
            p.in_parens(|p| {
                let explicit = p.optional(|p| p.sym(":"))?.is_some();
                let items = p.sep_end_by(
                    |p| {
                        alt!(p;
                            p.spread(),
                            {
                                p.expr().and_then(|k| {
                                    let v = p.attempt(|p| {
                                        p.sym(":")?;
                                        p.expr()
                                    })?;
                                    Ok(Spreadable::Reg((k, v)))
                                })
                            },
                        )
                    },
                    |p| p.sym(","),
                )?;
                p.guard(explicit || !items.is_empty())?;
                Ok(Expr::Dict(items.into()))
            })
        })
    }

    fn spread<T>(&mut self) -> P<Spreadable<T>> {
        self.attempt(|p| {
            p.string("..")?;
            Ok(Spreadable::Spr(p.expr()?))
        })
    }

    fn func_expr(&mut self) -> P<Expr> {
        self.attempt(|p| {
            let params = if p.peek() == Some('(') {
                p.params()?
            } else {
                let id = p.identifier_or_underscore()?;
                vec![if &*id == "_" { Param::Skip } else { Param::Normal(id) }]
            };
            p.sym("=>")?;
            Ok(Expr::FuncExpr(params.into(), Rc::new(p.expr()?)))
        })
    }

    fn keyword_expr(&mut self) -> P<Expr> {
        if !self.peek().is_some_and(|c| c.is_ascii_lowercase()) {
            return self.fail();
        }
        alt!(self;
            self.let_expr(),
            self.set_expr(),
            self.show_expr(),
            self.if_expr(),
            self.while_expr(),
            self.for_expr(),
            self.import_expr(),
            {
                self.keyword("include").and_then(|_| Ok(Expr::Include(Rc::new(self.expr()?))))
            },
            self.keyword("break").map(|_| Expr::Break),
            self.keyword("continue").map(|_| Expr::Continue),
            self.return_expr(),
            {
                self.keyword("context").and_then(|_| Ok(Expr::Context(Rc::new(self.expr()?))))
            },
        )
    }

    fn args(&mut self) -> P<Vec<Arg>> {
        let mut args = Vec::new();
        if self.peek() == Some('(') {
            args = self.in_parens(|p| p.sep_end_by(Self::arg, |p| p.sym(",")))?;
        }
        while self.st.space_before.is_none() && self.peek() == Some('[') {
            args.push(Arg::Block(self.content_block()?));
        }
        Ok(args)
    }

    fn arg(&mut self) -> P<Arg> {
        alt!(self;
            {
                self.attempt(|p| {
                    let id = p.identifier()?;
                    p.sym(":")?;
                    Ok(id)
                })
                .and_then(|id| Ok(Arg::KeyVal(id, self.expr()?)))
            },
            self.attempt(|p| {
                p.string("..")?;
                Ok(Arg::Spread(p.expr()?))
            }),
            self.expr().map(Arg::Normal),
        )
    }

    fn params(&mut self) -> P<Vec<Param>> {
        self.in_parens(|p| p.sep_end_by(Self::param, |p| p.sym(",")))
    }

    fn param(&mut self) -> P<Param> {
        alt!(self;
            self.attempt(|p| {
                p.sym("..")?;
                Ok(Param::Sink(p.optional(|p| p.attempt(Self::identifier))?))
            }),
            self.destructuring_bind(false).map(|b| match b {
                Bind::Destructuring(parts) => Param::Destructuring(parts),
                _ => Param::Skip,
            }),
            {
                self.attempt(Self::identifier).and_then(|id| {
                    if self.optional(|p| p.sym(":"))?.is_some() {
                        Ok(Param::Default(id, self.expr()?))
                    } else {
                        Ok(Param::Normal(id))
                    }
                })
            },
            self.sym("_").map(|_| Param::Skip),
        )
    }

    fn bind(&mut self, allow_expr: bool) -> P<Bind> {
        if !allow_expr {
            return alt!(self; self.basic_bind(), self.destructuring_bind(false));
        }
        alt!(self;
            self.destructuring_bind(true),
            self.expr().map(|e| match e {
                Expr::Underscore => Bind::Basic(None),
                Expr::Ident(id) => Bind::Basic(Some(id)),
                e => Bind::Expr(e),
            }),
        )
    }

    fn basic_bind(&mut self) -> P<Bind> {
        self.attempt(|p| {
            let id = alt!(p; p.bind_identifier(), p.in_parens(Self::bind_identifier))?;
            Ok(Bind::Basic(id))
        })
    }

    fn bind_identifier(&mut self) -> P<Option<Ident>> {
        let id = self.identifier_or_underscore()?;
        Ok((&*id != "_").then_some(id))
    }

    fn destructuring_bind(&mut self, allow_expr: bool) -> P<Bind> {
        let part = |p: &mut Self| {
            alt!(p;
                {
                    p.string("..").and_then(|_| {
                        if !allow_expr {
                            return Ok(BindPart::Sink(p.optional(Self::bind_identifier)?.flatten()));
                        }
                        Ok(match p.optional(Self::expr)? {
                            None | Some(Expr::Underscore) => BindPart::Sink(None),
                            Some(Expr::Ident(id)) => BindPart::Sink(Some(id)),
                            Some(e) => BindPart::ExprSink(e),
                        })
                    })
                },
                {
                    p.attempt(|p| {
                        let id = p.bind_identifier()?;
                        p.sym(":")?;
                        Ok(id)
                    })
                    .and_then(|id| match id {
                        None => p.fail(),
                        Some(id) => Ok(BindPart::WithKey(id, p.bind(allow_expr)?)),
                    })
                },
                p.bind(allow_expr).map(BindPart::Simple),
            )
        };
        self.in_parens(|p| Ok(Bind::Destructuring(p.sep_end_by(part, |p| p.sym(","))?)))
    }

    fn let_expr(&mut self) -> P<Expr> {
        self.keyword("let")?;
        let bind = self.bind(false)?;
        let Bind::Basic(name) = &bind else {
            self.sym("=")?;
            return Ok(Expr::Let(Rc::new(bind), Rc::new(self.expr()?)));
        };
        let params = self.optional(Self::params)?;
        let mut value = None;
        if self.optional(|p| p.sym("="))?.is_some() {
            value = Some(self.expr()?);
        }
        match (params, value, name) {
            (None, e, _) => Ok(Expr::Let(Rc::new(bind), Rc::new(e.unwrap_or(Expr::Literal(Literal::None))))),
            (Some(params), Some(e), Some(name)) => {
                Ok(Expr::LetFunc(name.clone(), params.into(), Rc::new(e)))
            }
            _ => self.fail(),
        }
    }

    fn set_expr(&mut self) -> P<Expr> {
        let old = self.st.allow_newlines;
        // An `if` belongs to the rule only when it is on the same line.
        self.st.allow_newlines = 0;
        self.keyword("set")?;
        let mut target = Expr::Ident(self.identifier()?);
        for _ in 0..4 {
            target = self.field_access(target, true)?;
        }
        if !matches!(self.peek(), Some('(' | '[')) {
            return self.fail();
        }
        let args = self.args()?;
        self.st.allow_newlines = old;
        let set = Expr::Set(Rc::new(target), args.into());
        if self.optional(|p| p.keyword("if"))?.is_some() {
            let cond = self.expr()?;
            return Ok(Expr::If(vec![(cond, set)].into()));
        }
        Ok(set)
    }

    fn show_expr(&mut self) -> P<Expr> {
        self.keyword("show")?;
        let from = if self.optional(|p| p.sym(":"))?.is_some() {
            None
        } else {
            let e = self.basic_expr()?;
            self.sym(":")?;
            Some(Rc::new(e))
        };
        Ok(Expr::Show(from, Rc::new(self.basic_expr()?)))
    }

    fn if_expr(&mut self) -> P<Expr> {
        fn clause(p: &mut Parser) -> P<(Expr, Expr)> {
            p.keyword("if")?;
            Ok((p.expr()?, p.block()?))
        }
        let mut clauses = vec![clause(self)?];
        while let Some(c) = self.optional(|p| {
            p.attempt(|p| {
                p.keyword("else")?;
                clause(p)
            })
        })? {
            clauses.push(c);
        }
        if self.optional(|p| p.keyword("else"))?.is_some() {
            clauses.push((Expr::Literal(Literal::Boolean(true)), self.block()?));
        }
        Ok(Expr::If(clauses.into()))
    }

    fn while_expr(&mut self) -> P<Expr> {
        self.keyword("while")?;
        Ok(Expr::While(Rc::new(self.expr()?), Rc::new(self.block()?)))
    }

    fn for_expr(&mut self) -> P<Expr> {
        self.keyword("for")?;
        let bind = self.bind(false)?;
        self.keyword("in")?;
        Ok(Expr::For(Rc::new(bind), Rc::new(self.expr()?), Rc::new(self.block()?)))
    }

    fn import_expr(&mut self) -> P<Expr> {
        fn alias(p: &mut Parser) -> P<Option<Ident>> {
            if p.optional(|p| p.keyword("as"))?.is_some() {
                return Ok(Some(p.identifier()?));
            }
            Ok(None)
        }
        fn items(p: &mut Parser) -> P<Imports> {
            Ok(Imports::Some(p.sep_end_by(|p| Ok((p.identifier()?, alias(p)?)), |p| p.sym(","))?))
        }
        self.keyword("import")?;
        let source = Rc::new(self.expr()?);
        let imports = if self.optional(|p| p.sym(":"))?.is_some() {
            alt!(self; self.sym("*").map(|_| Imports::All), self.in_parens(items), items(self))?
        } else {
            Imports::None(alias(self)?)
        };
        Ok(Expr::Import(source, Rc::new(imports)))
    }

    fn return_expr(&mut self) -> P<Expr> {
        let start = self.pos;
        self.keyword("return")?;
        if self.src[start..self.pos].contains('\n') {
            return Ok(Expr::Return(None));
        }
        Ok(Expr::Return(self.optional(Self::expr)?.map(Rc::new)))
    }
}

/// Removes common indentation and the optional spaces next to the backticks.
fn dedent_raw(code: &str) -> String {
    let mut lines: Vec<&str> = code.split('\n').collect();
    let last = lines.pop().unwrap_or("");
    for l in &mut lines {
        *l = l.strip_suffix('\r').unwrap_or(l);
    }
    let blank = |s: &str| s.chars().all(is_space);
    let indent = |s: &str| s.chars().take_while(|c| is_space(*c)).count();
    let dedent = lines.iter().skip(1).filter(|l| !blank(l)).map(|l| indent(l)).fold(indent(last), usize::min);
    let drop = |s: &'_ str| -> usize { s.char_indices().nth(dedent).map_or(s.len(), |(i, _)| i) };
    let mut out: Vec<&str> = Vec::with_capacity(lines.len() + 1);
    if let Some((first, rest)) = lines.split_first() {
        if !blank(first) {
            out.push(first.strip_prefix(' ').unwrap_or(first));
        }
        out.extend(rest.iter().map(|l| &l[drop(l)..]));
    }
    if !blank(last) {
        let l = &last[drop(last)..];
        let ends_with_tick = l.trim_end_matches(is_space).ends_with('`');
        out.push(if ends_with_tick { l.strip_suffix(' ').unwrap_or(l) } else { l });
    }
    out.join("\n")
}
