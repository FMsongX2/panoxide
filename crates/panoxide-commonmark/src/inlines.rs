//! Inline parsing, ported from commonmark 0.3.1, `Commonmark.Inlines`, and
//! the inline extensions of commonmark-extensions 0.2.7.3. Copyright John
//! MacFarlane (c) 2018. BSD-3-Clause, see `licenses/commonmark-hs.txt`.

use crate::attributes::{add_to_inlines, attributes, raw_attribute};
use crate::autolink::{autolink, Autolinks};
use crate::brackets::{process_brackets, Links};
use crate::chars::normalize_label;
use panoxide_core::chars::is_space;
use crate::chunk::{ranged, token_range, un_chunk, Chunk, ChunkKind};
use crate::cursor::Cur;
use crate::emphasis::process_emphasis;
use crate::entity::{entity, un_entity};
use crate::link::LinkInfo;
use crate::node::Node;
use crate::starts::footnote_label;
use crate::syntax::{Syntax, TitlePosition};
use crate::tag::Enders;
use crate::tokens::{untokenize, Tok, Ty};
use panoxide_core::ast::{Attr, Block, Inline, MathType, Target};
use panoxide_core::builder::{append_inlines, text};
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};

/// What inline content can refer to.
#[derive(Clone, Copy)]
pub struct Context<'c, 'a> {
    pub syn: &'c Syntax,
    pub names: &'c [String],
    pub links: &'c HashMap<String, LinkInfo>,
    pub footnotes: &'c HashMap<String, Node<'a>>,
    /// Rendered footnotes; without them references give empty notes.
    pub notes: Option<&'c HashMap<String, Vec<Block>>>,
    /// The footnote being rendered, which cannot refer to itself.
    pub current_note: Option<&'c str>,
    /// Set when inlines are nested too deeply; the result is then incomplete.
    pub too_deep: &'c Cell<bool>,
}

/// Parses the text of a block.
pub fn parse_inlines(ctx: Context, toks: &[Tok]) -> Vec<Inline> {
    let Some(first) = toks.iter().position(|t| !t.is_white()) else { return Vec::new() };
    let last = toks.iter().rposition(|t| !t.is_white()).unwrap_or(first);
    let toks = &toks[first..=last];
    if let [Tok { ty: Ty::Word, text, .. }] = toks {
        if !ctx.syn.sourcepos {
            return vec![Inline::Str((*text).into())];
        }
    }
    let mut chunks = Vec::new();
    let mut from = 0;
    let mut links = Links::default();
    loop {
        Chunker::new(ctx, toks, from).run(&mut chunks);
        // A chunk can straddle the end of a link, as in "[a](b`)`"; then the
        // text after the link is split into chunks again.
        match process_brackets(ctx, toks, &mut chunks, &mut links) {
            Some(restart) => from = restart,
            None => break,
        }
    }
    un_chunk(ctx, toks, process_emphasis(ctx, toks, chunks))
}

/// Splits tokens into chunks.
struct Chunker<'c, 't, 'a> {
    ctx: Context<'c, 'a>,
    syn: &'c Syntax,
    cur: Cur<'t, 'a>,
    /// First token; what precedes it counts as a line ending.
    from: usize,
    enders: Enders,
    /// Start tokens of the runs of backticks after the cursor, by length.
    backticks: Option<HashMap<usize, VecDeque<usize>>>,
    autolinks: Autolinks,
    /// The first `]` at or after the token index given first.
    next_bracket: Option<(usize, Option<usize>)>,
}

