// Ported from djot 0.1.4.3, module Djot.Blocks (https://hackage.haskell.org/package/djot).
// Copyright (c) 2023 John MacFarlane. MIT license; the text is in licenses/djot.txt.

//! Block parsing: a stack of open containers fed line by line.

use super::ast::*;
use super::attributes::{is_ws, parse_attributes, AttrParser, AttrResult};
use super::inlines::{is_marker_byte, parse_inlines, parse_table_cells, Chunk};
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::{Error, Result};

/// Which blocks a container may hold, and which kind a block is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Class {
    Normal,
    ListItem,
    Caption,
    Document,
}

#[derive(Debug, Clone, PartialEq)]
enum ListType {
    Bullet(u8),
    Ordered(OrderedAttr),
    Definition,
    Task(bool),
}

impl ListType {
    fn matches(&self, other: &ListType) -> bool {
        match (self, other) {
            (ListType::Bullet(a), ListType::Bullet(b)) => a == b,
            (ListType::Ordered(a), ListType::Ordered(b)) => a.style == b.style && a.delim == b.delim,
            (ListType::Definition, ListType::Definition) | (ListType::Task(_), ListType::Task(_)) => true,
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
enum Kind {
    Doc,
    ListItem { indent: usize, types: Vec<ListType> },
    List,
    Section { level: usize, id: String },
    BlockQuote,
    Table(Vec<Vec<Cell>>),
    Caption(usize),
    ThematicBreak,
    Heading(usize, Inlines),
    CodeBlock { ticks: usize, lang: String, indent: usize },
    Div { colons: usize, label: String },
    Attributes(usize),
    Reference(String),
    Footnote(usize, String),
    Para(Inlines),
}

impl Kind {
    fn class(&self) -> Class {
        match self {
            Kind::Doc => Class::Document,
            Kind::ListItem { .. } => Class::ListItem,
            Kind::Caption(_) => Class::Caption,
            _ => Class::Normal,
        }
    }

    fn contains(&self) -> Option<Class> {
        match self {
            Kind::Doc
            | Kind::ListItem { .. }
            | Kind::Section { .. }
            | Kind::BlockQuote
            | Kind::Caption(_)
            | Kind::Div { .. }
            | Kind::Footnote(..) => Some(Class::Normal),
            Kind::List => Some(Class::ListItem),
            Kind::Table(_) => Some(Class::Caption),
            _ => None,
        }
    }

    fn contains_lines(&self) -> bool {
        self.contains().is_none() || matches!(self, Kind::Table(_) | Kind::Footnote(..))
    }
}

#[derive(Debug)]
struct Container {
    kind: Kind,
    children: Vec<Container>,
    text: Vec<Chunk>,
    start: (usize, usize),
    end: (usize, usize),
    attr: Attr,
}

/// Outcome of checking whether an open container goes on in the current line.
enum Continue {
    Yes,
    /// The container ends, and the matched text (a closing fence) is consumed.
    Closed,
    No,
}

struct Parser<'a> {
    text: &'a str,
    s: &'a [u8],
    pos: usize,
    line: usize,
    column: usize,
    sourcepos: bool,
    stack: Vec<Container>,
    doc: Doc,
    attributes: Attr,
    last_attribute_line: usize,
    attr_parser: Option<AttrParser>,
    ids: UsedIdentifiers,
    last_line: usize,
    last_column: usize,
}

type Mark = (usize, usize, usize);

pub fn parse_doc(text: &str, sourcepos: bool) -> Result<Doc> {
    let mut p = Parser {
        text,
        s: text.as_bytes(),
        pos: 0,
        line: 1,
        column: 1,
        sourcepos,
        stack: vec![Container {
            kind: Kind::Doc,
            children: Vec::new(),
            text: Vec::new(),
            start: (1, 0),
            end: (1, 0),
            attr: Attr::default(),
        }],
        doc: Doc::default(),
        attributes: Attr::default(),
        last_attribute_line: 0,
        attr_parser: None,
        ids: UsedIdentifiers::new(),
        last_line: 1,
        last_column: 0,
    };
    loop {
        p.process_line()?;
        if p.pos >= p.s.len() {
            break;
        }
    }
    while p.stack.len() > 1 {
        p.close_current()?;
    }
    if let Some(root) = p.stack.pop() {
        p.doc.blocks = p.finalize_all(root.children);
    }
    Ok(p.doc)
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    fn mark(&self) -> Mark {
        (self.pos, self.line, self.column)
    }

    fn reset(&mut self, m: Mark) {
        (self.pos, self.line, self.column) = m;
    }

    fn advance(&mut self) {
        match self.s[self.pos] {
            b'\n' => {
                self.line += 1;
                self.column = 1;
            }
            b'\t' => self.column += 4 - (self.column - 1) % 4,
            0x80..=0xBF => {}
            _ => self.column += 1,
        }
        self.pos += 1;
    }

    fn eat(&mut self, c: u8) -> bool {
        let ok = self.peek() == Some(c);
        if ok {
            self.advance();
        }
        ok
    }

    fn skip_while(&mut self, f: impl Fn(u8) -> bool) -> &'a str {
        let start = self.pos;
        while self.peek().is_some_and(&f) {
            self.advance();
        }
        // The predicates never stop inside a multi-byte character.
        self.text.get(start..self.pos).unwrap_or_default()
    }

    fn skip_blanks(&mut self) {
        self.skip_while(|b| b == b' ' || b == b'\t');
    }

    fn at_endline(&self) -> bool {
        matches!(self.peek(), Some(b'\n' | b'\r'))
    }

    fn endline(&mut self) {
        self.eat(b'\r');
        self.eat(b'\n');
    }

    fn before_ws(&self) -> bool {
        self.peek().is_some_and(is_ws)
    }

    fn before_blank_line(&self) -> bool {
        self.s[self.pos..].iter().find(|b| !matches!(b, b' ' | b'\r' | b'\t')).is_none_or(|b| *b == b'\n')
    }

    /// Runs `f`, going back when it returns `None`.
    fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let m = self.mark();
        let r = f(self);
        if r.is_none() {
            self.reset(m);
        }
        r
    }

