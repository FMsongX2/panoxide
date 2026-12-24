//! The man reader. Behaviour is specified by observing pandoc's output.

use crate::readers::inlines::{arg_inlines, in_font, line_inlines, wrapped};
use crate::readers::lexer::{plain, tokenize, Font, Line, Row, Table, Token};
use panoxide_core::ast::*;
use panoxide_core::builder::{self, append_inlines, push_inline, trim_inlines};
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::{util, Env, Error, Input, ReaderOptions, Result};
use std::cell::RefCell;

pub fn read(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let core: &Env = env;
    let name = core.sources.first().map_or("", |(name, _)| name.as_str());
    let warnings = RefCell::new(Vec::new());
    let include = |path: &str, line: usize| {
        let bytes = core.read_file(path).ok();
        if bytes.is_none() {
            let space = if name.is_empty() { "" } else { " " };
            let place = format!("{name}{space}line {line} column 1");
            warnings.borrow_mut().push(format!("Could not load include file {path} at {place}"));
        }
        String::from_utf8(bytes?).ok()
    };
    let tokens = tokenize(&crate::readers::with_final_newline(input, env), &include)?;
    warnings.into_inner().into_iter().for_each(|w| env.warn(w));
    let mut p = Parser {
        toks: &tokens,
        pos: 0,
        meta: Meta::new(),
        opts,
        ids: UsedIdentifiers::new(),
        depth: 0,
        unclosed: [0; 2],
    };
    let blocks = p.blocks()?;
    Ok(Pandoc::new(p.meta, blocks))
}

const MAX_DEPTH: usize = 400;

struct Parser<'a> {
    toks: &'a [Token],
    pos: usize,
    meta: Meta,
    opts: &'a ReaderOptions,
    ids: UsedIdentifiers,
    depth: usize,
    /// Where links end that keep `.nf` and `.EX` before them from being closed.
    unclosed: [usize; 2],
}

#[derive(PartialEq)]
enum ListKind {
    Bullet,
    Ordered(ListNumberStyle, ListNumberDelim),
    Definition,
}

/// The macro ending a link.
fn link_end(name: &str) -> &'static str {
    if name == "UR" {
        "UE"
    } else {
        "ME"
    }
}