impl<'c, 't, 'a> Chunker<'c, 't, 'a> {
    fn new(ctx: Context<'c, 'a>, toks: &'t [Tok<'a>], from: usize) -> Self {
        Chunker {
            ctx,
            syn: ctx.syn,
            cur: Cur::new(toks, from),
            from,
            enders: Enders::default(),
            backticks: None,
            autolinks: Autolinks::default(),
            next_bracket: None,
        }
    }

    fn run(&mut self, out: &mut Vec<Chunk>) {
        while !self.cur.eof() {
            let start = self.cur.i;
            let kind = self.chunk();
            out.push(Chunk { kind, pos: start, start, end: self.cur.i, depth: 0 });
        }
    }

    fn chunk(&mut self) -> ChunkKind {
        if self.syn.attributes {
            if let Some(attrs) = self.attributes() {
                return ChunkKind::Attributes(attrs);
            }
        }
        let mut inlines = Vec::new();
        let start = self.cur.i;
        while let Some(new) = self.inline() {
            append_inlines(&mut inlines, new);
        }
        if self.cur.i > start {
            return ChunkKind::Parsed(inlines);
        }
        let Some(t) = self.cur.next_tok() else { return ChunkKind::Parsed(inlines) };
        match t.ty {
            Ty::Sym(ch) if self.syn.is_delimiter(ch) => self.delimiter(ch, start),
            _ => {
                let mut inlines = text(t.text);
                self.add_range(start, &mut inlines);
                ChunkKind::Parsed(inlines)
            }
        }
    }

    fn attributes(&mut self) -> Option<crate::attributes::Attributes> {
        if !self.cur.at_sym('{') {
            return None;
        }
        self.cur.attempt(attributes)
    }

    fn add_range(&self, start: usize, inlines: &mut [Inline]) {
        if self.syn.sourcepos {
            let range = token_range(&self.cur.toks[start..self.cur.i], self.cur.pos());
            ranged(self.ctx.names, &range, inlines);
        }
    }

    /// Type of the token before `i`.
    fn before(&self, i: usize) -> Ty {
        if i > self.from {
            self.cur.toks[i - 1].ty
        } else {
            Ty::LineEnd
        }
    }

    fn delimiter(&mut self, ch: char, start: usize) -> ChunkKind {
        let format = self.syn.format(ch);
        if format.is_some() {
            self.cur.count_sym(ch);
        }
        let is_white = |ty| matches!(ty, Ty::Spaces | Ty::UnicodeSpace | Ty::LineEnd);
        let before = self.before(start);
        let after = self.cur.peek_ty().unwrap_or(Ty::LineEnd);
        let punctuation = !format.is_some_and(|f| f.ignore_punctuation);
        let intraword = format.is_none_or(|f| f.intraword);
        let (white_before, white_after) = (is_white(before), is_white(after));
        let punct_before = punctuation && matches!(before, Ty::Sym(_));
        let punct_after = punctuation && matches!(after, Ty::Sym(_));
        let left = !white_after && (!punct_after || white_before || punct_before);
        let right = !white_before && (!punct_before || white_after || punct_after);
        ChunkKind::Delim {
            ch,
            can_open: left && (intraword || !right || punct_before),
            can_close: right && (intraword || !left || punct_after),
            len: self.cur.i - start,
        }
    }

    /// One inline element that contains no other inlines, with its attributes.
    fn inline(&mut self) -> Option<Vec<Inline>> {
        let start = self.cur;
        let Some(mut inlines) = self.bare_inline() else {
            self.cur = start;
            return None;
        };
        self.add_range(start.i, &mut inlines);
        if self.syn.attributes {
            if let Some(attrs) = self.attributes() {
                add_to_inlines(&attrs, &mut inlines);
            }
        }
        Some(inlines)
    }

    fn bare_inline(&mut self) -> Option<Vec<Inline>> {
        let t = self.cur.peek()?;
        let syn = self.syn;
        let start = self.cur;
        let element = match t.ty {
            Ty::Word => None,
            Ty::Sym('.' | '-') if syn.smart => self.smart_punctuation(),
            Ty::Sym(':') if syn.emoji => self.emoji(),
            Ty::Sym('$') if syn.math => self.math(),
            Ty::Sym('[') => {
                let note = if syn.footnotes { self.footnote_reference() } else { None };
                note.or_else(|| {
                    self.cur = start;
                    syn.wikilinks.and_then(|title| self.wikilink(title))
                })
            }
            _ => None,
        };
        if let Some(i) = element {
            return Some(vec![i]);
        }
        self.cur = start;
        if syn.autolinks && matches!(t.ty, Ty::Word | Ty::Sym('.' | '-' | '_' | '+')) {
            let before = (self.cur.i > self.from).then(|| self.before(self.cur.i));
            if let Some(url_prefix) = autolink(&mut self.cur, before, &mut self.autolinks) {
                let label = untokenize(&self.cur.toks[start.i..self.cur.i]);
                return Some(vec![link(format!("{url_prefix}{label}"), &label)]);
            }
            self.cur = start;
        }
        self.cur.advance();
        Some(match t.ty {
            Ty::Word | Ty::UnicodeSpace => vec![Inline::Str(t.text.into())],
            Ty::LineEnd if syn.hard_line_breaks => vec![Inline::LineBreak],
            Ty::LineEnd => vec![Inline::SoftBreak],
            Ty::Spaces if self.cur.at(Ty::LineEnd) => {
                if t.text.len() >= 2 {
                    self.cur.advance();
                    vec![Inline::LineBreak]
                } else {
                    Vec::new()
                }
            }
            Ty::Spaces => vec![Inline::Space],
            Ty::Sym('\\') => match self.cur.peek() {
                Some(Tok { ty: Ty::Sym(ch), .. }) if ch.is_ascii() => {
                    self.cur.advance();
                    vec![Inline::Str(ch.into())]
                }
                Some(Tok { ty: Ty::LineEnd, .. }) => {
                    self.cur.advance();
                    vec![Inline::LineBreak]
                }
                _ => vec![Inline::Str("\\".into())],
            },
            Ty::Sym('&') => match entity(&self.cur.toks[start.i..]) {
                Some((resolved, n)) => {
                    self.cur.i = start.i + n;
                    text(&resolved)
                }
                None => vec![Inline::Str("&".into())],
            },
            Ty::Sym('`') => vec![self.code_span(start.i)],
            Ty::Sym('<') => vec![self.angle(start.i)],
            _ => return None,
        })
    }

    /// Adds attributes that directly follow an element, before its source range.
    fn with_attributes(&mut self, inline: Inline) -> Inline {
        let mut one = [inline];
        if self.syn.attributes {
            if let Some(attrs) = self.attributes() {
                add_to_inlines(&attrs, &mut one);
            }
        }
        let [inline] = one;
        inline
    }

    /// Ellipses and dashes.
    fn smart_punctuation(&mut self) -> Option<Inline> {
        let start = self.cur.i;
        if self.cur.at_sym('.') {
            self.cur.sym('.')?;
            self.cur.sym('.')?;
            self.cur.sym('.')?;
            return Some(Inline::Str("…".into()));
        }
        self.cur.count_sym('-');
        let n = self.cur.i - start;
        if n < 2 {
            return None;
        }
        let (em, en) = match (n % 3, n % 2) {
            (0, _) => (n / 3, 0),
            (_, 0) => (0, n / 2),
            (2, _) => ((n - 2) / 3, 1),
            _ => ((n - 4) / 3, 2),
        };
        Some(Inline::Str("—".repeat(em) + &"–".repeat(en)))
    }

    fn emoji(&mut self) -> Option<Inline> {
        self.cur.sym(':')?;
        let start = self.cur.i;
        self.cur.skip_while(|t| matches!(t.ty, Ty::Word | Ty::Sym('_' | '+' | '-')));
        let alias = untokenize(&self.cur.toks[start..self.cur.i]);
        self.cur.sym(':')?;
        let emoji = panoxide_core::emoji::from_alias(&alias)?;
        let attr = Attr(String::new(), vec!["emoji".into()], vec![("data-emoji".into(), alias)]);
        let span = Inline::Span(attr, vec![Inline::Str(emoji.into())]);
        Some(self.with_attributes(span))
    }

    fn math(&mut self) -> Option<Inline> {
        self.cur.sym('$')?;
        let display = self.cur.sym('$').is_some();
        if !display && self.cur.peek().is_some_and(|t| t.is_white()) {
            return None;
        }
        let start = self.cur.i;
        let mut braces = 0;
        let end = loop {
            if braces > 1000 {
                return None;
            }
            let i = self.cur.i;
            match self.cur.next_tok()?.ty {
                Ty::Sym('$') if braces == 0 => {
                    if !display || self.cur.sym('$').is_some() {
                        break i;
                    }
                }
                Ty::Sym('\\') => {
                    self.cur.next_tok()?;
                }
                Ty::Sym('{') => braces += 1,
                Ty::Sym('}') => {
                    if braces == 0 {
                        return None;
                    }
                    braces -= 1;
                }
                _ => {}
            }
        };
        let content = untokenize(&self.cur.toks[start..end]);
        let math = if display {
            Inline::Math(MathType::DisplayMath, content)
        } else {
            let before_digit =
                matches!(self.cur.peek(), Some(t) if t.ty == Ty::Word && t.text.starts_with(|c: char| c.is_ascii_digit()));
            if before_digit || content.is_empty() || content.ends_with([' ', '\t', '\r', '\n']) {
                return None;
            }
            Inline::Math(MathType::InlineMath, content)
        };
        Some(self.with_attributes(math))
    }

    fn footnote_reference(&mut self) -> Option<Inline> {
        let label = footnote_label(&mut self.cur)?;
        let key = normalize_label(&label);
        if self.ctx.current_note == Some(&key) || !self.ctx.footnotes.contains_key(&key) {
            return None;
        }
        let blocks = self.ctx.notes.and_then(|n| n.get(&key)).cloned().unwrap_or_default();
        Some(self.with_attributes(Inline::Note(blocks)))
    }

    fn wikilink(&mut self, title_position: TitlePosition) -> Option<Inline> {
        self.cur.sym('[')?;
        self.cur.sym('[')?;
        if self.cur.at_sym('[') {
            return None;
        }
        let start = self.cur.i;
        let end = match self.next_bracket {
            Some((from, next)) if from <= start && next.is_none_or(|n| n >= start) => next,
            _ => {
                let next = self.cur.toks[start..].iter().position(|t| t.is_sym(']')).map(|n| start + n);
                self.next_bracket = Some((start, next));
                next
            }
        }?;
        self.cur.i = end;
        self.cur.sym(']')?;
        self.cur.sym(']')?;
        let toks = &self.cur.toks[start..end];
        let (title, url) = match toks.iter().position(|t| t.is_sym('|')) {
            None => (un_entity(toks), un_entity(toks)),
            Some(i) => {
                let (before, after) = (un_entity(&toks[..i]), un_entity(&toks[i + 1..]));
                match title_position {
                    TitlePosition::BeforePipe => (before, after),
                    TitlePosition::AfterPipe => (after, before),
                }
            }
        };
        let attr = Attr(String::new(), vec!["wikilink".into()], Vec::new());
        let target = Target(url.trim_matches(is_space).into(), String::new());
        Some(Inline::Link(attr, text(title.trim_matches(is_space)), target))
    }

    /// A code span, raw content, or unmatched backticks.
    fn code_span(&mut self, start: usize) -> Inline {
        self.cur.count_sym('`');
        let len = self.cur.i - start;
        let toks = self.cur.toks;
        let backticks = self.backticks.get_or_insert_with(|| {
            let mut runs: HashMap<usize, VecDeque<usize>> = HashMap::new();
            let mut i = start;
            while i < toks.len() {
                let from = i;
                while toks.get(i).is_some_and(|t| t.is_sym('`')) {
                    i += 1;
                }
                if i > from {
                    runs.entry(i - from).or_default().push_back(from);
                } else {
                    i += 1;
                }
            }
            runs
        });
        let runs = backticks.entry(len).or_default();
        while runs.front().is_some_and(|i| *i <= start) {
            runs.pop_front();
        }
        let Some(end) = runs.pop_front() else { return Inline::Str("`".repeat(len)) };
        let content = untokenize(&toks[self.cur.i..end]);
        self.cur.i = end + len;
        if self.syn.raw_attribute {
            if let Some(format) = self.cur.attempt(raw_attribute) {
                return Inline::RawInline(format, content);
            }
        }
        Inline::Code(Attr::empty(), normalize_code(&content))
    }

    /// An autolink in angle brackets, an HTML tag, or `<`.
    fn angle(&mut self, start: usize) -> Inline {
        if let Some((target, label)) = self.cur.attempt(uri_or_email) {
            return link(target, &label);
        }
        if self.enders.html_tag(&mut self.cur).is_some() {
            return Inline::RawInline("html".into(), untokenize(&self.cur.toks[start..self.cur.i]));
        }
        Inline::Str("<".into())
    }
}

