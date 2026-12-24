//! Block starts, ported from commonmark 0.3.1, `Commonmark.Blocks`, and from
//! the block extensions of commonmark-extensions 0.2.7.3. Copyright John
//! MacFarlane (c) 2018. BSD-3-Clause, see `licenses/commonmark-hs.txt`.

use crate::attributes::{attributes, raw_attribute};
use crate::blocks::{final_attributes, Blocks};
use crate::cursor::Cur;
use crate::entity::{un_entity, Piece};
use crate::link::{bracketed_text, escaped_symbol};
use crate::list_marker::{bullet, fancy_ordered, marker_spaces, ordered};
use crate::node::{Fence, Item, Kind, Marker, Node, Table};
use crate::table;
use crate::tag::{closing_tag, open_tag};
use crate::tokens::{tokenize, untokenize, Pos, Tok, Ty};
use panoxide_core::ast::ListNumberStyle;

const ALERTS: [(&str, &str); 5] =
    [("NOTE", "Note"), ("TIP", "Tip"), ("IMPORTANT", "Important"), ("WARNING", "Warning"), ("CAUTION", "Caution")];

/// Tags that start an HTML block of kind 6.
const BLOCK_TAGS: [&str; 62] = [
    "address",
    "article",
    "aside",
    "base",
    "basefont",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
];

impl<'t, 'a> Blocks<'t, 'a> {
    /// Tries to start a block at the cursor; on success the block is open and
    /// the cursor is after its marker.
    pub fn start_block(&mut self) -> bool {
        let in_paragraph = self.tip().kind.is_paragraph();
        if self.tip().kind.contains_lines() && !in_paragraph {
            return false;
        }
        let mut c = self.cur;
        c.nonindent();
        let Some(ty) = c.peek_ty() else { return false };
        let syn = self.syn;
        // Where several blocks can start with the same token, extensions come
        // first, except for tables.
        match ty {
            Ty::LineEnd => false,
            Ty::Spaces => !in_paragraph && self.pending.is_none() && self.indented_code(),
            Ty::Sym('>') => syn.alerts && self.alert(c) || self.block_quote(c),
            Ty::Sym('#') => self.atx_heading(c),
            Ty::Sym('<') => self.raw_html(c),
            Ty::Sym('{') => syn.attributes && !in_paragraph && self.attributes(c),
            Ty::Sym('[') => syn.footnotes && self.footnote(c),
            Ty::Sym('`' | '~' | ':') => {
                syn.definition_lists && self.definition(c)
                    || syn.fenced_divs && self.fenced_div(c)
                    || syn.raw_attribute && self.raw_fenced(c)
                    || self.fenced_code(c)
                    || syn.pipe_tables && in_paragraph && self.table(c)
            }
            Ty::Sym('-' | '*' | '+' | '_' | '=') => {
                syn.task_lists && self.task_item(c)
                    || syn.fancy_lists && self.list_item(c)
                    || in_paragraph && self.setext_heading(c)
                    || self.thematic_break(c)
                    || !syn.fancy_lists && self.list_item(c)
                    || syn.pipe_tables && in_paragraph && self.table(c)
            }
            Ty::Word => self.list_item(c),
            Ty::Sym('(') => syn.fancy_lists && self.list_item(c),
            Ty::Sym('|') => syn.pipe_tables && in_paragraph && self.table(c),
            _ => false,
        }
    }

    /// Opens a block that starts at `pos`; the cursor moves to `c`.
    fn open(&mut self, c: Cur<'t, 'a>, pos: Pos, kind: Kind<'a>) -> bool {
        self.settle();
        self.cur = c;
        let node = self.node_at(kind, pos);
        self.add(node);
        true
    }

    fn indented_code(&mut self) -> bool {
        let mut c = self.cur;
        if c.gobble(4).is_none() || c.at_blank_line() {
            return false;
        }
        self.open(c, c.pos(), Kind::IndentedCode)
    }

    fn block_quote(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let pos = c.pos();
        c.advance();
        c.gobble_up_to(1);
        self.open(c, pos, Kind::BlockQuote)
    }