const PARAGRAPH: [&str; 4] = ["PP", "P", "LP", "HP"];

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Token> {
        self.toks.get(self.pos)
    }

    /// Name and arguments if a request comes next.
    fn control(&self) -> Option<(&'a str, &'a [Line])> {
        match self.peek()? {
            Token::Control(name, args) => Some((name, args)),
            _ => None,
        }
    }

    fn at(&self, name: &str) -> bool {
        self.control().is_some_and(|(n, _)| n == name)
    }

    fn at_paragraph(&self) -> bool {
        self.control().is_some_and(|(n, _)| PARAGRAPH.contains(&n))
    }

    fn enter(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Error::not_implemented("man page nested too deeply"));
        }
        Ok(())
    }

    fn blocks(&mut self) -> Result<Vec<Block>> {
        let mut out = Vec::new();
        while self.pos < self.toks.len() {
            self.block(&mut out)?;
        }
        Ok(out)
    }

    /// Parses one block, or skips a token that starts none.
    fn block(&mut self, out: &mut Vec<Block>) -> Result<()> {
        self.enter()?;
        match self.control() {
            Some(("SH", args)) => self.header(1, args, out),
            Some(("SS", args)) => self.header(2, args, out),
            Some(("TH", args)) => self.title(args),
            Some(("IP", args)) if !args.is_empty() => self.list(out)?,
            Some(("IP", _)) => {
                self.pos += 1;
                let quoted = self.paragraphs();
                if !quoted.is_empty() {
                    out.push(Block::BlockQuote(quoted));
                }
            }
            Some(("TP", _)) => {
                if !self.definitions(out)? {
                    self.pos += 1;
                }
            }
            Some(("RS", _)) => {
                let blocks = self.indented()?;
                out.push(Block::BlockQuote(blocks));
            }
            Some(("nf" | "EX", _)) => match self.code() {
                Some(b) => out.push(b),
                None => self.pos += 1,
            },
            _ => match self.peek() {
                Some(Token::Table(t)) => {
                    self.pos += 1;
                    out.push(self.table(t)?);
                }
                _ => match self.paragraph() {
                    Some(p) => out.push(p),
                    None => self.pos += 1,
                },
            },
        }
        self.depth -= 1;
        Ok(())
    }

    /// The contents of `.RS` ... `.RE`.
    fn indented(&mut self) -> Result<Vec<Block>> {
        self.pos += 1;
        let mut out = Vec::new();
        while self.pos < self.toks.len() && !self.at("SH") && !self.at("SS") {
            if self.at("RE") {
                self.pos += 1;
                break;
            }
            self.block(&mut out)?;
        }
        Ok(out)
    }

    fn title(&mut self, args: &[Line]) {
        self.pos += 1;
        self.meta = Meta::new();
        for (key, arg) in ["title", "section", "date", "footer", "header"].iter().zip(args) {
            self.meta.insert(key.to_string(), MetaValue::MetaInlines(line_inlines(arg)));
        }
    }

    fn header(&mut self, level: i64, args: &[Line], out: &mut Vec<Block>) {
        self.pos += 1;
        let mut inlines = arg_inlines(args);
        if args.is_empty() {
            if let Some(Token::Text(l)) = self.peek() {
                self.pos += 1;
                inlines = line_inlines(l);
            }
        }
        let id =
            util::heading_identifier(&inlines, self.opts.extensions).map_or(String::new(), |id| self.ids.unique(&id));
        out.push(Block::Header(level, Attr(id, vec![], vec![]), inlines));
    }

    // ---- paragraphs ----

    fn paragraph(&mut self) -> Option<Block> {
        let mut out = self.lines()?;
        trim_inlines(&mut out);
        Some(Block::Para(out))
    }

    /// Consecutive lines and inline macros.
    fn lines(&mut self) -> Option<Vec<Inline>> {
        let mut out = self.inline()?;
        while let Some(next) = self.inline() {
            push_inline(&mut out, Inline::Space);
            append_inlines(&mut out, next);
        }
        Some(out)
    }

    /// Paragraphs separated by blank lines only.
    fn paragraphs(&mut self) -> Vec<Block> {
        let mut out = Vec::new();
        loop {
            let start = self.pos;
            while !out.is_empty() && matches!(self.peek(), Some(Token::Empty)) {
                self.pos += 1;
            }
            match self.paragraph() {
                Some(p) => out.push(p),
                None => {
                    self.pos = start;
                    return out;
                }
            }
        }
    }

    /// The inlines of one line or inline macro.
    fn inline(&mut self) -> Option<Vec<Inline>> {
        let font = |f: char| Font { bold: f == 'B', italic: f == 'I', mono: false };
        let (name, args) = match self.peek()? {
            Token::Text(l) => {
                self.pos += 1;
                return Some(line_inlines(l));
            }
            Token::Control(name, args) => (name.as_str(), args),
            _ => return None,
        };
        let start = self.pos;
        self.pos += 1;
        match name {
            "br" => Some(vec![Inline::LineBreak]),
            "B" | "I" => {
                let i = if !args.is_empty() {
                    arg_inlines(args)
                } else if let Some(Token::Text(l)) = self.peek() {
                    self.pos += 1;
                    line_inlines(l)
                } else {
                    self.pos = start;
                    return None;
                };
                Some(in_font(font(if name == "B" { 'B' } else { 'I' }), i))
            }
            "BI" | "BR" | "IB" | "IR" | "RB" | "RI" => {
                let mut out = Vec::new();
                for (arg, f) in args.iter().zip(name.chars().cycle()) {
                    append_inlines(&mut out, wrapped(font(f), line_inlines(arg)));
                }
                Some(out)
            }
            "SY" => Some(wrapped(font('B'), arg_inlines(args))),
            "YS" => Some(Vec::new()),
            "OP" => {
                let mut out = vec![Inline::Space, Inline::Str("[".into()), Inline::Space];
                let (first, rest) = args.split_at(args.len().min(1));
                if let Some(a) = first.first() {
                    append_inlines(&mut out, wrapped(font('B'), line_inlines(a)));
                }
                let rest = arg_inlines(rest);
                if !rest.is_empty() {
                    push_inline(&mut out, Inline::Space);
                    append_inlines(&mut out, rest);
                }
                append_inlines(&mut out, vec![Inline::Space, Inline::Str("]".into())]);
                Some(out)
            }
            "UR" | "MT" => {
                let end = link_end(name);
                let mut url = args.first().map(plain).unwrap_or_default();
                if name == "MT" {
                    url.insert_str(0, "mailto:");
                }
                let mut text = Vec::new();
                while let Some(Token::Text(l)) = self.peek() {
                    self.pos += 1;
                    append_inlines(&mut text, line_inlines(l));
                }
                match self.control() {
                    Some((n, after)) if n == end => {
                        self.pos += 1;
                        let mut out = vec![Inline::Link(Attr::empty(), text, Target(url, String::new()))];
                        append_inlines(&mut out, arg_inlines(&after[..after.len().min(1)]));
                        Some(out)
                    }
                    _ => {
                        self.pos = start;
                        None
                    }
                }
            }
            _ => {
                self.pos = start;
                None
            }
        }
    }

    // ---- code ----

    /// Verbatim lines. A link in them that is not closed makes this fail.
    fn code(&mut self) -> Option<Block> {
        let ex = self.at("EX");
        if self.pos < self.unclosed[usize::from(ex)] {
            return None;
        }
        let start = self.pos;
        self.pos += 1;
        let mut lines: Vec<String> = Vec::new();
        let text = |l: &Line| util::stringify(&line_inlines(l));
        while let Some(t) = self.peek() {
            self.pos += 1;
            let (name, args) = match t {
                Token::Text(l) => {
                    let text = plain(l);
                    // Lines that only change the font leave no trace.
                    if !(text.is_empty() && !l.is_empty()) {
                        lines.push(text);
                    }
                    continue;
                }
                Token::Empty => {
                    lines.push(String::new());
                    continue;
                }
                Token::Table(_) => {
                    lines.push("TABLE".into());
                    continue;
                }
                Token::Control(name, args) => (name.as_str(), args),
            };
            match name {
                "EE" if ex => break,
                "fi" if !ex => break,
                "SH" | "SS" => {
                    self.pos -= 1;
                    break;
                }
                "br" => lines.push("\n".into()),
                "PP" | "YS" => lines.push(String::new()),
                "OP" if args.is_empty() => lines.push(String::new()),
                "OP" => lines.push(format!(" [ {} ]", util::stringify(&arg_inlines(args)))),
                "SY" => lines.push(util::stringify(&arg_inlines(args))),
                "UR" | "MT" => {
                    let mut link = Vec::new();
                    while let Some(Token::Text(l)) = self.peek() {
                        link.push(text(l));
                        self.pos += 1;
                    }
                    match self.control() {
                        Some((n, args)) if n == link_end(name) => {
                            let mut link = link.join(" ");
                            link.extend(args.first().map(text));
                            lines.push(link);
                            self.pos += 1;
                        }
                        _ if link.is_empty() => {}
                        _ => {
                            self.unclosed[usize::from(ex)] = self.pos;
                            self.pos = start;
                            return None;
                        }
                    }
                }
                "B" | "I" => {
                    let words = match self.peek() {
                        _ if !args.is_empty() => arg_inlines(args),
                        Some(Token::Text(l)) => {
                            self.pos += 1;
                            line_inlines(l)
                        }
                        _ => continue,
                    };
                    let font = Font { bold: true, ..Font::default() };
                    lines.push(util::stringify(&in_font(font, words)));
                }
                "BI" | "BR" | "IB" | "IR" | "RB" | "RI" => lines.push(args.iter().map(text).collect()),
                _ => {}
            }
        }
        Some(Block::CodeBlock(Attr::empty(), lines.join("\n")))
    }

    // ---- lists ----

    fn list(&mut self, out: &mut Vec<Block>) -> Result<()> {
        let mut kind = ListKind::Definition;
        let mut start = 1;
        let mut items: Vec<Vec<Block>> = Vec::new();
        let mut terms: Vec<Vec<Inline>> = Vec::new();
        while let Some(("IP", args)) = self.control() {
            let Some(marker) = args.first() else { break };
            let (k, n) = list_kind(&plain(marker));
            if items.is_empty() {
                kind = k;
                start = n;
            } else if kind != k {
                break;
            }
            let item = self.pos;
            self.pos += 1;
            let mut blocks = Vec::new();
            let save = self.pos;
            while matches!(self.peek(), Some(Token::Empty)) {
                self.pos += 1;
            }
            match self.lines() {
                Some(i) => blocks.push(Block::Para(i)),
                None => {
                    self.pos = save;
                    blocks.push(Block::Para(Vec::new()));
                }
            }
            if !self.continuation(&mut blocks)? {
                self.pos = item;
                break;
            }
            if kind == ListKind::Definition {
                terms.push(builder::text(&plain(marker)));
            }
            items.push(blocks);
        }
        if items.is_empty() {
            // The macro is skipped like an unknown one.
            self.pos += 1;
            return Ok(());
        }
        out.push(match kind {
            ListKind::Bullet => Block::BulletList(items),
            ListKind::Ordered(style, delim) => Block::OrderedList(ListAttributes(start, style, delim), items),
            ListKind::Definition => {
                Block::DefinitionList(terms.into_iter().zip(items).map(|(t, b)| (t, vec![b])).collect())
            }
        });
        Ok(())
    }

    /// Blocks belonging to the current list item.
    fn continuation(&mut self, out: &mut Vec<Block>) -> Result<bool> {
        loop {
            match self.control() {
                Some(("RS", _)) => {
                    self.enter()?;
                    let blocks = self.indented()?;
                    self.depth -= 1;
                    out.extend(blocks);
                    continue;
                }
                Some(("nf" | "EX", _)) => {
                    match self.code() {
                        Some(b) => out.push(b),
                        None => self.pos += 1,
                    }
                    continue;
                }
                Some(("IP", [])) => {
                    self.pos += 1;
                    match self.paragraph() {
                        Some(p) => out.push(p),
                        None => return Ok(false),
                    }
                    continue;
                }
                Some(("IP" | "TP" | "TQ" | "SH" | "SS" | "TH" | "RE" | "PD" | "DT" | "AT" | "UC", _)) => {
                    return Ok(true);
                }
                _ => {}
            }
            if self.at_paragraph() {
                return Ok(true);
            }
            match self.peek() {
                None => return Ok(true),
                Some(Token::Table(t)) => {
                    self.pos += 1;
                    out.push(self.table(t)?);
                }
                _ => match self.paragraph() {
                    Some(p) => out.push(p),
                    None => self.pos += 1,
                },
            }
        }
    }

    /// A definition list of `.TP` items; `false` (and nothing consumed) when
    /// the first `.TP` has no term or no definition.
    fn definitions(&mut self, out: &mut Vec<Block>) -> Result<bool> {
        let mut items = Vec::new();
        while self.at("TP") {
            let start = self.pos;
            self.pos += 1;
            while matches!(self.peek(), Some(Token::Empty)) {
                self.pos += 1;
            }
            let Some(mut term) = self.inline() else {
                self.pos = start;
                break;
            };
            while self.at("TQ") {
                let before = self.pos;
                self.pos += 1;
                let Some(more) = self.inline() else {
                    self.pos = before;
                    break;
                };
                push_inline(&mut term, Inline::LineBreak);
                append_inlines(&mut term, more);
            }
            let mut blocks = Vec::new();
            while matches!(self.peek(), Some(Token::Empty)) {
                self.pos += 1;
            }
            if self.pos >= self.toks.len() {
                self.pos = start;
                break;
            }
            self.block(&mut blocks)?;
            if !self.continuation(&mut blocks)? {
                self.pos = start;
                break;
            }
            items.push((term, vec![blocks]));
        }
        if items.is_empty() {
            return Ok(false);
        }
        out.push(Block::DefinitionList(items));
        Ok(true)
    }

    // ---- tables ----

    /// The blocks of a cell and whether it is one run of text.
    fn cell(&mut self, tokens: &[Token]) -> Result<(Vec<Block>, bool)> {
        self.enter()?;
        let mut inner = Parser {
            toks: tokens,
            pos: 0,
            meta: Meta::new(),
            opts: self.opts,
            ids: std::mem::take(&mut self.ids),
            depth: self.depth,
            unclosed: [0; 2],
        };
        while matches!(inner.peek(), Some(Token::Empty)) {
            inner.pos += 1;
        }
        let plain = inner.lines().filter(|_| inner.pos == tokens.len());
        let is_text = plain.is_some();
        let blocks = match plain {
            Some(mut i) => {
                trim_inlines(&mut i);
                Ok(if i.is_empty() { vec![] } else { vec![Block::Plain(i)] })
            }
            None => {
                inner.pos = 0;
                inner.blocks()
            }
        };
        self.ids = inner.ids;
        self.depth -= 1;
        Ok((blocks?, is_text))
    }

    fn table(&mut self, t: &Table) -> Result<Block> {
        if !t.simple || t.rows.is_empty() {
            return Ok(Block::Para(vec![Inline::Str("TABLE".into())]));
        }
        let mut rows = Vec::new();
        let mut head = Vec::new();
        // Whether all cells are runs of text.
        let mut simple = true;
        for (i, r) in t.rows.iter().enumerate() {
            let cells = match r {
                Row::Rule(_)
                    if i == 1 && t.formats.len() > 1 && rows.iter().flatten().any(|c: &Vec<Block>| !c.is_empty()) =>
                {
                    head = std::mem::take(&mut rows);
                    continue;
                }
                Row::Rule(c) => vec![vec![Block::Plain(vec![Inline::Str(c.to_string())])]],
                Row::Cells(cells) => {
                    let mut row = Vec::with_capacity(cells.len());
                    for c in cells {
                        let (blocks, is_text) = self.cell(c)?;
                        simple &= is_text;
                        row.push(blocks);
                    }
                    row.truncate(t.formats.len());
                    row
                }
            };
            rows.push(cells);
        }
        let mut cells = head.iter().chain(&rows).flatten();
        if cells.all(|c| matches!(c.as_slice(), [] | [Block::Para(_) | Block::Plain(_)])) {
            for b in head.iter_mut().chain(&mut rows).flatten().flatten() {
                if let Block::Para(i) = b {
                    *b = Block::Plain(std::mem::take(i));
                }
            }
        }
        let width = if simple { ColWidth::ColWidthDefault } else { ColWidth::ColWidth(1.0 / t.formats.len() as f64) };
        let align = |c: &char| match c {
            'c' => Alignment::AlignCenter,
            'r' | 'n' => Alignment::AlignRight,
            _ => Alignment::AlignLeft,
        };
        let specs = t.formats.iter().map(|c| ColSpec(align(c), width)).collect();
        let to_rows = |rows: Vec<Vec<Vec<Block>>>| {
            let row = |cells: Vec<Vec<Block>>| {
                panoxide_core::ast::Row(Attr::empty(), cells.into_iter().map(builder::simple_cell).collect())
            };
            rows.into_iter().map(row).collect::<Vec<_>>()
        };
        Ok(builder::table(
            Attr::empty(),
            Caption::default(),
            specs,
            TableHead(Attr::empty(), to_rows(head)),
            vec![TableBody(Attr::empty(), 0, vec![], to_rows(rows))],
            TableFoot(Attr::empty(), vec![]),
        ))
    }
}

