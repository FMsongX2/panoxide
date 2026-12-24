//! Lists: grouping of items and definition lists.

use crate::convert::attr;
use crate::inlines::is_blank;
use crate::numbering::ItemLevel;
use panoxide_core::ast::*;
use std::cmp::Ordering;

/// Pandoc's internal representation of a list item.
pub fn marks(item: &ItemLevel, number: i64) -> Attr {
    let (depth, number) = (item.depth.to_string(), number.to_string());
    let pairs = [
        ("level", depth.as_str()),
        ("num-id", &item.definition),
        ("format", &item.level.format),
        ("text", &item.level.text),
        ("start", &number),
    ];
    attr(&["list-item"], pairs.to_vec())
}

/// A list item before grouping.
pub struct Item {
    level: ItemLevel,
    number: i64,
    /// Items with the same key belong to the same list.
    key: String,
    blocks: Vec<Block>,
}

/// List key of task list items, which each have their own definition.
const TASKS: &str = "task list";

impl Item {
    pub fn new(level: ItemLevel, number: i64, mut blocks: Vec<Block>) -> Self {
        let is_task = matches!(level.level.text.as_str(), "\u{2610}" | "\u{2612}");
        if is_task && level.level.is_bullet() {
            if let [Block::Para(v) | Block::Plain(v)] = &mut blocks[..] {
                v.splice(..0, [Inline::Str(level.level.text.clone()), Inline::Space]);
            }
        }
        let key = if is_task { TASKS.to_string() } else { level.definition.clone() };
        Item { level, number, key, blocks }
    }

    /// Adds the blocks of a paragraph that belongs to the item.
    pub fn append(&mut self, mut blocks: Vec<Block>) {
        // A task without text has no check box if there is more in the item.
        if let ([Block::Para(v) | Block::Plain(v)], false) = (&mut self.blocks[..], blocks.is_empty()) {
            let is_box = |s: &str| self.key == TASKS && s == self.level.level.text;
            if matches!(&v[..], [Inline::Str(s), Inline::Space, rest @ ..] if is_box(s) && is_blank(rest)) {
                v.drain(..2);
            }
        }
        self.blocks.append(&mut blocks);
    }

    /// Whether a list begun by `self` goes on with `next` on the same level.
    fn continues(&self, next: &Item) -> bool {
        next.key == self.key || self.key == TASKS && next.is_unmarked()
    }

    /// Without a visible marker, an item is more text of the one before.
    fn is_unmarked(&self) -> bool {
        self.level.level.text.trim().is_empty()
    }
}

/// Groups consecutive items into nested lists.
pub fn lists(items: Vec<Item>) -> Vec<Block> {
    let mut out = Vec::new();
    let mut it = items.into_iter().peekable();
    while let Some(mut first) = it.next() {
        let depth = first.level.depth;
        let mut entries = vec![std::mem::take(&mut first.blocks)];
        let mut nested = Vec::new();
        while let Some(next) = it.next_if(|n| match n.level.depth.cmp(&depth) {
            Ordering::Greater => true,
            Ordering::Equal => first.continues(n),
            Ordering::Less => false,
        }) {
            if next.level.depth > depth {
                nested.push(next);
                continue;
            }
            if let Some(last) = entries.last_mut() {
                last.extend(lists(std::mem::take(&mut nested)));
                if next.is_unmarked() {
                    last.extend(next.blocks);
                    continue;
                }
            }
            entries.push(next.blocks);
        }
        if let Some(last) = entries.last_mut() {
            last.extend(lists(nested));
        }
        let number = first.number;
        let level = first.level.level;
        out.push(if level.is_bullet() {
            Block::BulletList(entries)
        } else {
            Block::OrderedList(ListAttributes(number, number_style(&level.format), delimiter(&level.text)), entries)
        });
    }
    out
}

fn number_style(format: &str) -> ListNumberStyle {
    match format {
        "decimal" => ListNumberStyle::Decimal,
        "lowerLetter" => ListNumberStyle::LowerAlpha,
        "upperLetter" => ListNumberStyle::UpperAlpha,
        "lowerRoman" => ListNumberStyle::LowerRoman,
        "upperRoman" => ListNumberStyle::UpperRoman,
        _ => ListNumberStyle::DefaultStyle,
    }
}

/// Delimiter of a level text of the form `(%1)`, `%1)` or `%1.`, maybe with
/// digits at the end.
fn delimiter(text: &str) -> ListNumberDelim {
    let text = text.trim_end_matches(|c: char| c.is_ascii_digit());
    let is_number = |s: &str| s.strip_prefix('%').is_some_and(|d| d.bytes().all(|b| b.is_ascii_digit()));
    if let Some(number) = text.strip_suffix(')') {
        match number.strip_prefix('(') {
            Some(n) if is_number(n) => return ListNumberDelim::TwoParens,
            None if is_number(number) => return ListNumberDelim::OneParen,
            _ => {}
        }
    }
    match text.strip_suffix('.') {
        Some(n) if is_number(n) => ListNumberDelim::Period,
        _ => ListNumberDelim::DefaultDelim,
    }
}

/// Turns sequences of "Definition Term" and "Definition" paragraphs into lists.
pub fn definition_lists(blocks: Vec<Block>) -> Vec<Block> {
    let has_class = |b: &Block, class: &str| matches!(b, Block::Div(a, _) if a.1.len() == 1 && a.1[0] == class);
    let mut out: Vec<Block> = Vec::with_capacity(blocks.len());
    let mut it = blocks.into_iter().peekable();
    while let Some(b) = it.next() {
        let followed = it.peek().is_some_and(|n| has_class(n, "Definition"));
        if !(has_class(&b, "Definition-Term") && followed) {
            out.push(b);
            continue;
        }
        let Block::Div(_, term) = b else { continue };
        let term = term
            .into_iter()
            .flat_map(|b| match b {
                Block::Para(v) | Block::Plain(v) => v,
                _ => Vec::new(),
            })
            .collect();
        let mut definition = Vec::new();
        while let Some(Block::Div(_, d)) = it.next_if(|n| has_class(n, "Definition")) {
            definition.extend(d);
        }
        let item = (term, vec![definition]);
        match out.last_mut() {
            Some(Block::DefinitionList(items)) => items.push(item),
            _ => out.push(Block::DefinitionList(vec![item])),
        }
    }
    out
}