    fn alert(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let pos = c.pos();
        c.advance();
        c.gobble_up_to(1);
        if c.sym('[').is_none() || c.sym('!').is_none() {
            return false;
        }
        let Some(name) = c.next_tok().and_then(|t| ALERTS.iter().find(|(key, _)| t.text.eq_ignore_ascii_case(key)))
        else {
            return false;
        };
        if c.sym(']').is_none() {
            return false;
        }
        c.skip_spaces();
        c.at_line_end() && self.open(c, pos, Kind::Alert(name.1))
    }

    fn atx_heading(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let pos = c.pos();
        let level = c.count_sym('#');
        if level > 6 || !(c.at_line_end() || c.at(Ty::Spaces)) {
            return false;
        }
        c.skip_spaces();
        let start = c.i;
        c.skip_while(|t| t.ty != Ty::LineEnd);
        let content = strip_closing_hashes(&c.toks[start..c.i]).to_vec();
        self.settle();
        self.cur = c;
        let mut node = self.node_at(Kind::AtxHeading(level as i64), pos);
        node.toks = content;
        node.lines = 1;
        self.add(node);
        true
    }

    fn setext_heading(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let pos = c.pos();
        let level = match c.peek_ty() {
            Some(Ty::Sym('=')) => 1,
            Some(Ty::Sym('-')) => 2,
            _ => return false,
        };
        c.count_sym(if level == 1 { '=' } else { '-' });
        c.skip_spaces();
        if !c.at_line_end() {
            return false;
        }
        let Some(mut node) = self.stack.pop() else { return false };
        // Definitions at the start of the paragraph are not part of the heading.
        if let Some(rest) = self.extract_definitions(&node) {
            if rest >= node.toks.len() {
                // Harmless: closing the paragraph finds the same definitions again.
                self.stack.push(node);
                return false;
            }
            self.add_child(Node::new(Kind::Definitions));
            node.toks.drain(..rest);
        }
        node.kind = Kind::SetextHeading(level);
        if self.syn.sourcepos {
            // Upstream puts the underline first.
            node.start.insert(0, pos);
        }
        self.cur = c;
        self.add(node);
        true
    }

    fn thematic_break(&mut self, mut c: Cur<'t, 'a>) -> bool {
        if self.cur.i < self.no_break_before {
            return false;
        }
        let pos = c.pos();
        let Some(Ty::Sym(ch @ ('-' | '_' | '*'))) = c.peek_ty() else { return false };
        let mut count = 0;
        while c.eat(Ty::Sym(ch)) {
            count += 1;
            c.skip_spaces();
        }
        if count >= 3 && c.at(Ty::LineEnd) {
            return self.open(c, pos, Kind::ThematicBreak);
        }
        if count >= 3 {
            self.no_break_before = c.i;
        }
        false
    }

    fn list_item(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let before = self.cur.pos().col;
        let pos = c.pos();
        let parent = match self.tip().kind {
            Kind::List { marker, task: false, .. } => Some(marker),
            _ => None,
        };
        let marker = match bullet(&mut c) {
            Some(m) => m,
            None if self.syn.fancy_lists => match fancy_ordered(&mut c, parent) {
                Some(m) => m,
                None => return false,
            },
            None => match ordered(&mut c) {
                Some(m) => m,
                None => return false,
            },
        };
        let after = c.pos().col;
        let Some(spaces) = marker_spaces(&mut c) else { return false };
        if !self.may_interrupt(marker, &c) {
            return false;
        }
        let item =
            Item { marker, task: None, indent: after - before + spaces, blanks_inside: false, blanks_at_end: false };
        self.add_item(c, pos, item, parent.is_some_and(|p| same_list(p, marker)));
        true
    }

    /// Whether a list item with this marker can start here: a paragraph is
    /// only interrupted by bullets and by `1`, and not by empty items.
    fn may_interrupt(&self, marker: Marker, c: &Cur) -> bool {
        !self.tip().kind.is_paragraph()
            || matches!(marker, Marker::Bullet(_) | Marker::Ordered(1, ListNumberStyle::Decimal, _))
                && !c.at_blank_line()
    }