    fn tip(&self) -> &Kind {
        &self.stack[self.stack.len() - 1].kind
    }

    fn process_line(&mut self) -> Result<()> {
        // Find the containers that do not go on in this line.
        let mut open = self.stack.len();
        for i in 0..self.stack.len() {
            let m = self.mark();
            match self.continues(i) {
                Continue::Yes => continue,
                Continue::Closed => {
                    self.last_line = self.line;
                    self.last_column = self.column - 1;
                }
                Continue::No => self.reset(m),
            }
            open = i;
            break;
        }
        let all_match = open == self.stack.len();
        let was_para = matches!(self.tip(), Kind::Para(_));
        let lazy = !all_match && was_para && !self.starts_container(open) && !self.before_blank_line();
        if lazy {
            // Closing the containers has allocated identifiers even though the
            // containers stay open.
            for i in (open..self.stack.len()).rev() {
                self.reserve_section_id(i);
            }
        } else {
            while self.stack.len() > open {
                self.close_current()?;
            }
            while self.start_container()? {}
            if !self.before_blank_line() && matches!(self.tip().contains(), Some(Class::Normal | Class::ListItem)) {
                self.skip_blanks();
                let column = self.column;
                self.add_container(Kind::Para(Inlines::default()), column)?;
            }
        }
        let (line, column, start) = (self.line, self.column, self.pos);
        self.skip_while(|b| b != b'\n' && b != b'\r');
        self.last_column = self.column - 1;
        self.last_line = line;
        self.endline();
        let i = self.stack.len() - 1;
        if self.stack[i].kind.contains_lines() {
            let text = self.text[start..self.pos].to_string();
            self.stack[i].text.push(Chunk { line, column, text });
        }
        Ok(())
    }

