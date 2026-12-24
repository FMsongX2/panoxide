//! Block structure, ported from commonmark 0.3.1, `Commonmark.Blocks`.
//! Copyright John MacFarlane (c) 2018. BSD-3-Clause, see
//! `licenses/commonmark-hs.txt`.
//!
//! The parser works line by line on a stack of open blocks: first the open
//! blocks are matched against the start of the line, then new blocks are
//! started, and finally the rest of the line is added to the innermost block.
//! Block starts live in `starts.rs`, rendering in `render.rs`.

use crate::attributes::{attributes, Attributes};
use crate::chars::normalize_label;
use crate::cursor::Cur;
use crate::link::{reference_definition, LinkInfo};
use crate::node::{Item, Kind, Node};
use crate::starts::html_end;
use crate::syntax::Syntax;
use crate::table::table_cells;
use crate::tokens::{Pos, Tok, Ty};
use panoxide_core::{Error, Result};
use std::collections::HashMap;

/// Rendering and serialization recurse into nested blocks, so their depth is limited.
const MAX_DEPTH: usize = 1500;

pub struct Blocks<'t, 'a> {
    pub syn: Syntax,
    /// Source names by `Pos::src`.
    pub names: &'t [String],
    pub cur: Cur<'t, 'a>,
    /// Open blocks, outermost (the document) first.
    pub stack: Vec<Node<'a>>,
    /// Number of matched blocks while it is undecided whether the current
    /// line is a lazy paragraph continuation. The blocks above are closed as
    /// soon as a new block starts.
    pub pending: Option<usize>,
    /// Start positions of the matched blocks on the current line.
    line_pos: Vec<Pos>,
    /// Attributes for the next block.
    next_attrs: Attributes,
    /// No thematic break starts before this token of the current line.
    pub no_break_before: usize,
    pub links: HashMap<String, LinkInfo>,
    pub footnotes: HashMap<String, Node<'a>>,
    /// Uses of each heading identifier.
    pub identifiers: HashMap<String, usize>,
}

enum Continue {
    No,
    Yes(Pos),
    /// The line belongs to the block and closes it.
    Closes(Pos),
}

impl<'t, 'a> Blocks<'t, 'a> {
    pub fn new(syn: Syntax, names: &'t [String], toks: &'t [Tok<'a>]) -> Self {
        Blocks {
            syn,
            names,
            cur: Cur::new(toks, 0),
            stack: vec![Node::new(Kind::Document)],
            pending: None,
            line_pos: Vec::new(),
            next_attrs: Vec::new(),
            no_break_before: 0,
            links: HashMap::new(),
            footnotes: HashMap::new(),
            identifiers: HashMap::new(),
        }
    }

    /// Parses all lines and returns the document node.
    pub fn run(&mut self) -> Result<Node<'a>> {
        while !self.cur.eof() {
            self.line()?;
        }
        self.close_to(1);
        Ok(self.stack.pop().unwrap_or_else(|| Node::new(Kind::Document)))
    }

    fn line(&mut self) -> Result<()> {
        self.no_break_before = 0;
        self.line_pos.clear();
        let mut matched = 0;
        let mut closed = false;
        while matched < self.stack.len() {
            match self.continue_block(matched)? {
                Continue::No => break,
                Continue::Yes(pos) => {
                    self.line_pos.push(pos);
                    matched += 1;
                }
                Continue::Closes(pos) => {
                    if self.syn.sourcepos {
                        self.stack[matched].start.push(pos);
                    }
                    closed = true;
                    break;
                }
            }
        }
        let blank = self.cur.at_blank_line();
        let maybe_lazy = !closed
            && matched < self.stack.len()
            && self.stack.last().is_some_and(|n| n.kind.is_paragraph());
        self.pending = Some(matched);
        if blank || !maybe_lazy {
            self.settle();
        }
        if !blank {
            if self.start_block() {
                while self.start_block() {
                    if self.stack.len() > MAX_DEPTH {
                        return Err(Error::not_implemented("blocks nested more than 1500 levels deep"));
                    }
                }
                self.start_paragraph();
            } else if self.pending.take().is_some() {
                // A lazy continuation line; every open block stays open.
                if self.syn.sourcepos {
                    let pos = self.cur.pos();
                    self.stack.iter_mut().for_each(|n| n.start.push(pos));
                }
            } else {
                self.start_paragraph();
            }
        }
        self.add_line(blank && !closed);
        Ok(())
    }