    fn add_item(&mut self, c: Cur<'t, 'a>, pos: Pos, item: Item, in_list: bool) {
        self.settle();
        self.cur = c;
        if !in_list {
            let list = Kind::List { marker: item.marker, task: item.task.is_some(), tight: true };
            let node = self.node_at(list, pos);
            self.add(node);
        }
        let node = self.node_at(Kind::ListItem(item), pos);
        self.add(node);
    }

    fn task_item(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let before = self.cur.pos().col;
        let pos = c.pos();
        let Some(marker) = bullet(&mut c) else { return false };
        let after = c.pos().col;
        if !c.at(Ty::Spaces) {
            return false;
        }
        let Some(spaces) = marker_spaces(&mut c) else { return false };
        c.gobble_up_to(3);
        if c.sym('[').is_none() {
            return false;
        }
        let checked = match c.next_tok() {
            Some(t) if t.ty == Ty::Spaces => false,
            Some(t) if t.text == "x" || t.text == "X" => true,
            _ => return false,
        };
        if c.sym(']').is_none() || !c.peek().is_some_and(|t| t.is_white()) || !self.may_interrupt(marker, &c) {
            return false;
        }
        let in_list = matches!(self.tip().kind, Kind::List { marker: m, task: true, .. } if m == marker);
        let item = Item {
            marker,
            task: Some(checked),
            indent: after - before + spaces,
            blanks_inside: false,
            blanks_at_end: false,
        };
        let blank = c.at_blank_line();
        if blank {
            // Skips the rest of an empty item before a blank line.
            let mut next = c;
            next.skip_spaces();
            next.advance();
            if next.at_blank_line() {
                c = next;
            }
        }
        self.add_item(c, pos, item, in_list);
        if !blank {
            let mut node = self.node_at(Kind::Paragraph, c.pos());
            node.lines = 1;
            while !self.cur.at_line_end() {
                node.toks.extend(self.cur.next_tok());
            }
            self.add(node);
        }
        true
    }

    /// Opening fence of at least three `chars`.
    fn fence(&self, c: &mut Cur<'t, 'a>, chars: &[char]) -> Option<Fence> {
        let indent = c.pos().col - self.cur.pos().col;
        let Some(Ty::Sym(ch)) = c.peek_ty() else { return None };
        let len = c.count_sym(ch);
        (chars.contains(&ch) && len >= 3).then_some(Fence { ch, len, indent })
    }

    fn fenced_code(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let pos = c.pos();
        let Some(fence) = self.fence(&mut c, &['`', '~']) else { return false };
        c.skip_spaces();
        let mut info: Vec<Piece> = Vec::new();
        while let Some(t) = c.peek() {
            match t.ty {
                Ty::LineEnd => break,
                Ty::Sym('\\') => info.extend(escaped_symbol(&mut c).map(Piece::from)),
                Ty::Sym('`') if fence.ch == '`' => return false,
                _ => {
                    info.push(t.into());
                    c.advance();
                }
            }
        }
        let info = un_entity(&info);
        let info = info.trim_matches(panoxide_core::chars::is_space);
        let (info, attrs) = if self.syn.attributes && info.ends_with('}') {
            let mut toks = Vec::new();
            tokenize(0, 1, info, &mut toks);
            let (len, attrs) = final_attributes(&toks, false);
            (untokenize(&toks[..len]), attrs)
        } else {
            (info.to_string(), Vec::new())
        };
        self.open(c, pos, Kind::FencedCode { fence, info, attrs })
    }

    fn raw_fenced(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let pos = c.pos();
        let Some(fence) = self.fence(&mut c, &['`', '~']) else { return false };
        c.skip_spaces();
        let Some(format) = raw_attribute(&mut c) else { return false };
        c.skip_spaces();
        c.at_line_end() && self.open(c, pos, Kind::RawFenced { fence, format })
    }

    fn fenced_div(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let pos = c.pos();
        let Some(fence) = self.fence(&mut c, &[':']) else { return false };
        c.skip_spaces();
        let attrs = match c.attempt(attributes) {
            Some(attrs) => attrs,
            None => {
                let start = c.i;
                c.skip_while(|t| matches!(t.ty, Ty::Word | Ty::Sym(_)));
                if c.i == start {
                    return false;
                }
                vec![("class".into(), untokenize(&c.toks[start..c.i]))]
            }
        };
        c.skip_spaces();
        c.at_line_end() && self.open(c, pos, Kind::FencedDiv { fence, attrs })
    }