    fn continues(&mut self, i: usize) -> Continue {
        let m = self.mark();
        match &self.stack[i].kind {
            Kind::Doc | Kind::List | Kind::Section { .. } => Continue::Yes,
            Kind::ListItem { indent, .. } => {
                let indent = *indent;
                self.skip_blanks();
                let ends =
                    self.column <= indent && (!matches!(self.tip(), Kind::Para(_)) || self.list_marker().is_some());
                self.reset(m);
                if !ends || self.before_blank_line() {
                    Continue::Yes
                } else {
                    Continue::Closed
                }
            }
            Kind::BlockQuote => {
                self.skip_blanks();
                if self.eat(b'>') && self.before_ws() {
                    Continue::Yes
                } else {
                    Continue::No
                }
            }
            Kind::Table(_) => {
                let no_more_rows = self.stack[i].text.last().is_some_and(|c| !c.text.contains('|'));
                let has_children = !self.stack[i].children.is_empty();
                self.skip_blanks();
                let caption = self.peek() == Some(b'^') && matches!(self.s.get(self.pos + 1), Some(b' ' | b'\t'));
                let goes_on =
                    (!no_more_rows && self.is_table_row()) || caption || has_children || self.before_blank_line();
                if goes_on {
                    Continue::Yes
                } else {
                    Continue::No
                }
            }
            Kind::Caption(indent) | Kind::Footnote(indent, _) => {
                let indent = *indent;
                self.skip_blanks();
                if self.column > indent || self.before_blank_line() {
                    Continue::Yes
                } else {
                    self.reset(m);
                    Continue::Closed
                }
            }
            Kind::ThematicBreak => Continue::Closed,
            Kind::Heading(level, _) => {
                let level = *level;
                self.skip_blanks();
                let m = self.mark();
                if self.skip_while(|b| b == b'#').len() == level {
                    self.skip_blanks();
                    return Continue::Yes;
                }
                self.reset(m);
                if self.peek().is_none_or(|b| matches!(b, b'#' | b'\n' | b'\r')) {
                    Continue::Closed
                } else {
                    Continue::Yes
                }
            }
            Kind::CodeBlock { ticks, indent, .. } => {
                let (ticks, indent) = (*ticks, *indent);
                while self.column < indent && matches!(self.peek(), Some(b' ' | b'\t')) {
                    self.advance();
                }
                let closed = self.attempt(|p| {
                    p.skip_blanks();
                    let n = p.skip_while(|b| b == b'`').len();
                    p.skip_blanks();
                    (n >= ticks && p.at_endline()).then_some(())
                });
                if closed.is_some() {
                    Continue::Closed
                } else {
                    Continue::Yes
                }
            }
            Kind::Div { colons, .. } => {
                let colons = *colons;
                if matches!(self.tip(), Kind::CodeBlock { .. }) {
                    return Continue::Yes;
                }
                let closed = self.attempt(|p| {
                    p.skip_blanks();
                    let n = p.skip_while(|b| b == b':').len();
                    p.skip_blanks();
                    (n >= colons && p.at_endline()).then_some(())
                });
                if closed.is_some() {
                    Continue::Closed
                } else {
                    Continue::Yes
                }
            }
            Kind::Attributes(indent) => {
                let indent = *indent;
                self.skip_blanks();
                if self.column <= indent {
                    return Continue::Closed;
                }
                let last = self.stack[i].text.last().map(|c| c.text.as_bytes()).unwrap_or_default();
                let parser = self.attr_parser.clone().unwrap_or_else(AttrParser::new);
                match parser.feed(last) {
                    AttrResult::Done(..) => Continue::Closed,
                    AttrResult::Partial(p) => {
                        self.attr_parser = Some(p);
                        Continue::Yes
                    }
                    AttrResult::Failed => Continue::Yes,
                }
            }
            Kind::Reference(_) => {
                let start = self.pos;
                self.skip_blanks();
                if self.pos > start && !self.at_endline() {
                    Continue::Yes
                } else {
                    Continue::No
                }
            }
            Kind::Para(_) => {
                self.skip_blanks();
                if self.peek().is_none() || self.at_endline() {
                    Continue::Closed
                } else {
                    Continue::Yes
                }
            }
        }
    }

    fn is_table_row(&mut self) -> bool {
        self.peek() == Some(b'|') && {
            let rest = &self.s[self.pos..];
            let n = rest.iter().position(|b| *b == b'\n' || *b == b'\r').unwrap_or(rest.len());
            let text = self.text[self.pos..self.pos + n].to_string();
            parse_table_row(&Chunk { line: self.line, column: self.column, text }, false).is_some()
        }
    }