/// Kind and start number of a list from the marker of its first item.
fn list_kind(marker: &str) -> (ListKind, i64) {
    if matches!(marker, "\u{b7}" | "\u{2022}" | "*" | "-" | "+") {
        return (ListKind::Bullet, 1);
    }
    match ordered_marker(marker) {
        Some((n, style, delim)) => (ListKind::Ordered(style, delim), n),
        None => (ListKind::Definition, 1),
    }
}

/// Reads an ordered list marker at the start of `s`.
/// What follows the label of an example. Its letters and digits can have single
/// hyphens and underscores before them.
fn after_example_label(mut s: &str) -> &str {
    loop {
        let t = s.trim_start_matches(char::is_alphanumeric);
        match t.strip_prefix(['-', '_']) {
            Some(r) if r.starts_with(char::is_alphanumeric) => s = r,
            _ => return t,
        }
    }
}

fn ordered_marker(s: &str) -> Option<(i64, ListNumberStyle, ListNumberDelim)> {
    use ListNumberDelim::*;
    let (inner, paren) = match s.strip_prefix('(') {
        Some(r) => (r, true),
        None => (s, false),
    };
    let (rest, n, style) = if let Some(label) = inner.strip_prefix('@') {
        (after_example_label(label), 1, ListNumberStyle::Example)
    } else {
        let end = inner.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(inner.len());
        let (n, style) = number(&inner[..end])?;
        (&inner[end..], n, style)
    };
    let delim = match rest.chars().next() {
        Some(')') if paren => TwoParens,
        Some(')') => OneParen,
        Some('.') => Period,
        None => DefaultDelim,
        _ => return None,
    };
    Some((n, style, delim))
}