    fn raw_html(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let start = self.cur;
        c.advance();
        let Some(condition) = html_start(&mut c) else { return false };
        if condition == 7 && self.tip().kind.is_paragraph() {
            return false;
        }
        // The end condition can be met on the same line.
        let ended = condition < 6 && html_end(condition, &mut c.clone());
        self.settle();
        let mut node = self.node_at(Kind::RawHtml(if ended { 0 } else { condition }), start.pos());
        node.lines = 1;
        self.cur = start;
        while !self.cur.at_line_end() {
            node.toks.extend(self.cur.next_tok());
        }
        self.add(node);
        true
    }

    fn attributes(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let pos = c.pos();
        let Some(attrs) = attributes(&mut c) else { return false };
        c.skip_spaces();
        c.at_line_end() && self.open(c, pos, Kind::Attributes(attrs))
    }

    fn footnote(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let pos = c.pos();
        let Some(label) = footnote_label(&mut c) else { return false };
        c.sym(':').is_some() && self.open(c, pos, Kind::Footnote { label })
    }

    fn definition(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let before = self.cur.pos().col;
        let pos = c.pos();
        if c.sym(':').is_none() && c.sym('~').is_none() {
            return false;
        }
        if marker_spaces(&mut c).is_none() {
            return false;
        }
        let indent = c.pos().col - before;
        if !matches!(self.tip().kind, Kind::DefinitionItem { .. }) {
            // The preceding paragraph becomes the term. It is still open if
            // there was no blank line in between.
            if let Some(matched) = self.pending {
                // Closed blocks come between the two, except for footnotes.
                let after_term = matches!(self.stack[matched].kind, Kind::Footnote { .. })
                    && self.tip().children.last().is_some_and(|n| n.kind.is_paragraph());
                if !after_term {
                    return false;
                }
                self.settle();
            }
            let Some(tip) = self.stack.last_mut() else { return false };
            let tight = tip.kind.is_paragraph();
            let term = if tight {
                self.stack.pop()
            } else if tip.children.last().is_some_and(|n| n.kind.is_paragraph()) {
                tip.children.pop()
            } else {
                None
            };
            let Some(mut term) = term else { return false };
            term.kind = Kind::DefinitionItem { tight };
            term.attrs.clear();
            self.cur = c;
            let Some(tip) = self.stack.last_mut() else { return false };
            if matches!(tip.children.last(), Some(n) if matches!(n.kind, Kind::DefinitionList)) {
                let list = tip.children.pop();
                self.stack.extend(list);
            }
            if !matches!(self.tip().kind, Kind::DefinitionList) {
                let mut list = Node::new(Kind::DefinitionList);
                list.start.clone_from(&term.start);
                self.add(list);
            }
            self.add(term);
        }
        self.open(c, pos, Kind::Definition { indent })
    }

    fn table(&mut self, mut c: Cur<'t, 'a>) -> bool {
        let pos = c.pos();
        let Some(aligns) = table::dividers(&mut c) else { return false };
        c.skip_spaces();
        let tip = self.tip();
        if tip.lines != 1 {
            return false;
        }
        let Some(header) = table::table_cells(&mut Cur::new(&tip.toks, 0)) else { return false };
        if header.len() != aligns.len() {
            return false;
        }
        let Some(paragraph) = self.stack.pop() else { return false };
        self.cur = c;
        let table = Table { aligns, header, rows: Vec::new(), cells: 0 };
        let mut node = Node::new(Kind::Table(Box::new(table)));
        node.attrs = paragraph.attrs;
        node.start = paragraph.start;
        if self.syn.sourcepos {
            node.start.insert(0, pos);
        }
        self.add(node);
        true
    }
}

