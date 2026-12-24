//! Paragraphs, headings, lists, sections and tables.

use super::frames::figure;
use super::styles::{ListLevel, ListStyle};
use super::{is, Reader, TABLE, TEXT};
use panoxide_core::ast::*;
use panoxide_core::{builder, Result};
use panoxide_core::util::{auto_identifier, stringify};
use panoxide_core::xml::Element;
use std::rc::Rc;

/// Copies of a cell made at most for `number-columns-repeated`, which
/// spreadsheets use to fill the sheet.
const MAX_REPEATED_CELLS: usize = 1000;
/// Cells made at most for `number-rows-repeated`.
const MAX_REPEATED_ROW_CELLS: usize = 10_000;

/// A block, or a paragraph that captions the table next to it.
#[allow(clippy::large_enum_variant)]
enum Item {
    Block(Block),
    Caption(Vec<Inline>),
}

impl Reader<'_> {
    /// Reads the blocks directly below an element.
    pub fn blocks(&mut self, parent: &Element) -> Result<Vec<Block>> {
        Ok(finish(self.items(parent)?))
    }

    fn items(&mut self, parent: &Element) -> Result<Vec<Item>> {
        self.nested(|r| {
            let mut out = Vec::new();
            for e in parent.elements() {
                let block = if is(e, TEXT, "p") {
                    if r.is_caption(e) {
                        let content = r.styled(e)?;
                        out.push(Item::Caption(content));
                        continue;
                    }
                    Some(r.paragraph(e)?)
                } else if is(e, TEXT, "h") {
                    Some(r.heading(e)?)
                } else if is(e, TEXT, "list") {
                    Some(r.list(e)?)
                } else if is(e, TEXT, "section") {
                    Some(Block::Div(Attr::empty(), r.blocks(e)?))
                } else if is(e, TABLE, "table") {
                    Some(r.table(e)?)
                } else {
                    None
                };
                if let Some(block) = block {
                    push(&mut out, block);
                }
            }
            Ok(out)
        })
    }

    /// Whether a paragraph captions a table.
    pub fn is_caption(&self, e: &Element) -> bool {
        e.attr_ns(TEXT, "style-name") == Some("Table") && self.styles.get("Table").is_some()
    }

    /// Reads a paragraph as the kind of block its style asks for.
    pub fn paragraph(&mut self, e: &Element) -> Result<Block> {
        let style = e.attr_ns(TEXT, "style-name").filter(|n| self.styles.get(n).is_some());
        let code = style.is_some_and(|n| self.styles.is_preformatted(n));
        let quote = self.list_level == 0 && style.is_some_and(|n| self.styles.is_quote(n));
        Ok(if code {
            Block::CodeBlock(Attr::empty(), stringify(&self.inlines(e, false)?))
        } else if quote {
            Block::BlockQuote(vec![Block::Para(self.styled(e)?)])
        } else {
            Block::Para(self.styled(e)?)
        })
    }

    fn heading(&mut self, e: &Element) -> Result<Block> {
        let level = e.attr_ns(TEXT, "outline-level").and_then(|l| l.trim().parse().ok()).unwrap_or(1);
        let content = self.inlines(e, false)?;
        // Pandoc ignores the identifier extensions here.
        let id = self.ids.unique(&auto_identifier(&content, false));
        self.anchors.insert(id.clone(), id.clone());
        Ok(Block::Header(level, Attr(id, Vec::new(), Vec::new()), content))
    }

    fn list(&mut self, e: &Element) -> Result<Block> {
        let old_style = self.list_style.clone();
        self.list_level += 1;
        let look = match e.attr_ns(TEXT, "style-name") {
            Some(name) => {
                let named = self.styles.list(name);
                let look = named.as_ref().and_then(|s| look_at(s, self.list_level));
                if look.is_some() {
                    self.list_style = named;
                }
                look
            }
            None => old_style.as_ref().and_then(|s| look_at(s, self.list_level)),
        };
        let out = self.list_items(e, look);
        self.list_level -= 1;
        self.list_style = old_style;
        out
    }

    fn list_items(&mut self, e: &Element, look: Option<ListLevel>) -> Result<Block> {
        let level = self.list_level;
        let mut items = Vec::new();
        for item in e.elements().filter(|c| is(c, TEXT, "list-item") || is(c, TEXT, "list-header")) {
            let content = self.items(item)?;
            items.push(finish(compactify(content)));
        }
        let default = (ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim);
        let ListLevel { mut start, marker } = look.unwrap_or(ListLevel { start: 1, marker: Some(default) });
        if e.attr_ns(TEXT, "continue-numbering") == Some("true") {
            start = self.list_counts.get(&level).copied().unwrap_or(0);
        }
        self.list_counts.insert(level, start.saturating_add(items.len() as i64));
        Ok(match marker {
            Some((style, delim)) => Block::OrderedList(ListAttributes(start, style, delim), items),
            None => Block::BulletList(items),
        })
    }

    fn table(&mut self, e: &Element) -> Result<Block> {
        let (mut head, mut body) = (Vec::new(), Vec::new());
        self.rows(e, false, &mut head, &mut body)?;
        let width = |Row(_, cells): &Row| cells.iter().map(|c| c.3).fold(0, i64::saturating_add);
        let width = head.iter().chain(&body).map(width).max().unwrap_or(0).max(0);
        let specs = vec![ColSpec(Alignment::AlignDefault, ColWidth::ColWidthDefault); width as usize];
        Ok(builder::table(
            Attr::empty(),
            Caption(None, Vec::new()),
            specs,
            TableHead(Attr::empty(), head),
            vec![TableBody(Attr::empty(), 0, Vec::new(), body)],
            TableFoot(Attr::empty(), Vec::new()),
        ))
    }

    fn rows(&mut self, e: &Element, header: bool, head: &mut Vec<Row>, body: &mut Vec<Row>) -> Result<()> {
        self.nested(|r| {
            for c in e.elements().filter(|c| c.ns.as_deref() == Some(TABLE)) {
                match c.name.as_str() {
                    "table-row" => {
                        let row = Row(Attr::empty(), r.cells(c)?);
                        let max = MAX_REPEATED_ROW_CELLS / row.1.len().max(1);
                        let n = repeated(c, "number-rows-repeated", max);
                        let rows = if header { &mut *head } else { &mut *body };
                        rows.extend(std::iter::repeat_n(row, n));
                    }
                    "table-header-rows" => r.rows(c, true, head, body)?,
                    "table-rows" | "table-row-group" => r.rows(c, header, head, body)?,
                    _ => {}
                }
            }
            Ok(())
        })
    }

    fn cells(&mut self, row: &Element) -> Result<Vec<Cell>> {
        let mut out = Vec::new();
        for c in row.elements().filter(|c| is(c, TABLE, "table-cell")) {
            let content = finish(compactify(self.items(c)?));
            let span = |name| c.attr_ns(TABLE, name).and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(1);
            let (rows, columns) = (span("number-rows-spanned"), span("number-columns-spanned"));
            let cell = Cell(Attr::empty(), Alignment::AlignDefault, rows, columns, content);
            let n = repeated(c, "number-columns-repeated", MAX_REPEATED_CELLS);
            out.extend(std::iter::repeat_n(cell, n));
        }
        Ok(out)
    }
}