    /// Whether a new container would start here when only the first `open`
    /// containers stay open. Does not move or change anything.
    fn starts_container(&mut self, open: usize) -> bool {
        let Some(class) = self.stack[open - 1].kind.contains() else {
            return false;
        };
        let m = self.mark();
        let found = self.container_start(class).is_some();
        self.reset(m);
        found
    }

    fn start_container(&mut self) -> Result<bool> {
        let Some(class) = self.tip().contains() else {
            return Ok(false);
        };
        let Some((kind, column)) = self.container_start(class) else {
            return Ok(false);
        };
        match kind {
            Kind::Heading(level, _) => {
                loop {
                    let close = match self.tip() {
                        Kind::Section { level: l, .. } => *l >= level,
                        k => k.contains() != Some(Class::Normal),
                    };
                    if !close {
                        break;
                    }
                    self.close_current()?;
                }
                self.add_container(Kind::Section { level, id: String::new() }, column)?;
                self.add_container(kind, column)?;
            }
            Kind::ListItem { .. } => {
                if self.tip().contains() != Some(Class::ListItem) {
                    self.add_container(Kind::List, column)?;
                }
                self.add_container(kind, column)?;
            }
            _ => self.add_container(kind, column)?,
        }
        Ok(true)
    }

    /// Parses the opening of a container and returns it with its column.
    fn container_start(&mut self, class: Class) -> Option<(Kind, usize)> {
        let m = self.mark();
        self.skip_blanks();
        let column = self.column;
        let next = self.peek().filter(u8::is_ascii);
        let kind = match next {
            None => None,
            Some(b'>') => {
                self.advance();
                self.before_ws().then(|| {
                    self.skip_blanks();
                    Kind::BlockQuote
                })
            }
            Some(b'#') => {
                let level = self.skip_while(|b| b == b'#').len();
                self.before_ws().then(|| {
                    self.skip_blanks();
                    Kind::Heading(level, Inlines::default())
                })
            }
            Some(b':') => self.attempt(Self::div_start).or_else(|| self.attempt(Self::list_item_start)),
            Some(b'*' | b'-') => self.attempt(Self::thematic_break).or_else(|| self.attempt(Self::list_item_start)),
            Some(b'`') => {
                let ticks = self.skip_while(|b| b == b'`').len();
                self.skip_blanks();
                let lang = self.skip_while(|b| b != b'`' && !is_ws(b)).to_string();
                self.skip_blanks();
                (ticks >= 3 && self.at_endline()).then_some(Kind::CodeBlock { ticks, lang, indent: column })
            }
            Some(b'{') => Some(Kind::Attributes(column)),
            Some(b'[') => self.reference_or_footnote(column),
            Some(b'|') if class != Class::Caption => self.is_table_row().then(|| Kind::Table(Vec::new())),
            Some(b'^') if class == Class::Caption => {
                self.advance();
                let ok = matches!(self.peek(), Some(b' ' | b'\t'));
                ok.then(|| {
                    self.advance();
                    Kind::Caption(column)
                })
            }
            Some(_) => self.attempt(Self::list_item_start),
        };
        if kind.is_none() {
            self.reset(m);
        }
        kind.map(|k| (k, column))
    }

    fn div_start(&mut self) -> Option<Kind> {
        let colons = self.skip_while(|b| b == b':').len();
        self.skip_blanks();
        let label = self.skip_while(|b| !is_ws(b)).to_string();
        self.skip_blanks();
        (colons >= 3 && self.at_endline()).then_some(Kind::Div { colons, label })
    }

    fn thematic_break(&mut self) -> Option<Kind> {
        let mut n = 0;
        while matches!(self.peek(), Some(b'-' | b'*')) {
            self.advance();
            self.skip_blanks();
            n += 1;
        }
        (n >= 3 && self.at_endline()).then_some(Kind::ThematicBreak)
    }

    fn reference_or_footnote(&mut self, column: usize) -> Option<Kind> {
        self.advance();
        let note = self.eat(b'^');
        let label = self.skip_while(|b| b != b']' && b != b'\n').to_string();
        if label.is_empty() || !self.eat(b']') || !self.eat(b':') {
            return None;
        }
        self.skip_blanks();
        let label = normalize_label(&label);
        Some(if note { Kind::Footnote(column, label) } else { Kind::Reference(label) })
    }

