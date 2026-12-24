//! Replaces placeholder links once all definitions are known.

use super::inline::{NOTE, REF, SUBST};
use super::{normalize_name, Destination, Reader, Substitution};
use panoxide_core::ast::*;
use panoxide_core::{builder, util, Error};
use std::collections::HashMap;

/// Definitions in the form needed for replacing.
struct Resolver<'r, 'e> {
    r: &'r mut Reader<'e>,
    notes: HashMap<String, Vec<Block>>,
    /// Contents of `[#]` and `[*]` notes not referred to yet.
    numbered: std::vec::IntoIter<Vec<Block>>,
    symbols: std::vec::IntoIter<Vec<Block>>,
    anonymous: std::vec::IntoIter<Destination>,
    /// Where pandoc locates everything found out after parsing.
    position: String,
}

impl Reader<'_> {
    pub(super) fn resolve(&mut self, blocks: &mut [Block]) {
        let mut notes = HashMap::new();
        let (mut numbered, mut symbols) = (Vec::new(), Vec::new());
        for (label, text) in std::mem::take(&mut self.notes) {
            let lines: Vec<&str> = text.lines().collect();
            let content = self.blocks_after_marker(&lines);
            match label.as_str() {
                "#" => numbered.push(content),
                "*" => symbols.push(content),
                _ => drop(notes.insert(label, content)),
            }
        }
        let anonymous = std::mem::take(&mut self.anonymous_targets).into_iter();
        let position = self.position(self.source.len());
        let (numbered, symbols) = (numbered.into_iter(), symbols.into_iter());
        Resolver { r: self, notes, numbered, symbols, anonymous, position }.blocks(blocks);
    }
}

impl Resolver<'_, '_> {
    fn blocks(&mut self, blocks: &mut [Block]) {
        for b in blocks {
            self.block(b);
        }
    }

    fn block(&mut self, b: &mut Block) {
        match b {
            Block::Para(i) => {
                match self.block_substitution(i) {
                    Some(content) => {
                        *b = content;
                        if !matches!(b, Block::Para(_)) {
                            self.block(b);
                        }
                    }
                    None => {
                        let whole = self.is_substitution(i);
                        self.inlines(i);
                        if let [Inline::Span(_, content)] = i.as_mut_slice() {
                            if whole {
                                *i = std::mem::take(content);
                            }
                        }
                    }
                }
            }
            Block::Plain(i) | Block::Header(_, _, i) => self.inlines(i),
            Block::LineBlock(lines) => lines.iter_mut().for_each(|l| self.inlines(l)),
            Block::BlockQuote(x) | Block::Div(_, x) => self.blocks(x),
            Block::Figure(_, caption, x) => {
                self.caption(caption);
                self.blocks(x);
            }
            Block::OrderedList(_, items) | Block::BulletList(items) => items.iter_mut().for_each(|i| self.blocks(i)),
            Block::DefinitionList(items) => {
                for (term, defs) in items {
                    self.inlines(term);
                    defs.iter_mut().for_each(|d| self.blocks(d));
                }
            }
            Block::Table(_, caption, _, head, bodies, foot) => {
                self.caption(caption);
                self.rows(&mut head.1);
                for TableBody(_, _, h, b) in bodies {
                    self.rows(h);
                    self.rows(b);
                }
                self.rows(&mut foot.1);
            }
            Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
        }
    }

    fn caption(&mut self, caption: &mut Caption) {
        if let Some(short) = &mut caption.0 {
            self.inlines(short);
        }
        self.blocks(&mut caption.1);
    }

    fn rows(&mut self, rows: &mut [Row]) {
        for cell in rows.iter_mut().flat_map(|r| &mut r.1) {
            self.blocks(&mut cell.4);
        }
    }

    /// Whether a paragraph consists of a reference to text of several elements.
    fn is_substitution(&self, content: &[Inline]) -> bool {
        let [Inline::Link(_, _, target)] = content else { return false };
        let name = target.0.strip_prefix(SUBST).map(|shown| normalize_name(shown.trim_matches('|')));
        let found = name.and_then(|name| self.r.substitutions.get(&name));
        matches!(found, Some(Substitution::Inlines(x)) if x.len() != 1)
    }

    /// The block that a paragraph consisting of one reference stands for.
    fn block_substitution(&mut self, content: &[Inline]) -> Option<Block> {
        let [Inline::Link(_, _, target)] = content else { return None };
        let shown = target.0.strip_prefix(SUBST)?;
        let name = normalize_name(shown.trim_matches('|'));
        let Some(found) = self.r.substitutions.get(&name) else {
            self.not_found(&show(&name));
            return Some(Block::Para(builder::text(shown)));
        };
        match found {
            Substitution::Blocks(b) => match b.as_slice() {
                [only] => Some(only.clone()),
                _ => Some(Block::Div(Attr::empty(), b.clone())),
            },
            Substitution::Inlines(_) => None,
        }
    }

