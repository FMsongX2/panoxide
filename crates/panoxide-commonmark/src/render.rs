//! Conversion of the finished block tree to pandoc's AST, ported from
//! commonmark 0.3.1, `Commonmark.Blocks`, commonmark-extensions 0.2.7.3 and
//! commonmark-pandoc 0.3.0.2, `Commonmark.Pandoc`. Copyright John MacFarlane
//! (c) 2018. BSD-3-Clause, see `licenses/commonmark-hs.txt`.

use crate::attributes::{add_to_attr, add_to_blocks};
use crate::blocks::Blocks;
use crate::chars::normalize_label;
use panoxide_core::chars::is_space;
use crate::chunk::{show_range, MAX_DEPTH};
use crate::ident::identifier;
use crate::inlines::{parse_inlines, Context};
use crate::link::LinkInfo;
use crate::node::{Kind, Marker, Node, Table};
use crate::tokens::{untokenize, Pos, Tok};
use panoxide_core::ast::*;
use panoxide_core::builder;
use panoxide_core::walk::Visitor;
use panoxide_core::{Error, Result};
use std::cell::Cell;
use std::collections::HashMap;

/// Renders the document after assigning identifiers, collecting references to
/// headings and rendering footnotes.
pub fn render_document<'a>(mut state: Blocks<'_, 'a>, mut root: Node<'a>) -> Result<Vec<Block>> {
    let too_deep = Cell::new(false);
    let mut identifiers = std::mem::take(&mut state.identifiers);
    if state.syn.auto_identifiers {
        let ctx = context(&state, &too_deep);
        headings(&mut root, &mut |node| add_identifier(ctx, node, &mut identifiers));
    }
    if state.syn.implicit_header_references {
        let links = &mut state.links;
        headings(&mut root, &mut |node| add_reference(node, links));
    }
    let ctx = context(&state, &too_deep);
    let mut notes = HashMap::new();
    for (label, node) in &state.footnotes {
        let ctx = Context { current_note: Some(label), ..ctx };
        let mut blocks = children(ctx, node);
        RemoveNotes.blocks(&mut blocks);
        notes.insert(label.clone(), blocks);
    }
    let blocks = children(Context { notes: Some(&notes), ..ctx }, &root);
    if too_deep.get() {
        return Err(Error::not_implemented(format!("inlines nested more than {MAX_DEPTH} levels deep")));
    }
    Ok(blocks)
}

fn context<'c, 'a>(state: &'c Blocks<'_, 'a>, too_deep: &'c Cell<bool>) -> Context<'c, 'a> {
    Context {
        syn: &state.syn,
        names: state.names,
        links: &state.links,
        footnotes: &state.footnotes,
        notes: None,
        current_note: None,
        too_deep,
    }
}

/// Notes within notes are dropped.
struct RemoveNotes;

impl Visitor for RemoveNotes {
    fn inline(&mut self, i: &mut Inline) {
        if matches!(i, Inline::Note(_)) {
            *i = Inline::Str(String::new());
        }
    }
}

/// Calls `f` on every heading in document order.
fn headings(node: &mut Node, f: &mut impl FnMut(&mut Node)) {
    if node.kind.is_heading() {
        f(node);
    }
    for child in &mut node.children {
        headings(child, f);
    }
}

fn add_identifier(ctx: Context, node: &mut Node, used: &mut HashMap<String, usize>) {
    if node.attrs.iter().any(|(k, _)| k == "id") {
        return;
    }
    let base = identifier(&parse_inlines(ctx, &node.toks), ctx.syn.ascii_identifiers);
    let id = match used.get_mut(&base) {
        Some(n) => {
            *n += 1;
            format!("{base}-{n}")
        }
        None => {
            used.insert(base.clone(), 0);
            base
        }
    };
    node.attrs.insert(0, ("id".into(), id));
}

fn add_reference(node: &Node, links: &mut HashMap<String, LinkInfo>) {
    if node.toks.is_empty() {
        return;
    }
    let id = node.attrs.iter().find(|(k, _)| k == "id").map_or("", |(_, v)| v);
    links
        .entry(normalize_label(&untokenize(&node.toks)))
        .or_insert_with(|| LinkInfo { dest: format!("#{id}"), ..Default::default() });
}

fn children(ctx: Context, node: &Node) -> Vec<Block> {
    let mut out = Vec::with_capacity(node.children.len());
    for child in &node.children {
        let from = out.len();
        block(ctx, child, &mut out);
        let new = &mut out[from..];
        if ctx.syn.sourcepos {
            let range = show_range(ctx.names, &line_ranges(&child.start));
            add_to_blocks(&[("data-pos".into(), range)], new);
        }
        if !child.attrs.is_empty() {
            add_to_blocks(&child.attrs, new);
        }
    }
    out
}

/// Source range of a block from its start positions on each line.
fn line_ranges(starts: &[Pos]) -> Vec<(Pos, Pos)> {
    let mut out: Vec<(Pos, Pos)> = Vec::new();
    for &from in starts {
        let to = Pos { line: from.line + 1, col: 1, ..from };
        match out.last_mut() {
            Some(last) if last.1 == from || *last == (from, to) => last.1 = to,
            _ => out.push((from, to)),
        }
    }
    out
}

fn items(ctx: Context, node: &Node) -> Vec<Vec<Block>> {
    node.children.iter().map(|item| wrapped_children(ctx, item)).collect()
}