/// Whether an item with marker `b` continues the list with marker `a`.
fn same_list(a: Marker, b: Marker) -> bool {
    use ListNumberStyle::*;
    match (a, b) {
        (Marker::Bullet(x), Marker::Bullet(y)) => x == y,
        (Marker::Ordered(_, s1, d1), Marker::Ordered(n, s2, d2)) => {
            d1 == d2
                && match (s1, s2) {
                    // Single letters can be read as either style.
                    (LowerAlpha, LowerRoman)
                    | (UpperAlpha, UpperRoman)
                    | (LowerRoman, LowerAlpha)
                    | (UpperRoman, UpperAlpha) => matches!(n, 1 | 5 | 10 | 50 | 100 | 500 | 1000),
                    _ => s1 == s2,
                }
        }
        _ => false,
    }
}

/// `[^label]`; the label contains something other than spaces and no line ending.
pub fn footnote_label(c: &mut Cur) -> Option<String> {
    let text = untokenize(bracketed_text(c, true)?);
    let label = text.strip_prefix('^')?;
    let ok = label.contains(|ch| ch != ' ' && ch != '\t') && !label.contains(['\n', '\r']);
    ok.then(|| label.to_string())
}

/// Removes a closing sequence of `#` with the space before it.
fn strip_closing_hashes<'s, 'a>(toks: &'s [Tok<'a>]) -> &'s [Tok<'a>] {
    let mut end = toks.len();
    let mut hashes = false;
    while end > 0 {
        let t = toks[end - 1];
        if t.is_sym('#') {
            if end >= 2 && toks[end - 2].is_sym('\\') {
                return toks;
            }
            hashes = true;
        } else if t.ty != Ty::Spaces {
            return if hashes { toks } else { &toks[..end] };
        } else if hashes {
            return &toks[..end - 1];
        }
        end -= 1;
    }
    &toks[..0]
}

/// Parses the start condition of an HTML block after `<` and returns its number.
fn html_start(c: &mut Cur) -> Option<u8> {
    let is_in = |list: &[&str], w: &str| list.iter().any(|t| t.eq_ignore_ascii_case(w));
    if c.attempt(|c| {
        c.word(|w| is_in(&["script", "pre", "style", "textarea"], w))?;
        (c.at(Ty::LineEnd) || c.eat(Ty::Spaces) || c.eat(Ty::Sym('>'))).then_some(())
    })
    .is_some()
    {
        return Some(1);
    }
    if c.at_sym('?') {
        c.advance();
        return Some(3);
    }
    if c.at_sym('!') {
        c.advance();
        if c.sym('-').is_some() {
            return c.sym('-').map(|_| 2);
        }
        if c.sym('[').is_some() {
            c.word(|w| w == "CDATA")?;
            return c.sym('[').map(|_| 5);
        }
        return c.word(|w| w.starts_with(|ch: char| ch.is_ascii_alphabetic())).map(|_| 4);
    }
    if c.attempt(|c| {
        c.sym('/');
        c.word(|w| is_in(&BLOCK_TAGS, w))?;
        if c.at(Ty::LineEnd) || c.eat(Ty::Spaces) || c.eat(Ty::Sym('>')) {
            return Some(());
        }
        c.sym('/')?;
        c.sym('>')
    })
    .is_some()
    {
        return Some(6);
    }
    let start = c.i;
    if c.attempt(open_tag).is_none() {
        closing_tag(c)?;
    }
    if c.toks[start..c.i].iter().any(|t| t.ty == Ty::LineEnd) {
        return None;
    }
    c.skip_spaces();
    c.at(Ty::LineEnd).then_some(7)
}

/// Whether the rest of the line meets the end condition `condition` (1 to 5).
pub fn html_end(condition: u8, c: &mut Cur) -> bool {
    while !c.at_line_end() {
        let sym = |n: usize, ch: char| c.toks.get(c.i + n).is_some_and(|t| t.is_sym(ch));
        let found = match condition {
            1 => {
                sym(0, '<')
                    && sym(1, '/')
                    && sym(3, '>')
                    && ["script", "pre", "style", "textarea"]
                        .iter()
                        .any(|t| c.toks[c.i + 2].text.eq_ignore_ascii_case(t))
            }
            2 => sym(0, '-') && sym(1, '-') && sym(2, '>'),
            3 => sym(0, '?') && sym(1, '>'),
            4 => sym(0, '>'),
            _ => sym(0, ']') && sym(1, ']') && sym(2, '>'),
        };
        if found {
            return true;
        }
        c.advance();
    }
    false
}