    /// Adds the rest of the line to the innermost block.
    fn add_line(&mut self, record_blank: bool) {
        let Some(tip) = self.stack.last_mut() else { return };
        if tip.kind.is_paragraph() {
            self.cur.skip_spaces();
        }
        let lines = tip.kind.contains_lines();
        if lines {
            tip.lines += 1;
        } else if record_blank {
            tip.blanks.push(self.cur.pos().line);
        }
        while let Some(tok) = self.cur.next_tok() {
            if lines {
                tip.toks.push(tok);
            }
            if tok.ty == Ty::LineEnd {
                break;
            }
        }
    }

    /// The innermost block that a new block would be added to.
    pub fn tip(&self) -> &Node<'a> {
        &self.stack[self.pending.unwrap_or(self.stack.len()) - 1]
    }

    /// Closes the blocks that did not match the current line.
    pub fn settle(&mut self) {
        let Some(matched) = self.pending.take() else { return };
        if self.syn.sourcepos {
            for (node, pos) in self.stack.iter_mut().zip(&self.line_pos) {
                node.start.push(*pos);
            }
        }
        self.close_to(matched);
    }

    fn close_to(&mut self, len: usize) {
        while self.stack.len() > len {
            self.close_tip();
        }
    }

    /// Opens a block, closing those that cannot contain it.
    pub fn add(&mut self, mut node: Node<'a>) {
        while !self.tip().kind.can_contain(&node.kind) {
            self.close_tip();
        }
        if !self.next_attrs.is_empty() {
            node.attrs = std::mem::take(&mut self.next_attrs);
        }
        self.stack.push(node);
    }

    /// A node starting at `pos`.
    pub fn node_at(&self, kind: Kind<'a>, pos: Pos) -> Node<'a> {
        let mut node = Node::new(kind);
        if self.syn.sourcepos {
            node.start.push(pos);
        }
        node
    }

    fn start_paragraph(&mut self) {
        let mut c = self.cur;
        c.skip_spaces();
        // Like upstream, this adds an empty paragraph after a block that ends
        // without a line ending, which happens in metadata values.
        if self.tip().kind.contains_lines() || c.at(Ty::LineEnd) {
            return;
        }
        self.cur = c;
        let node = self.node_at(Kind::Paragraph, c.pos());
        self.add(node);
    }

    /// Checks whether an open block continues on the current line.
    fn continue_block(&mut self, index: usize) -> Result<Continue> {
        let mut c = self.cur;
        let node = &self.stack[index];
        let pos = match &node.kind {
            Kind::Document | Kind::List { .. } | Kind::DefinitionList | Kind::DefinitionItem { .. } => c.pos(),
            Kind::Paragraph | Kind::Plain => {
                let mut ahead = c;
                ahead.skip_spaces();
                if ahead.at(Ty::LineEnd) {
                    return Ok(Continue::No);
                }
                ahead.pos()
            }
            Kind::BlockQuote | Kind::Alert(_) => {
                c.nonindent();
                let pos = c.pos();
                if c.sym('>').is_none() {
                    return Ok(Continue::No);
                }
                c.gobble_up_to(1);
                pos
            }
            Kind::ListItem(item) => {
                let pos = c.pos();
                // A marker followed by two blank lines is just an empty item.
                let empty = !node.blanks.is_empty() && node.children.is_empty();
                if (empty || c.gobble(item.indent).is_none()) && !c.at_blank_line() {
                    return Ok(Continue::No);
                }
                pos
            }
            Kind::Definition { indent } => {
                let pos = c.pos();
                if c.gobble(*indent).is_none() && !c.at_blank_line() {
                    return Ok(Continue::No);
                }
                pos
            }
            Kind::IndentedCode | Kind::Footnote { .. } => {
                if c.gobble(4).is_none() {
                    c.skip_spaces();
                    if !c.at(Ty::LineEnd) {
                        return Ok(Continue::No);
                    }
                }
                c.pos()
            }
            Kind::FencedCode { fence, .. } | Kind::RawFenced { fence, .. } | Kind::FencedDiv { fence, .. } => {
                let is_div = matches!(node.kind, Kind::FencedDiv { .. });
                let mut close = c;
                close.nonindent();
                let pos = close.pos();
                let len = close.count_sym(fence.ch);
                close.skip_spaces();
                let inner_open = |n: &Node| matches!(&n.kind, Kind::FencedDiv { fence, .. } if fence.len <= len);
                if len >= fence.len
                    && close.at_line_end()
                    && !(is_div && self.stack[index + 1..].iter().any(inner_open))
                {
                    self.cur = close;
                    return Ok(Continue::Closes(pos));
                }
                let pos = c.pos();
                c.gobble_up_to(fence.indent);
                pos
            }
            Kind::RawHtml(0) => return Ok(Continue::No),
            Kind::RawHtml(6 | 7) => {
                if c.at_blank_line() {
                    return Ok(Continue::No);
                }
                c.pos()
            }
            Kind::RawHtml(condition) => {
                let pos = c.pos();
                if html_end(*condition, &mut c.clone()) {
                    let node = &mut self.stack[index];
                    node.kind = Kind::RawHtml(0);
                    node.lines += 1;
                    while !c.at_line_end() {
                        node.toks.extend(c.next_tok());
                    }
                    node.toks.extend(c.peek());
                    self.cur = c;
                    return Ok(Continue::Closes(pos));
                }
                pos
            }
            Kind::Attributes(_) => {
                let indented = c.gobble_up_to(3) > 0;
                let pos = c.pos();
                let Some(attrs) = c.attempt(attributes) else {
                    // Upstream fails for good once anything was consumed.
                    return if indented { Err(self.attributes_error(c)) } else { Ok(Continue::No) };
                };
                c.skip_spaces();
                if !c.at_line_end() {
                    return Err(self.trailing_error(c));
                }
                if let Kind::Attributes(old) = &mut self.stack[index].kind {
                    old.extend(attrs);
                }
                pos
            }
            Kind::Table(table) => {
                c.nonindent();
                if c.at_blank_line() {
                    return Ok(Continue::No);
                }
                let pos = c.pos();
                let columns = table.aligns.len();
                // Limits the number of cells filled in for short rows.
                if table.rows.len() * columns - table.cells > 200_000 {
                    return Ok(Continue::No);
                }
                let Some(mut cells) = table_cells(&mut c) else { return Ok(Continue::No) };
                cells.truncate(columns);
                if let Kind::Table(table) = &mut self.stack[index].kind {
                    table.cells += cells.len();
                    table.rows.push(cells);
                }
                pos
            }
            Kind::Definitions | Kind::AtxHeading(_) | Kind::SetextHeading(_) | Kind::ThematicBreak => {
                return Ok(Continue::No)
            }
        };
        self.cur = c;
        Ok(Continue::Yes(pos))
    }

    /// Closes the innermost block and adds it to its parent.
    fn close_tip(&mut self) {
        let Some(mut node) = self.stack.pop() else { return };
        match &mut node.kind {
            Kind::Paragraph | Kind::Plain => {
                if let Some(rest) = self.extract_definitions(&node) {
                    self.add_child(Node::new(Kind::Definitions));
                    if rest < node.toks.len() {
                        node.toks.drain(..rest);
                        self.add_child(node);
                    }
                    return;
                }
            }
            Kind::IndentedCode => trim_blank_lines(&mut node),
            Kind::AtxHeading(_) | Kind::SetextHeading(_) if self.syn.attributes => {
                let (len, attrs) = final_attributes(&node.toks, true);
                node.toks.truncate(len);
                node.attrs.extend(attrs);
            }
            Kind::ListItem(_) => close_item(&mut node, self.cur.pos().line),
            Kind::List { .. } => close_list(&mut node, self.cur.pos().line),
            Kind::DefinitionItem { tight: true } => node.children.iter_mut().for_each(tighten),
            Kind::Footnote { label } => {
                let key = normalize_label(label);
                self.footnotes.entry(key).or_insert(node);
                return;
            }
            Kind::Attributes(attrs) => self.next_attrs.clone_from(attrs),
            _ => {}
        }
        if self.syn.auto_identifiers {
            if let Some((_, id)) = node.attrs.iter().find(|(k, _)| k == "id") {
                self.identifiers.insert(id.clone(), 0);
            }
        }
        self.add_child(node);
    }

    pub fn add_child(&mut self, node: Node<'a>) {
        if let Some(parent) = self.stack.last_mut() {
            parent.children.push(node);
        }
    }

    /// Records the link reference definitions at the start of a paragraph and
    /// returns the index of the first token after them, if there are any.
    pub fn extract_definitions(&mut self, node: &Node<'a>) -> Option<usize> {
        let mut c = Cur::new(&node.toks, 0);
        let mut end = None;
        while c.at_sym('[') {
            let Some((label, info)) = c.attempt(|c| reference_definition(c, self.syn.attributes)) else { break };
            self.links.entry(normalize_label(&label)).or_insert(info);
            end = Some(c.i);
        }
        end
    }

    fn attributes_error(&self, mut c: Cur) -> Error {
        if c.sym('{').is_some() {
            c.skip_white();
            loop {
                let start = c;
                let ok = match c.peek_ty() {
                    Some(Ty::Sym(ch @ ('#' | '.'))) => {
                        c.advance();
                        let start = c.i;
                        c.skip_while(|t| match t.ty {
                            Ty::Word | Ty::Sym('-' | '_') => true,
                            Ty::Sym(':' | '.') => ch == '#',
                            _ => false,
                        });
                        c.i > start
                    }
                    _ => {
                        crate::tag::attribute_name(&mut c).is_some() && c.sym('=').is_some() && {
                            let start = c.i;
                            if c.at_sym('"') {
                                // Without a closing quote the error is at the end.
                                if crate::tag::quoted_value(&mut c, '"').is_none() {
                                    break;
                                }
                            } else {
                                c.skip_while(|t| {
                                    !matches!(
                                        t.ty,
                                        Ty::Spaces
                                            | Ty::LineEnd
                                            | Ty::Sym('<' | '>' | '=' | '`' | '\'' | '"' | '}')
                                    )
                                });
                            }
                            c.i > start
                        }
                    }
                };
                if !ok {
                    let first = start.i > 0 && start.toks[start.i - 1].is_sym('{');
                    c = if first { c } else { start };
                    break;
                }
                if c.white().is_none() || c.at_sym('}') {
                    break;
                }
            }
        }
        let what = c.peek().map_or("end of input", |t| t.text);
        self.parse_error(c.pos(), &format!("unexpected {what}"))
    }

    fn trailing_error(&self, c: Cur) -> Error {
        // Directly after attributes, `{` starts more of them.
        let after_space = c.i > 0 && c.toks[c.i - 1].ty == Ty::Spaces;
        let Some(t) = c.peek().filter(|t| after_space || !t.is_sym('{')) else { return self.attributes_error(c) };
        let ty = match t.ty {
            Ty::Sym(ch) => format!("Symbol {ch:?}"),
            Ty::Word => "WordChars".into(),
            other => format!("{other:?}"),
        };
        let tok = format!(
            "Tok {{tokType = {ty}, tokPos = {}, tokContents = {:?}}}",
            self.show_pos(t.pos),
            t.text
        );
        self.parse_error(t.pos, &format!("unexpected {tok}\nexpecting end of input"))
    }

    fn show_pos(&self, pos: Pos) -> String {
        let name = match self.names.get(pos.src as usize) {
            Some(name) if !name.is_empty() => format!("{name:?} "),
            _ => String::new(),
        };
        format!("{name}(line {}, column {})", pos.line, pos.col)
    }

    /// An error with pandoc's layout: position, message, source line, marker.
    fn parse_error(&self, pos: Pos, message: &str) -> Error {
        let line: String = self
            .cur
            .toks
            .iter()
            .filter(|t| t.pos.src == pos.src && t.pos.line == pos.line && t.ty != Ty::LineEnd)
            .map(|t| t.text)
            .collect();
        let marker = " ".repeat(pos.col as usize - 1);
        Error::Parse(format!("Error at {}:\n{message}\n{line}\n{marker}^", self.show_pos(pos)))
    }
}