    fn list_item_start(&mut self) -> Option<Kind> {
        let indent = self.column;
        let types = self.list_marker()?;
        self.skip_blanks();
        Some(Kind::ListItem { indent, types })
    }

    fn list_marker(&mut self) -> Option<Vec<ListType>> {
        match self.peek()? {
            c @ (b'-' | b'+' | b'*') => {
                self.advance();
                if !self.before_ws() {
                    return None;
                }
                let task = self.attempt(|p| {
                    p.skip_blanks();
                    let done = match p.s[p.pos..].get(..3)? {
                        b"[x]" | b"[X]" => true,
                        b"[ ]" => false,
                        _ => return None,
                    };
                    (0..3).for_each(|_| p.advance());
                    p.before_ws().then_some(done)
                });
                Some(vec![task.map_or(ListType::Bullet(c), ListType::Task)])
            }
            b':' => {
                self.advance();
                self.before_ws().then(|| vec![ListType::Definition])
            }
            _ => self.ordered_marker(),
        }
    }

    fn ordered_marker(&mut self) -> Option<Vec<ListType>> {
        let paren = self.eat(b'(');
        let marker = self.skip_while(is_marker_byte);
        let starts = marker_values(marker)?;
        let delim = match self.peek()? {
            b')' if paren => ListDelim::LeftRightParen,
            b')' => ListDelim::RightParen,
            b'.' if !paren => ListDelim::RightPeriod,
            _ => return None,
        };
        self.advance();
        self.before_ws().then(|| {
            starts.into_iter().map(|(style, start)| ListType::Ordered(OrderedAttr { style, delim, start })).collect()
        })
    }

    fn add_container(&mut self, kind: Kind, column: usize) -> Result<()> {
        let attr = if self.line == self.last_attribute_line + 1 { self.attributes.clone() } else { Attr::default() };
        if !matches!(kind, Kind::Attributes(_)) {
            self.attributes = Attr::default();
        }
        while self.stack.len() > 1 && self.tip().contains() != Some(kind.class()) {
            self.close_current()?;
        }
        let here = (self.line, column);
        self.stack.push(Container { kind, children: Vec::new(), text: Vec::new(), start: here, end: here, attr });
        Ok(())
    }

    /// Gives a section an identifier derived from its heading and registers it
    /// as an implicit link target.
    fn section_id(&mut self, c: &Container) -> Option<String> {
        let title = match c.children.first().map(|h| &h.kind) {
            Some(Kind::Heading(_, ils)) => ils.plain_text(),
            _ => return None,
        };
        let id = match c.attr.get("id") {
            Some(id) => id.to_string(),
            None => {
                let id = self.ids.unique_with(&to_identifier(&title), '-', usize::MAX);
                self.doc.auto_identifiers.insert(id.clone());
                id
            }
        };
        self.doc.auto_references.insert(normalize_label(&title), (format!("#{id}"), Attr::default()));
        Some(id)
    }

    fn reserve_section_id(&mut self, i: usize) {
        if !matches!(self.stack[i].kind, Kind::Section { .. }) {
            return;
        }
        let c = std::mem::take(&mut self.stack[i].children);
        let probe = Container { children: c, ..self.shallow(i) };
        self.section_id(&probe);
        self.stack[i].children = probe.children;
    }

    fn shallow(&self, i: usize) -> Container {
        let c = &self.stack[i];
        Container {
            kind: c.kind.clone(),
            children: Vec::new(),
            text: Vec::new(),
            start: c.start,
            end: c.end,
            attr: c.attr.clone(),
        }
    }

    fn close_current(&mut self) -> Result<()> {
        let Some(mut c) = self.stack.pop() else { return Ok(()) };
        if let Some(id) = c.attr.get("id") {
            self.ids.insert(id.to_string());
        }
        self.close(&mut c)?;
        c.end = (self.last_line, self.last_column);
        if let Some(parent) = self.stack.last_mut() {
            parent.children.push(c);
        }
        Ok(())
    }

