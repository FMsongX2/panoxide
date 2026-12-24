//! Reads Jira wiki markup. The parser is a port of jira-wiki-markup; this
//! module turns its syntax tree into pandoc's.

mod block;
mod inline;

use super::common::builder::{attr, link, row, Inlines};
use super::common::{source, with_deep_stack};
use inline::{Block as JBlock, Inline as JInline, LinkType, Parameter};
use panoxide_core::ast::*;
use panoxide_core::builder::{simple_cell, table};
use panoxide_core::uri::decode_entity;
use panoxide_core::{Env, Input, ReaderOptions, Result};

/// Reads `jira`.
pub fn read_jira(input: &Input, opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let text = source(input, opts);
    with_deep_stack(|| Ok(Pandoc::new(Meta::new(), blocks(block::parse_document(&text)))))
}

fn blocks(bs: Vec<JBlock>) -> Vec<Block> {
    bs.into_iter().map(convert_block).collect()
}

fn convert_block(b: JBlock) -> Block {
    match b {
        JBlock::Code(lang, params, text) => Block::CodeBlock(Attr(String::new(), vec![lang], params), text),
        JBlock::NoFormat(params, text) => Block::CodeBlock(Attr(String::new(), Vec::new(), params), text),
        JBlock::Color(name, bs) => Block::Div(attr("", &[], &[("color", &name)]), blocks(bs)),
        JBlock::BlockQuote(bs) => Block::BlockQuote(blocks(bs)),
        JBlock::Header(level, ils) => Block::Header(level, Attr::empty(), inlines(ils)),
        JBlock::HorizontalRule => Block::HorizontalRule,
        JBlock::List(c, items) => {
            let items = items.into_iter().map(blocks).collect();
            if c == '#' {
                let attrs = ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim);
                Block::OrderedList(attrs, items)
            } else {
                Block::BulletList(items)
            }
        }
        JBlock::Panel(params, bs) => panel(params, bs),
        JBlock::Para(ils) => Block::Para(inlines(ils)),
        JBlock::Table(rows) => convert_table(rows),
    }
}

fn panel(params: Vec<Parameter>, bs: Vec<JBlock>) -> Block {
    let title = params.iter().find(|(k, _)| k == "title").map(|(_, v)| v.clone());
    let kvs = params.into_iter().filter(|(k, _)| k != "title").collect();
    let mut content = Vec::new();
    if let Some(t) = title {
        let header = Block::Plain(vec![Inline::Strong(Inlines::text(&t).0)]);
        content.push(Block::Div(attr("", &["panelheader"], &[]), vec![header]));
    }
    content.extend(blocks(bs));
    Block::Div(Attr(String::new(), vec!["panel".into()], kvs), content)
}

fn convert_table(rows: Vec<Vec<(bool, Vec<JBlock>)>>) -> Block {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let has_head = rows.first().is_some_and(|r| r.iter().all(|c| c.0));
    let mut head: Vec<Row> =
        rows.into_iter().map(|r| row(r.into_iter().map(|c| simple_cell(blocks(c.1))).collect())).collect();
    let body = head.split_off(usize::from(has_head));
    table(
        Attr::empty(),
        Caption::default(),
        vec![ColSpec(Alignment::AlignDefault, ColWidth::ColWidthDefault); width],
        TableHead(Attr::empty(), head),
        vec![TableBody(Attr::empty(), 0, Vec::new(), body)],
        TableFoot(Attr::empty(), Vec::new()),
    )
}

fn inlines(ils: Vec<JInline>) -> Vec<Inline> {
    let mut out = Inlines::new();
    for i in ils {
        convert_inline(i, &mut out);
    }
    out.0
}

fn plain_text(ils: &[JInline]) -> String {
    panoxide_core::util::stringify(&inlines(ils.to_vec()))
}

fn convert_inline(i: JInline, out: &mut Inlines) {
    match i {
        JInline::Anchor(id) => out.push(Inline::Span(attr(&id, &[], &[]), Vec::new())),
        JInline::AutoLink(url) => out.push(link(Inlines::str(url.clone()), url, "")),
        JInline::Citation(v) => {
            out.push_str("\u{2014}");
            out.push(Inline::Space);
            out.push(Inline::Emph(inlines(v)));
        }
        JInline::Color(name, v) => out.push(Inline::Span(attr("", &[], &[("color", &name)]), inlines(v))),
        JInline::Emoji(s) => out.push_str(s),
        JInline::Entity(name) => {
            let source = format!("&{name};");
            match decode_entity(&source) {
                Some((s, _)) => out.push_str(&s),
                None => out.push_str(&source),
            }
        }
        JInline::Image(params, url) => {
            let mut a = Attr::empty();
            let mut title = String::new();
            for (k, v) in params {
                match k.as_str() {
                    "thumbnail" => a.1.push(k),
                    "title" => title = v,
                    _ => a.2.push((k, v)),
                }
            }
            out.push(Inline::Image(a, Vec::new(), Target(url, title)));
        }
        JInline::Linebreak => out.push(Inline::LineBreak),
        JInline::Link(kind, alias, url) => {
            let (class, target, label) = match kind {
                LinkType::Email => ("", format!("mailto:{url}"), url),
                LinkType::User => ("user-account", format!("~{url}"), format!("~{url}")),
                LinkType::External => ("", url.clone(), url),
                LinkType::Attachment => ("attachment", url.clone(), url),
                LinkType::SmartCard => ("smart-card", url.clone(), url),
                LinkType::SmartLink => ("smart-link", url.clone(), url),
            };
            let label = if alias.is_empty() { vec![Inline::Str(label)] } else { inlines(alias) };
            let classes: &[&str] = if class.is_empty() { &[] } else { &[class] };
            out.push(Inline::Link(attr("", classes, &[]), label, Target(target, String::new())));
        }
        JInline::Monospaced(v) => out.push(Inline::Code(Attr::empty(), plain_text(&v))),
        JInline::Space => out.push(Inline::Space),
        JInline::Special(c) => out.push_str(c.encode_utf8(&mut [0; 4])),
        JInline::Str(s) => out.push_str(&s),
        JInline::Styled(c, v) => {
            let v = inlines(v);
            out.push(match c {
                '*' => Inline::Strong(v),
                '_' => Inline::Emph(v),
                '-' => Inline::Strikeout(v),
                '+' => Inline::Underline(v),
                '^' => Inline::Superscript(v),
                _ => Inline::Subscript(v),
            });
        }
    }
}
