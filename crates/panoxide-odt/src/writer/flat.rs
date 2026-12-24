//! The flat OpenDocument form: all files of a package in one XML document.

use super::package::{parse, serialize};
use panoxide_core::media::mime_type_for;
use panoxide_core::resource::base64_encode;
use panoxide_core::xml::{Attribute, Element, Node};
use panoxide_core::{Env, Result};
use panoxide_writer::Archive;
use std::collections::{BTreeMap, HashSet};

pub fn flatten(archive: &Archive, env: &mut Env) -> Result<String> {
    let mut content = parse(archive, "content.xml")?;
    let mut styles = parse(archive, "styles.xml")?;
    let mut meta = parse(archive, "meta.xml")?;
    let mut settings = match archive.get("settings.xml") {
        Some(_) => Some(parse(archive, "settings.xml")?),
        None => None,
    };

    let mut namespaces = BTreeMap::new();
    for root in [Some(&content), Some(&styles), Some(&meta), settings.as_ref()].into_iter().flatten() {
        for a in root.attrs.iter().filter(|a| a.prefix.as_deref() == Some("xmlns")) {
            namespaces.entry(a.name.clone()).or_insert_with(|| a.value.clone());
        }
    }
    embed(&mut content, archive)?;
    embed(&mut styles, archive)?;

    let mut take = |name: &str| (take_child(&mut content, name), take_child(&mut styles, name));
    let mut children = Vec::new();
    children.extend(take_child(&mut meta, "meta"));
    children.extend(settings.as_mut().and_then(|s| take_child(s, "settings")));
    let (a, b) = take("scripts");
    children.extend(a.or(b));
    let (a, b) = take("font-face-decls");
    children.extend(merge(a, b, &mut |_| {}));
    let (a, b) = take("styles");
    children.extend(b.or(a));
    let (a, b) = take("automatic-styles");
    children.extend(merge(a, b, &mut |name| {
        env.warn(format!(
            "Unusual conversion: flat OpenDocument output: dropping the automatic style {name} from styles.xml, because content.xml defines a style of the same name"
        ))
    }));
    let (a, b) = take("master-styles");
    children.extend(b.or(a));
    let (a, b) = take("body");
    children.extend(a.or(b));

    let attr = |prefix: &str, name: &str, value: &str| Attribute {
        prefix: Some(prefix.into()),
        ns: None,
        name: name.into(),
        value: value.into(),
    };
    let mut attrs = vec![attr("office", "mimetype", super::reference::MIME_TYPE), attr("office", "version", "1.3")];
    attrs.extend(namespaces.iter().map(|(name, uri)| attr("xmlns", name, uri)));
    let root = Element {
        prefix: Some("office".into()),
        name: "document".into(),
        attrs,
        nodes: children.into_iter().map(Node::Elem).collect(),
        ..Default::default()
    };
    Ok(format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>{}", serialize(&root)))
}

fn take_child(e: &mut Element, name: &str) -> Option<Element> {
    let i = e
        .nodes
        .iter()
        .position(|n| n.elem().is_some_and(|c| c.name == name && c.prefix.as_deref() == Some("office")))?;
    match e.nodes.remove(i) {
        Node::Elem(c) => Some(c),
        Node::Text(_) => None,
    }
}

/// Adds the elements of `other` to `first`, except those that have the same
/// type and `style:name` as one already there.
fn merge(first: Option<Element>, other: Option<Element>, dropped: &mut dyn FnMut(&str)) -> Option<Element> {
    let (Some(mut first), Some(other)) = (first.clone(), other.clone()) else { return first.or(other) };
    let key = |e: &Element| {
        let name = e.attrs.iter().find(|a| a.name == "name" && a.prefix.as_deref() == Some("style"))?;
        Some((e.prefix.clone(), e.name.clone(), name.value.clone()))
    };
    let known: HashSet<_> = first.elements().filter_map(key).collect();
    for n in other.nodes {
        let Node::Elem(e) = n else { continue };
        match key(&e) {
            Some(k) if known.contains(&k) => dropped(&k.2),
            _ => first.nodes.push(Node::Elem(e)),
        }
    }
    Some(first)
}

/// Replaces references to images and formulas in the package by their contents.
fn embed(e: &mut Element, archive: &Archive) -> Result<()> {
    if e.prefix.as_deref() == Some("draw") && (e.name == "image" || e.name == "object") {
        let href = e.attrs.iter().find(|a| a.name == "href" && a.prefix.as_deref() == Some("xlink"));
        let path = href.map(|a| a.value.trim_start_matches("./").trim_end_matches('/').to_string());
        let replacement = match path {
            Some(p) if e.name == "image" => archive.get(&p).map(|contents| {
                let mime = mime_type_for(&p).unwrap_or("application/octet-stream");
                let mime =
                    Attribute { prefix: Some("draw".into()), ns: None, name: "mime-type".into(), value: mime.into() };
                let data = Element {
                    prefix: Some("office".into()),
                    name: "binary-data".into(),
                    nodes: vec![Node::Text(base64_lines(contents))],
                    ..Default::default()
                };
                (Some(mime), data)
            }),
            Some(p) => {
                let file = format!("{p}/content.xml");
                match archive.get(&file) {
                    Some(_) => Some((None, parse(archive, &file)?)),
                    None => None,
                }
            }
            None => None,
        };
        if let Some((mime, contents)) = replacement {
            e.attrs.retain(|a| a.prefix.as_deref() != Some("xlink"));
            if let Some(m) = mime {
                e.attrs.insert(0, m);
            }
            e.nodes = vec![Node::Elem(contents)];
            return Ok(());
        }
    }
    for n in &mut e.nodes {
        if let Node::Elem(c) = n {
            embed(c, archive)?;
        }
    }
    Ok(())
}

/// Base64 in lines of 76 characters.
fn base64_lines(data: &[u8]) -> String {
    let text = base64_encode(data);
    let mut out = String::with_capacity(text.len() + text.len() / 76);
    for (i, line) in text.as_bytes().chunks(76).enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.extend(line.iter().map(|b| char::from(*b)));
    }
    out
}