fn link(target: String, label: &str) -> Inline {
    Inline::Link(Attr::empty(), text(label), Target(target, String::new()))
}

fn normalize_code(content: &str) -> String {
    let s = content.replace('\n', " ");
    if s.len() >= 2 && s.starts_with(' ') && s.ends_with(' ') && s.bytes().any(|b| b != b' ') {
        s[1..s.len() - 1].into()
    } else {
        s
    }
}

/// The content of `<scheme:...>` or `<name@host>` after the opening bracket;
/// returns the target and the label.
fn uri_or_email(c: &mut Cur) -> Option<(String, String)> {
    let result = match c.attempt(uri) {
        Some(uri) => (uri.clone(), uri),
        None => {
            let email = email(c)?;
            (format!("mailto:{email}"), email)
        }
    };
    c.sym('>')?;
    Some(result)
}

fn uri(c: &mut Cur) -> Option<String> {
    let start = c.i;
    c.word(|w| w.is_ascii() && w.starts_with(|c: char| c.is_ascii_alphabetic()))?;
    c.skip_while(|t| matches!(t.ty, Ty::Word | Ty::Sym('+' | '.' | '-')));
    let scheme_len: usize = c.toks[start..c.i].iter().map(|t| t.text.chars().count()).sum();
    if !(2..=32).contains(&scheme_len) {
        return None;
    }
    c.sym(':')?;
    c.skip_while(|t| match t.ty {
        Ty::Spaces | Ty::LineEnd => false,
        Ty::Sym(ch) => ch > ' ' && ch != '<' && ch != '>',
        _ => true,
    });
    Some(untokenize(&c.toks[start..c.i]))
}

fn email(c: &mut Cur) -> Option<String> {
    let start = c.i;
    c.skip_while(|t| match t.ty {
        Ty::Word => t.text.is_ascii(),
        Ty::Sym(ch) => ".!#$%&'*+/=?^_`{|}~-]".contains(ch),
        _ => false,
    });
    if c.i == start {
        return None;
    }
    c.sym('@')?;
    loop {
        c.word(str::is_ascii)?;
        loop {
            if c.at_sym('-') {
                c.advance();
                if c.eof() || c.at_sym('.') {
                    return None;
                }
            } else if c.word(str::is_ascii).is_none() {
                break;
            }
        }
        if c.sym('.').is_none() {
            break;
        }
    }
    Some(untokenize(&c.toks[start..c.i]))
}