    fn close(&mut self, c: &mut Container) -> Result<()> {
        let kind = match &c.kind {
            Kind::Section { level, .. } => {
                let level = *level;
                match self.section_id(c) {
                    Some(id) => Kind::Section { level, id },
                    None => return Ok(()),
                }
            }
            Kind::Table(_) => Kind::Table(self.table_rows(&c.text)?),
            Kind::Heading(level, _) => Kind::Heading(*level, parse_inlines(&c.text, self.sourcepos)),
            Kind::Para(_) => Kind::Para(parse_inlines(&c.text, self.sourcepos)),
            Kind::Attributes(_) => {
                self.attr_parser = None;
                let text: String = c.text.iter().map(|t| t.text.as_str()).collect();
                match parse_attributes(text.as_bytes()) {
                    Some((attr, n)) if text.as_bytes()[n..].iter().all(|b| is_ws(*b)) => {
                        self.attributes = std::mem::take(&mut self.attributes).combine(attr);
                        self.last_attribute_line = self.line - 1;
                        return Ok(());
                    }
                    _ => Kind::Para(parse_inlines(&c.text, self.sourcepos)),
                }
            }
            Kind::Reference(label) => {
                let dest = c.text.iter().flat_map(|t| t.text.chars()).filter(|ch| *ch > ' ').collect();
                self.doc.references.insert(label.clone(), (dest, c.attr.clone()));
                return Ok(());
            }
            Kind::Footnote(_, label) => {
                let label = label.clone();
                let blocks = self.finalize_all(std::mem::take(&mut c.children));
                self.doc.footnotes.insert(label, blocks);
                return Ok(());
            }
            _ => return Ok(()),
        };
        c.kind = kind;
        Ok(())
    }