    fn inlines(&mut self, inlines: &mut [Inline]) {
        for i in inlines {
            match i {
                Inline::Emph(x)
                | Inline::Underline(x)
                | Inline::Strong(x)
                | Inline::Strikeout(x)
                | Inline::Superscript(x)
                | Inline::Subscript(x)
                | Inline::SmallCaps(x)
                | Inline::Quoted(_, x)
                | Inline::Cite(_, x)
                | Inline::Image(_, x, _)
                | Inline::Span(_, x) => self.inlines(x),
                Inline::Link(_, x, target) => {
                    if !target.0.starts_with(SUBST) {
                        self.inlines(x);
                    }
                    self.link(i);
                }
                _ => {}
            }
        }
    }

    fn link(&mut self, i: &mut Inline) {
        let mut seen: Vec<String> = Vec::new();
        while let Inline::Link(_, content, target) = i {
            if let Some(name) = target.0.strip_prefix(REF) {
                let name = name.to_string();
                if let Some((url, class)) = self.destination(&name) {
                    let mut attr = Attr::empty();
                    attr.1.extend(class);
                    *i = Inline::Link(attr, std::mem::take(content), Target(url, String::new()));
                }
                return;
            }
            if let Some(label) = target.0.strip_prefix(NOTE) {
                let note = match label {
                    "#" => self.numbered.next(),
                    "*" => self.symbols.next(),
                    _ => self.notes.get(label).cloned(),
                };
                match note {
                    Some(content) => *i = Inline::Note(content),
                    None => {
                        let label = label.to_string();
                        self.not_found(&label);
                    }
                }
                return;
            }
            let Some(shown) = target.0.strip_prefix(SUBST) else { return };
            let shown = shown.to_string();
            let name = normalize_name(shown.trim_matches('|'));
            let unresolved = |shown: &str| Inline::Span(Attr::empty(), builder::text(shown));
            let new = match self.r.substitutions.get(&name) {
                Some(Substitution::Inlines(x)) => match x.as_slice() {
                    [only] => only.clone(),
                    _ => Inline::Span(Attr::empty(), x.clone()),
                },
                Some(Substitution::Blocks(b)) => {
                    Inline::Span(Attr::empty(), util::blocks_to_inlines(b, &[Inline::LineBreak]))
                }
                None => {
                    self.not_found(&show(&name));
                    *i = unresolved(&shown);
                    return;
                }
            };
            seen.push(name);
            if let Inline::Link(_, _, next) = &new {
                if let Some(next) = next.0.strip_prefix(SUBST) {
                    if seen.contains(&normalize_name(next.trim_matches('|'))) {
                        let name = seen.pop().unwrap_or_default();
                        self.r.warnings.push(format!("Circular reference '{name}' at {}", self.position));
                        *i = unresolved(&shown);
                        return;
                    }
                }
            }
            *i = new;
        }
    }

    fn not_found(&mut self, name: &str) {
        self.r.warnings.push(format!("Reference not found for '{name}' at {}", self.position));
    }

    /// URL of a named or anonymous reference, and a class for citations.
    fn destination(&mut self, name: &str) -> Option<(String, Option<String>)> {
        let mut key = normalize_name(name);
        let mut seen = Vec::new();
        if name == "_" {
            match self.anonymous.next() {
                Some(Destination::Url(url)) => return Some((url, None)),
                Some(Destination::Alias(other)) => key = other,
                None => {
                    let line = self.r.source.matches('\n').count() + 2;
                    let name = match self.r.source_name() {
                        "" => String::new(),
                        name => format!(" {name:?}"),
                    };
                    let message = format!(
                        "Error at{name} (line {line}, column 1):\nunexpected end of input\nexpecting end of input\n\n^"
                    );
                    self.r.fail(Error::Parse(message));
                    return None;
                }
            }
        }
        loop {
            match self.r.targets.get(&key) {
                Some(Destination::Url(url)) => return Some((url.clone(), None)),
                Some(Destination::Alias(other)) => {
                    if seen.contains(other) {
                        self.r.warnings.push(format!("Circular reference '{other}' at {}", self.position));
                        return Some((String::new(), None));
                    }
                    let other = other.clone();
                    seen.push(std::mem::replace(&mut key, other));
                }
                None => break,
            }
        }
        let label = key.strip_prefix('[').and_then(|k| k.strip_suffix(']')).unwrap_or(&key);
        if let Some(label) = self.r.citation_keys.get(label) {
            return Some((format!("#{label}"), Some("citation".into())));
        }
        let shown = label.to_string();
        self.not_found(&shown);
        Some((String::new(), None))
    }
}

/// Text as a Haskell string literal.
fn show(s: &str) -> String {
    let mut out = String::from("\"");
    let mut after_number = false;
    for c in s.chars() {
        if after_number && c.is_ascii_digit() {
            out.push_str("\\&");
        }
        after_number = false;
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            _ => {
                out.push_str(&format!("\\{}", c as u32));
                after_number = true;
            }
        }
    }
    out.push('"');
    out
}