fn number(s: &str) -> Option<(i64, ListNumberStyle)> {
    use ListNumberStyle::*;
    if s.is_empty() {
        return None;
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        return Some((s.parse().ok()?, Decimal));
    }
    let upper = s.chars().all(|c| c.is_ascii_uppercase());
    if !upper && !s.chars().all(|c| c.is_ascii_lowercase()) {
        return None;
    }
    let single = s.len() == 1;
    if !single || s.eq_ignore_ascii_case("i") {
        let n = roman(&s.to_ascii_lowercase())?;
        return Some((n, if upper { UpperRoman } else { LowerRoman }));
    }
    let n = (s.to_ascii_lowercase().bytes().next()? - b'a') as i64 + 1;
    Some((n, if upper { UpperAlpha } else { LowerAlpha }))
}

/// Value of a well-formed lowercase roman numeral.
fn roman(mut s: &str) -> Option<i64> {
    let mut total = 0;
    while let Some(r) = s.strip_prefix('m') {
        total += 1000;
        s = r;
    }
    for (one, five, ten, unit) in [('c', 'd', 'm', 100), ('x', 'l', 'c', 10), ('i', 'v', 'x', 1)] {
        if let Some(r) = s.strip_prefix([one]) {
            if let Some(r) = r.strip_prefix(ten) {
                total += 9 * unit;
                s = r;
                continue;
            }
            if let Some(r) = r.strip_prefix(five) {
                total += 4 * unit;
                s = r;
                continue;
            }
        }
        if let Some(r) = s.strip_prefix(five) {
            total += 5 * unit;
            s = r;
        }
        for _ in 0..3 {
            if let Some(r) = s.strip_prefix(one) {
                total += unit;
                s = r;
            }
        }
    }
    (s.is_empty() && total > 0).then_some(total)
}