    fn table_rows(&self, lines: &[Chunk]) -> Result<Vec<Vec<Cell>>> {
        let mut aligns: Vec<Align> = Vec::new();
        let mut rows: Vec<Vec<Cell>> = Vec::new();
        for l in lines {
            if l.text.trim_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']).is_empty() {
                continue;
            }
            match parse_table_row(l, self.sourcepos) {
                Some(TableLine::Separator(a)) => {
                    aligns = a;
                    if let Some(last) = rows.last_mut() {
                        last.truncate(aligns.len());
                        for (c, a) in last.iter_mut().zip(&aligns) {
                            c.head = true;
                            c.align = *a;
                        }
                    }
                }
                Some(TableLine::Cells(cells)) => rows.push(
                    cells
                        .into_iter()
                        .enumerate()
                        .map(|(i, content)| Cell {
                            head: false,
                            align: aligns.get(i).copied().unwrap_or(Align::Default),
                            content,
                        })
                        .collect(),
                ),
                None => return Err(Error::Parse("malformed djot table".into())),
            }
        }
        Ok(rows)
    }

    fn finalize_all(&self, children: Vec<Container>) -> Blocks {
        let mut out = Vec::new();
        for c in children {
            self.finalize(c, &mut out);
        }
        out
    }

    fn finalize(&self, c: Container, out: &mut Blocks) {
        let pos = self.sourcepos.then_some(Pos(c.start.0, c.start.1, c.end.0, c.end.1));
        let first = out.len();
        let node = |x| Node { pos, attr: Attr::default(), x };
        match c.kind {
            Kind::Doc | Kind::ListItem { .. } | Kind::Caption(_) => out.extend(self.finalize_all(c.children)),
            Kind::List => self.lists(c.children, out),
            Kind::Section { id, .. } => {
                let mut n = node(Block::Section(self.finalize_all(c.children)));
                n.attr = Attr(vec![("id".into(), id)]);
                out.push(n);
            }
            Kind::BlockQuote => out.push(node(Block::BlockQuote(self.finalize_all(c.children)))),
            Kind::Table(rows) => {
                let mut children = c.children;
                let caption = children.pop().map(|x| self.finalize_all(x.children));
                out.push(node(Block::Table(caption, rows)));
            }
            Kind::ThematicBreak => out.push(node(Block::ThematicBreak)),
            Kind::Heading(level, ils) => out.push(node(Block::Heading(level, ils))),
            Kind::CodeBlock { lang, .. } => {
                let text = c.text.iter().skip(1).map(|t| t.text.as_str()).collect();
                out.push(node(match lang.strip_prefix('=') {
                    Some(f) => Block::RawBlock(f.to_string(), text),
                    None => Block::CodeBlock(lang, text),
                }));
            }
            Kind::Div { label, .. } => {
                let mut n = node(Block::Div(self.finalize_all(c.children)));
                if !label.is_empty() {
                    n.attr = Attr(vec![("class".into(), label)]);
                }
                out.push(n);
            }
            Kind::Para(ils) => out.push(node(Block::Para(ils))),
            Kind::Attributes(_) | Kind::Reference(_) | Kind::Footnote(..) => {}
        }
        if !c.attr.0.is_empty() {
            for n in &mut out[first..] {
                n.attr = std::mem::take(&mut n.attr).combine(c.attr.clone());
            }
        }
    }

    /// Splits the items of a list container into lists of compatible items.
    fn lists(&self, items: Vec<Container>, out: &mut Blocks) {
        let mut groups: Vec<(Vec<ListType>, Vec<Container>)> = Vec::new();
        for item in items {
            let Kind::ListItem { types, .. } = &item.kind else { continue };
            if let Some((current, members)) = groups.last_mut() {
                let common: Vec<ListType> =
                    current.iter().filter(|t| types.iter().any(|u| t.matches(u))).cloned().collect();
                if !common.is_empty() {
                    *current = common;
                    members.push(item);
                    continue;
                }
            }
            groups.push((types.clone(), vec![item]));
        }
        for (types, items) in groups {
            let n = items.len();
            let tight = !items[..n - 1].iter().any(ends_with_blank) && !items.iter().any(has_separated_children);
            let pos = self.sourcepos.then(|| {
                let (a, b) = (items[0].start, items[n - 1].end);
                Pos(a.0, a.1, b.0, b.1)
            });
            let finalize = |items: Vec<Container>| -> Vec<Blocks> {
                items
                    .into_iter()
                    .map(|c| {
                        let mut v = Vec::new();
                        self.finalize(c, &mut v);
                        v
                    })
                    .collect()
            };
            let x = match &types[0] {
                ListType::Bullet(_) => Block::BulletList(tight, finalize(items)),
                ListType::Ordered(_) => Block::OrderedList(choose_ordered(&types), tight, finalize(items)),
                ListType::Definition => {
                    Block::DefinitionList(tight, finalize(items).into_iter().map(to_definition).collect())
                }
                ListType::Task(_) => {
                    let status: Vec<bool> = items
                        .iter()
                        .map(|c| matches!(&c.kind, Kind::ListItem { types, .. } if types[0] == ListType::Task(true)))
                        .collect();
                    Block::TaskList(tight, status.into_iter().zip(finalize(items)).collect())
                }
            };
            out.push(Node { pos, attr: Attr::default(), x });
        }
    }
}

fn to_definition(mut blocks: Blocks) -> (Inlines, Blocks) {
    if matches!(blocks.first(), Some(Node { x: Block::Para(_), .. })) {
        if let Block::Para(ils) = blocks.remove(0).x {
            return (ils, blocks);
        }
    }
    (Inlines::default(), blocks)
}

/// Roman numbering wins when it starts at one, otherwise letters win.
fn choose_ordered(types: &[ListType]) -> OrderedAttr {
    let attrs = || {
        types.iter().filter_map(|t| match t {
            ListType::Ordered(a) => Some(*a),
            _ => None,
        })
    };
    attrs()
        .find(|a| matches!(a.style, ListStyle::RomanUpper | ListStyle::RomanLower) && a.start == 1)
        .or_else(|| attrs().find(|a| matches!(a.style, ListStyle::LetterUpper | ListStyle::LetterLower)))
        .or_else(|| attrs().next())
        .unwrap_or(OrderedAttr { style: ListStyle::Decimal, delim: ListDelim::RightPeriod, start: 1 })
}

fn ends_with_blank(c: &Container) -> bool {
    c.children.last().is_some_and(|last| c.end.0 > last.end.0)
}

/// Blank lines before nested lists do not count, otherwise nested tight lists
/// would be impossible.
fn has_separated_children(c: &Container) -> bool {
    let definition = matches!(&c.kind, Kind::ListItem { types, .. } if types.contains(&ListType::Definition));
    let children = c.children.get(usize::from(definition)..).unwrap_or_default();
    children.windows(2).any(|w| !matches!(w[1].kind, Kind::List) && w[1].start.0 > w[0].end.0)
}