fn repeated(e: &Element, name: &str, max: usize) -> usize {
    let n = e.attr_ns(TABLE, name).and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(1);
    usize::try_from(n).unwrap_or(0).min(max).max(1)
}

/// The definition for a level, or else for the closest level above it.
fn look_at(style: &Rc<ListStyle>, level: usize) -> Option<ListLevel> {
    style.range(..=level).next_back().map(|(_, l)| l.clone())
}

/// Appends a block, joining neighbouring quotations and code blocks.
fn push(out: &mut Vec<Item>, block: Block) {
    match (out.last_mut(), block) {
        (Some(Item::Block(Block::BlockQuote(a))), Block::BlockQuote(mut b)) => a.append(&mut b),
        (Some(Item::Block(Block::CodeBlock(_, a))), Block::CodeBlock(_, b)) => {
            a.push('\n');
            a.push_str(&b);
        }
        (_, block) => out.push(Item::Block(block)),
    }
}

/// Makes the last block plain if it is the only paragraph.
fn compactify(mut items: Vec<Item>) -> Vec<Item> {
    let paragraphs = items.iter().filter(|i| matches!(i, Item::Block(Block::Para(_)))).count();
    if paragraphs == 1 {
        if let Some(Item::Block(last)) = items.last_mut() {
            if let Block::Para(content) = last {
                *last = Block::Plain(std::mem::take(content));
            }
        }
    }
    items
}

/// Attaches captions to the table that follows or precedes them and turns
/// captioned pictures into figures.
fn finish(items: Vec<Item>) -> Vec<Block> {
    let mut out = Vec::with_capacity(items.len());
    let mut items = items.into_iter().peekable();
    while let Some(item) = items.next() {
        match item {
            Item::Caption(content) => {
                let caption = Block::Para(content);
                match items.next_if(|i| matches!(i, Item::Block(Block::Table(..)))) {
                    Some(Item::Block(table)) => out.push(with_caption(table, caption)),
                    _ => out.push(figure(caption)),
                }
            }
            Item::Block(table @ Block::Table(..)) => {
                match items.next_if(|i| matches!(i, Item::Caption(_))) {
                    Some(Item::Caption(content)) => out.push(with_caption(table, Block::Para(content))),
                    _ => out.push(table),
                }
            }
            Item::Block(block) => out.push(match block {
                Block::BlockQuote(b) => Block::BlockQuote(b.into_iter().map(figure).collect()),
                block => figure(block),
            }),
        }
    }
    out
}

fn with_caption(mut table: Block, content: Block) -> Block {
    if let Block::Table(_, caption, ..) = &mut table {
        caption.1 = vec![figure(content)];
    }
    table
}
