//! Reader for OPML outlines: item texts are HTML, notes are Markdown.

use super::common::blocks_to_inlines;
use panoxide_core::ast::*;
use panoxide_core::builder::text;
use panoxide_core::xml::{parse_nodes, Element, Node};
use panoxide_core::{Env, Input, ReaderOptions, Result};

/// Reads `opml`.
pub fn read_opml(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let nodes = parse_nodes(&input.text(), opts, false)?;
    let mut reader = Reader { opts, env, title: Vec::new(), authors: Vec::new(), date: Vec::new(), blocks: Vec::new() };
    reader.nodes(&nodes, 1)?;
    let meta = Meta::from([
        ("author".to_string(), MetaValue::MetaList(reader.authors)),
        ("date".to_string(), MetaValue::MetaInlines(reader.date)),
        ("title".to_string(), MetaValue::MetaInlines(reader.title)),
    ]);
    Ok(Pandoc::new(meta, reader.blocks))
}

struct Reader<'a> {
    opts: &'a ReaderOptions,
    env: &'a mut Env,
    title: Vec<Inline>,
    authors: Vec<MetaValue>,
    date: Vec<Inline>,
    blocks: Vec<Block>,
}

impl Reader<'_> {
    fn nodes(&mut self, nodes: &[Node], level: i64) -> Result<()> {
        for e in nodes.iter().filter_map(Node::elem) {
            match e.name.as_str() {
                "title" => self.title = text(&e.own_text()),
                "ownerName" => self.authors = vec![MetaValue::MetaInlines(text(&e.own_text()))],
                "dateModified" => self.date = text(&e.own_text()),
                "outline" => self.outline(e, level)?,
                _ => self.nodes(&e.nodes, level)?,
            }
        }
        Ok(())
    }

    fn outline(&mut self, e: &Element, level: i64) -> Result<()> {
        let html = Input::Text(e.attr_or_empty("text").to_string());
        let mut title = blocks_to_inlines(panoxide_html_reader::read_html(&html, self.opts, self.env)?.blocks);
        if e.attr_or_empty("type").eq_ignore_ascii_case("link") {
            title = vec![Inline::Link(Attr::empty(), title, Target(e.attr_or_empty("url").to_string(), String::new()))];
        }
        self.blocks.push(Block::Header(level, Attr::empty(), title));
        let note = Input::Text(e.attr_or_empty("_note").to_string());
        self.blocks.extend(panoxide_markdown_reader::read_markdown(&note, self.opts, self.env)?.blocks);
        self.nodes(&e.nodes, level + 1)
    }
}