enum TableLine {
    Separator(Vec<Align>),
    Cells(Vec<Inlines>),
}

/// Parses a line starting with `|` as part of a table.
fn parse_table_row(l: &Chunk, sourcepos: bool) -> Option<TableLine> {
    let s = l.text.as_bytes();
    let skip = |i: &mut usize| {
        while matches!(s.get(*i), Some(b' ' | b'\t')) {
            *i += 1;
        }
    };
    let mut i = 0;
    skip(&mut i);
    if s.get(i) != Some(&b'|') {
        return None;
    }
    i += 1;
    let mut aligns = Vec::new();
    loop {
        let mut j = i;
        skip(&mut j);
        let left = s.get(j) == Some(&b':');
        j += usize::from(left);
        let dashes = s[j..].iter().take_while(|b| **b == b'-').count();
        j += dashes;
        let right = s.get(j) == Some(&b':');
        j += usize::from(right);
        skip(&mut j);
        if dashes == 0 || s.get(j) != Some(&b'|') {
            break;
        }
        i = j + 1;
        aligns.push(match (left, right) {
            (true, true) => Align::Center,
            (true, false) => Align::Left,
            (false, true) => Align::Right,
            (false, false) => Align::Default,
        });
    }
    if s[i..].iter().all(|b| is_ws(*b)) {
        return Some(TableLine::Separator(aligns));
    }
    parse_table_cells(l, sourcepos).map(TableLine::Cells)
}

/// Possible readings of an ordered list marker, the preferred one first.
fn marker_values(m: &str) -> Option<Vec<(ListStyle, i64)>> {
    let b = m.as_bytes();
    if b.first()?.is_ascii_digit() {
        return b.iter().all(u8::is_ascii_digit).then(|| {
            // Upstream reads into a machine integer, which wraps around.
            let n = b.iter().fold(0i64, |n, d| n.wrapping_mul(10).wrapping_add(i64::from(d - b'0')));
            vec![(ListStyle::Decimal, n)]
        });
    }
    let upper = b[0].is_ascii_uppercase();
    let (roman, letter) = if upper {
        (ListStyle::RomanUpper, ListStyle::LetterUpper)
    } else {
        (ListStyle::RomanLower, ListStyle::LetterLower)
    };
    if let Some(n) = roman_value(b, upper) {
        let mut v = vec![(roman, n)];
        if b.len() == 1 {
            v.push((letter, letter_value(b[0])));
        }
        return Some(v);
    }
    (b.len() == 1).then(|| vec![(letter, letter_value(b[0]))])
}

fn letter_value(b: u8) -> i64 {
    i64::from(b.to_ascii_lowercase() - b'a') + 1
}

fn roman_value(b: &[u8], upper: bool) -> Option<i64> {
    if !b.iter().all(|c| b"ivxlcdm".contains(&c.to_ascii_lowercase()) && c.is_ascii_uppercase() == upper) {
        return None;
    }
    let s = String::from_utf8_lossy(b).to_ascii_lowercase();
    let mut rest = s.as_str();
    let mut total = 0;
    const PARTS: [(&str, i64, bool); 13] = [
        ("m", 1000, true),
        ("cm", 900, false),
        ("d", 500, false),
        ("cd", 400, false),
        ("c", 100, true),
        ("xc", 90, false),
        ("l", 50, false),
        ("xl", 40, false),
        ("x", 10, true),
        ("ix", 9, false),
        ("v", 5, false),
        ("iv", 4, false),
        ("i", 1, true),
    ];
    for (p, v, many) in PARTS {
        while let Some(r) = rest.strip_prefix(p) {
            rest = r;
            total += v;
            if !many {
                break;
            }
        }
    }
    (rest.is_empty() && total > 0).then_some(total)
}

/// Identifier for a heading text.
fn to_identifier(s: &str) -> String {
    let is_sep = |c: char| c.is_whitespace() || "][~!@#$%^&*(){}`,.<>\\|=+/".contains(c);
    let id = s.split(is_sep).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    if id.is_empty() {
        "sec".into()
    } else {
        id
    }
}