/// Content of an item, to which the item's own attributes and position apply.
fn wrapped_children(ctx: Context, item: &Node) -> Vec<Block> {
    let mut out = children(ctx, item);
    if ctx.syn.sourcepos {
        let range = show_range(ctx.names, &line_ranges(&item.start));
        add_to_blocks(&[("data-pos".into(), range)], &mut out);
    }
    if !item.attrs.is_empty() {
        add_to_blocks(&item.attrs, &mut out);
    }
    out
}

fn block(ctx: Context, node: &Node, out: &mut Vec<Block>) {
    out.push(match &node.kind {
        Kind::Document | Kind::ListItem(_) | Kind::Definition { .. } | Kind::Footnote { .. } => {
            return out.extend(children(ctx, node))
        }
        Kind::Definitions | Kind::Attributes(_) | Kind::DefinitionItem { .. } => return,
        Kind::Paragraph => Block::Para(parse_inlines(ctx, &node.toks)),
        Kind::Plain => return out.extend(plain(ctx, &node.toks)),
        Kind::AtxHeading(level) | Kind::SetextHeading(level) => {
            Block::Header(*level, Attr::empty(), parse_inlines(ctx, &node.toks))
        }
        Kind::ThematicBreak => Block::HorizontalRule,
        Kind::IndentedCode => code(untokenize(&node.toks), ""),
        Kind::FencedCode { info, attrs, .. } => {
            let mut block = [code(fenced_text(node), info)];
            add_to_blocks(attrs, &mut block);
            let [block] = block;
            block
        }
        Kind::RawFenced { format, .. } => Block::RawBlock(format.clone(), fenced_text(node)),
        Kind::RawHtml(_) => Block::RawBlock("html".into(), untokenize(&node.toks)),
        Kind::BlockQuote => Block::BlockQuote(children(ctx, node)),
        Kind::Alert(name) => {
            let class = |c: String| Attr(String::new(), vec![c], Vec::new());
            let title = vec![Block::Para(vec![Inline::Str((*name).into())])];
            let mut blocks = vec![Block::Div(class("title".into()), title)];
            blocks.extend(children(ctx, node));
            Block::Div(class(name.to_ascii_lowercase()), blocks)
        }
        Kind::FencedDiv { attrs, .. } => {
            let mut attr = Attr::empty();
            add_to_attr(attrs, &mut attr);
            Block::Div(attr, children(ctx, node))
        }
        Kind::List { marker, tight, .. } => {
            let mut items = items(ctx, node);
            if *tight {
                for block in items.iter_mut().flatten() {
                    if let Block::Para(x) = block {
                        *block = Block::Plain(std::mem::take(x));
                    }
                }
            }
            for (item, node) in items.iter_mut().zip(&node.children) {
                if let Kind::ListItem(data) = &node.kind {
                    if let Some(checked) = data.task {
                        add_checkbox(item, checked);
                    }
                }
            }
            match marker {
                Marker::Bullet(_) => Block::BulletList(items),
                Marker::Ordered(n, style, delim) => {
                    Block::OrderedList(ListAttributes(*n, *style, *delim), items)
                }
            }
        }
        Kind::DefinitionList => Block::DefinitionList(
            node.children.iter().map(|item| (parse_inlines(ctx, &item.toks), items(ctx, item))).collect(),
        ),
        Kind::Table(table) => render_table(ctx, table),
    });
}

/// Text without a paragraph; nothing if it is empty.
fn plain(ctx: Context, toks: &[Tok]) -> Option<Block> {
    let inlines = parse_inlines(ctx, toks);
    (!inlines.is_empty()).then_some(Block::Plain(inlines))
}

/// Text of fenced code without the rest of the opening line.
fn fenced_text(node: &Node) -> String {
    untokenize(node.toks.get(1..).unwrap_or_default())
}

fn code(mut text: String, info: &str) -> Block {
    if text.ends_with('\n') {
        text.pop();
    }
    let lang = info.split(is_space).next().unwrap_or("");
    let classes = if lang.is_empty() { Vec::new() } else { vec![lang.to_string()] };
    Block::CodeBlock(Attr(String::new(), classes, Vec::new()), text)
}

/// Puts a checkbox before the text of a task list item.
fn add_checkbox(item: &mut Vec<Block>, checked: bool) {
    let checkbox = Inline::Str(if checked { "☒" } else { "☐" }.into());
    let first = match item.first_mut() {
        // With source positions the first block is wrapped.
        Some(Block::Div(attr, blocks)) if attr.2.iter().find(|(k, _)| k == "wrapper").is_some_and(|(_, v)| v == "1") => {
            blocks.first_mut()
        }
        first => first,
    };
    if let Some(Block::Plain(x) | Block::Para(x)) = first {
        x.splice(0..0, [checkbox, Inline::Space]);
    } else {
        item.insert(0, Block::Plain(vec![checkbox]));
    }
}

fn render_table(ctx: Context, table: &Table) -> Block {
    let row = |cells: &[Vec<Tok>]| {
        let cells = cells.iter().map(|toks| builder::simple_cell(plain(ctx, toks).into_iter().collect()));
        // `builder::table` adds missing cells.
        Row(Attr::empty(), cells.collect())
    };
    let specs = table.aligns.iter().map(|a| ColSpec(*a, ColWidth::ColWidthDefault)).collect();
    let head = TableHead(Attr::empty(), vec![row(&table.header)]);
    let body = TableBody(Attr::empty(), 0, Vec::new(), table.rows.iter().map(|r| row(r)).collect());
    builder::table(Attr::empty(), Caption::default(), specs, head, vec![body], TableFoot(Attr::empty(), Vec::new()))
}