fn trim_blank_lines(node: &mut Node) {
    let Some(last) = node.toks.iter().rposition(|t| !t.is_white()) else { return };
    let line_end = node.toks[last..].iter().position(|t| t.ty == Ty::LineEnd);
    let keep = line_end.map_or(node.toks.len(), |n| last + n + 1);
    let dropped = node.toks[keep..].iter().filter(|t| t.ty == Ty::LineEnd).count();
    node.toks.truncate(keep);
    node.start.truncate(node.start.len().saturating_sub(dropped));
}

/// Splits attributes off the end of a heading or info string. Returns the
/// length of the rest and the attributes.
pub fn final_attributes(toks: &[Tok], require_space: bool) -> (usize, Attributes) {
    // `}` must be the last token except for white space.
    let last = toks.iter().rposition(|t| !t.is_white());
    if last.is_some_and(|i| toks[i].is_sym('}')) {
        for i in 0..toks.len() {
            if !(toks[i].is_white() || toks[i].is_sym('{') && !require_space) {
                continue;
            }
            let mut c = Cur::new(toks, i);
            c.skip_white();
            if let Some(attrs) = attributes(&mut c) {
                c.skip_white();
                if c.eof() {
                    return (i, attrs);
                }
            }
        }
    }
    (toks.len(), Vec::new())
}

