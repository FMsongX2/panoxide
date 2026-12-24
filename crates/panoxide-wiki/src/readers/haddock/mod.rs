//! Reads Haddock markup. The parser is a port of haddock-library; this module
//! turns its result into pandoc's syntax tree.

mod identifier;
mod parser;

use super::common::builder::{attr, link, plain, row, Inlines};
use super::common::{source, with_deep_stack};
use panoxide_core::ast::*;
use panoxide_core::builder::{simple_cell, table};
use panoxide_core::{Env, Error, Input, ReaderOptions, Result};
use parser::{Doc, Example, Item};

/// Reads `haddock`.
pub fn read_haddock(input: &Input, opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let text = source(input, opts);
    with_deep_stack(|| {
        let doc = parser::parse_comment(&text).ok_or_else(|| Error::Other(1, "malformed table".into()))?;
        Ok(Pandoc::new(Meta::new(), blocks(doc)))
    })
}

/// Converts items, collecting consecutive inline items into paragraphs.
fn blocks(doc: Doc) -> Vec<Block> {
    let mut out = Vec::new();
    let mut pending = Inlines::new();
    for item in doc {
        let block = match item {
            Item::Paragraph(d) => Block::Para(inlines(d, false).0),
            Item::UnorderedList(items) => Block::BulletList(items.into_iter().map(blocks).collect()),
            Item::OrderedList(items) => {
                let start = items.first().map_or(1, |i| i.0);
                let attrs = ListAttributes(start, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim);
                Block::OrderedList(attrs, items.into_iter().map(|i| blocks(i.1)).collect())
            }
            Item::DefList(items) => Block::DefinitionList(
                items.into_iter().map(|(term, def)| (inlines(term, false).0, vec![blocks(def)])).collect(),
            ),
            Item::CodeBlock(d) => code_block(d),
            Item::Property(s) => Block::CodeBlock(attr("", &["property", "haskell"], &[]), s),
            Item::Examples(examples) => {
                flush(&mut pending, &mut out);
                out.extend(examples.into_iter().map(example));
                continue;
            }
            Item::Header(level, d) => Block::Header(level, Attr::empty(), inlines(d, false).0),
            Item::Table { head, body } => grid(head, body),
            inline => {
                pending.append(inlines(vec![inline], false));
                continue;
            }
        };
        flush(&mut pending, &mut out);
        out.push(block);
    }
    flush(&mut pending, &mut out);
    out
}

fn flush(pending: &mut Inlines, out: &mut Vec<Block>) {
    if !pending.is_empty() {
        out.push(Block::Para(std::mem::take(pending).0));
    }
}

fn code_block(mut d: Doc) -> Block {
    if d.is_empty() {
        return Block::CodeBlock(Attr::empty(), String::new());
    }
    if d.iter().all(|i| matches!(i, Item::Str(_))) {
        if let (1, Some(Item::Str(s))) = (d.len(), d.pop()) {
            return Block::CodeBlock(Attr::empty(), s);
        }
    }
    Block::Para(inlines(d, true).0)
}

fn example(e: Example) -> Block {
    let mut out = vec![
        Inline::Code(attr("", &["prompt"], &[]), ">>>".into()),
        Inline::Space,
        Inline::Code(attr("", &["haskell", "expr"], &[]), e.expression),
        Inline::LineBreak,
    ];
    for (i, r) in e.result.into_iter().enumerate() {
        if i > 0 {
            out.push(Inline::LineBreak);
        }
        out.push(Inline::Code(attr("", &["result"], &[]), r));
    }
    Block::Para(out)
}

fn grid(head: Vec<Vec<Doc>>, body: Vec<Vec<Doc>>) -> Block {
    let width = head.iter().chain(&body).map(Vec::len).max().unwrap_or(0);
    let to_row = |cells: Vec<Doc>| row(cells.into_iter().map(|d| simple_cell(plain(inlines(d, false)))).collect());
    let mut head: Vec<Row> = head.into_iter().map(to_row).collect();
    // Only the first header row counts as one.
    let mut rows = head.split_off(head.len().min(1));
    rows.extend(body.into_iter().map(to_row));
    table(
        Attr::empty(),
        Caption::default(),
        vec![ColSpec(Alignment::AlignDefault, ColWidth::ColWidthDefault); width],
        TableHead(Attr::empty(), head),
        vec![TableBody(Attr::empty(), 0, Vec::new(), rows)],
        TableFoot(Attr::empty(), Vec::new()),
    )
}

/// Converts inline items. Inside code every piece of text becomes `Code`.
fn inlines(doc: Doc, in_code: bool) -> Inlines {
    let mut out = Inlines::new();
    for item in doc {
        match item {
            Item::Str(s) if in_code => {
                for (i, l) in s.strip_suffix('\n').unwrap_or(&s).split('\n').enumerate() {
                    if i > 0 {
                        out.push(Inline::LineBreak);
                    }
                    out.push(Inline::Code(Attr::empty(), l.to_string()));
                }
            }
            Item::Str(s) => out.push_text(&s),
            Item::Identifier(_, s, _) => out.push(Inline::Code(attr("", &["haskell", "identifier"], &[]), s)),
            Item::Module(s, _) => out.push(Inline::Code(attr("", &["haskell", "module"], &[]), s)),
            Item::Emphasis(d) => out.push(Inline::Emph(inlines(d, in_code).0)),
            Item::Bold(d) => out.push(Inline::Strong(inlines(d, in_code).0)),
            Item::Monospaced(d) => match d.as_slice() {
                [Item::Str(s)] => out.push(Inline::Code(Attr::empty(), s.clone())),
                _ => out.append(inlines(d, true)),
            },
            Item::Hyperlink(url, label) => {
                let label = label.map_or_else(|| Inlines::text(&url), |l| inlines(l, in_code));
                out.push(link(label, url.clone(), url));
            }
            Item::Picture(url, title) => {
                let alt = Inlines::text(title.as_deref().unwrap_or(""));
                let title = title.unwrap_or_else(|| url.clone());
                out.push(super::common::builder::image(alt, url, title));
            }
            Item::MathInline(s) => out.push(Inline::Math(MathType::InlineMath, s)),
            Item::MathDisplay(s) => out.push(Inline::Math(MathType::DisplayMath, s)),
            Item::Anchor(s) => out.push(Inline::Span(attr(&s, &["anchor"], &[]), Vec::new())),
            // Block items do not occur within inline markup.
            _ => {}
        }
    }
    out
}
