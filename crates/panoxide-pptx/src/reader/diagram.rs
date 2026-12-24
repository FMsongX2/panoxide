//! SmartArt diagrams: every node with children becomes a bold paragraph
//! followed by a list of them.

use super::{body_text, parse, Relationships, Res};
use panoxide_core::archive::Archive;
use panoxide_core::ast::*;
use std::collections::{BTreeMap, HashMap};

pub fn read(archive: &Archive, relationships: &Relationships, data: &str, layout: &str) -> Res<Block> {
    let path = |id| relationships.slide_target(id).ok_or_else(|| format!("Relationship not found: {id}"));
    let (data, layout) = (path(data)?, path(layout)?);
    let part = |path: &str| {
        let src = archive.text_with_bom(path).ok_or_else(|| format!("File not found in archive: {path}"))?;
        parse(&src)
    };
    let (data, layout) = (part(&data)?, part(&layout)?);

    let id = layout.attr("uniqueId").unwrap_or("unknown");
    let name = id.rsplit('/').next().unwrap_or(id);
    let points = data.child("ptLst").ok_or("Missing dgm:ptLst")?;
    let connections = data.child("cxnLst").ok_or("Missing dgm:cxnLst")?;
    let texts: HashMap<&str, String> = points
        .children("pt")
        .filter_map(|p| Some((p.attr("modelId")?, body_text(p.child("t")))))
        .filter(|(_, text)| !text.trim().is_empty())
        .collect();
    // Connections with a type link to presentation nodes.
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in connections.children("cxn").filter(|c| c.attr("type").is_none()) {
        if let (Some(from), Some(to)) = (c.attr("srcId"), c.attr("destId")) {
            children.entry(from).or_default().push(to);
        }
    }
    let mut blocks = Vec::new();
    for (parent, nodes) in children {
        let Some(text) = texts.get(parent) else { continue };
        blocks.push(Block::Para(vec![Inline::Strong(vec![Inline::Str(text.clone())])]));
        let item = |t: &String| vec![Block::Plain(vec![Inline::Str(t.clone())])];
        let items: Vec<_> = nodes.iter().filter_map(|n| texts.get(n)).map(item).collect();
        if !items.is_empty() {
            blocks.push(Block::BulletList(items));
        }
    }
    let attr = Attr(String::new(), vec!["smartart".into(), name.into()], vec![("layout".into(), name.into())]);
    Ok(Block::Div(attr, blocks))
}