/// Turns the paragraphs directly in `node` into plain text.
fn tighten(node: &mut Node) {
    for child in &mut node.children {
        if matches!(child.kind, Kind::Paragraph) {
            child.kind = Kind::Plain;
        }
    }
}

fn close_item(node: &mut Node, line: u32) {
    let Kind::ListItem(item) = &mut node.kind else { return };
    let is_task = item.task.is_some();
    let mut blanks = node.blanks.clone();
    for child in &node.children {
        if matches!(child.kind, Kind::List { task, .. } if is_task || !task) {
            blanks.extend(&child.blanks);
        }
    }
    blanks.sort_unstable();
    item.blanks_at_end = blanks.last().is_some_and(|l| *l as i64 >= line as i64 - 1);
    // Whether anything is left once the run of consecutive lines at the end
    // is reduced to its first line.
    let mut left = blanks.len();
    while left > 1 && blanks[left - 1] == blanks[left - 2] + 1 {
        left -= 1;
    }
    item.blanks_inside = left > 1 || (left == 1 && !item.blanks_at_end);
}

fn close_list(node: &mut Node, line: u32) {
    let item = |n: &Node| match n.kind {
        Kind::ListItem(Item { blanks_inside, blanks_at_end, .. }) => (blanks_inside, blanks_at_end),
        _ => (false, false),
    };
    let is_loose = {
        let (last, rest) = match node.children.split_last() {
            Some((last, rest)) => (item(last), rest),
            None => ((false, false), &[][..]),
        };
        if last.1 && node.blanks.last() != Some(&line.wrapping_sub(1)) {
            node.blanks.push(line.wrapping_sub(1));
        }
        last.0 || rest.iter().any(|n| item(n).0 || item(n).1)
    };
    if let Kind::List { tight, .. } = &mut node.kind {
        *tight = !is_loose;
    }
    if !is_loose {
        node.children.iter_mut().for_each(tighten);
    }
}
