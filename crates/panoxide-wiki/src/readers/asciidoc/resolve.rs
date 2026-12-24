// Ported from asciidoc 0.1.1.1, module AsciiDoc.Parse (https://hackage.haskell.org/package/asciidoc).
// Copyright (c) 2025, John MacFarlane. BSD-3-Clause license; the text is in
// licenses/asciidoc.txt.

//! Passes over the parsed document: includes, identifiers and references.

use super::ast::*;
use super::block::parse_document;
use panoxide_core::{Env, Error, Result};
use std::collections::HashMap;

fn read(path: &str, env: &Env) -> Result<String> {
    let bytes = env.read_file(path).map_err(|e| {
        if env.sandbox.is_some() {
            return Error::Other(99, format!("File '{path}' not found in resource path"));
        }
        let why = match e.kind() {
            std::io::ErrorKind::NotFound => "withBinaryFile: does not exist (No such file or directory)".to_string(),
            std::io::ErrorKind::PermissionDenied => "withBinaryFile: permission denied (Permission denied)".to_string(),
            _ => e.to_string(),
        };
        Error::Io(format!("{path}: {why}"))
    })?;
    let text = String::from_utf8(bytes).map_err(|_| Error::Other(92, format!("{path}: invalid UTF-8")))?;
    Ok(text.replace('\r', ""))
}

/// Reads and parses included files. A file that includes itself stays empty.
fn expand_includes(
    bs: &mut [Block],
    seen: &mut Vec<String>,
    prepare: &dyn Fn(String) -> String,
    env: &Env,
) -> Result<()> {
    for b in bs {
        let mut result = Ok(());
        block_parts(b, &mut |part| {
            if let (Part::Blocks(bs), Ok(())) = (part, &result) {
                result = expand_includes(bs, seen, prepare, env);
            }
        });
        result?;
        let replacement = match &b.x {
            BlockType::Include(path, None) if !seen.contains(path) => {
                let text = prepare(read(path, env)?);
                let mut doc = parse_document(path, &text).map_err(|at| parse_error(path, &text, at))?;
                seen.push(path.clone());
                expand_includes(&mut doc.blocks, seen, prepare, env)?;
                seen.pop();
                BlockType::Include(path.clone(), Some(doc.blocks))
            }
            BlockType::IncludeListing(lang, path) => {
                let text = prepare(read(path, env)?);
                BlockType::Listing(lang.clone(), text.lines().map(|l| (l.to_string(), Vec::new())).collect())
            }
            _ => continue,
        };
        b.x = replacement;
    }
    Ok(())
}

pub fn parse_error(path: &str, text: &str, at: usize) -> Error {
    let rest: String = text[at..].chars().take(20).collect();
    Error::Parse(format!("Unexpected {rest:?} at {path:?} char {}", text[..at].chars().count()))
}

/// Gives sections without an identifier one made from their title. Inner
/// sections come first.
fn add_identifiers(bs: &mut [Block], prefix: &str, separator: &str, used: &mut HashMap<String, usize>) {
    for b in bs {
        block_parts(b, &mut |part| {
            if let Part::Blocks(bs) = part {
                add_identifiers(bs, prefix, separator, used);
            }
        });
        let BlockType::Section(_, title, _) = &b.x else { continue };
        if b.attr.named.contains_key("id") {
            continue;
        }
        let mut text = String::new();
        visit_inlines(title, &mut |i| {
            if let InlineType::Str(s) = &i.x {
                text.push_str(s);
            }
        });
        let text = text.to_lowercase();
        let words: Vec<&str> =
            text.split(|c: char| c == '.' || c == '-' || c.is_whitespace()).filter(|w| !w.is_empty()).collect();
        let base = format!("{prefix}{}", words.join(separator));
        let n = used.entry(base.clone()).and_modify(|n| *n += 1).or_insert(1);
        let id = if *n == 1 { base } else { format!("{base}{separator}{n}") };
        b.attr.named.insert("id".into(), id);
    }
}

/// Collects the labels of identified sections and of anchors.
fn anchors(bs: &mut [Block], sections: &mut HashMap<String, Vec<Inline>>, inline: &mut HashMap<String, Vec<Inline>>) {
    for b in bs {
        if let (BlockType::Section(_, title, _), Some(id)) = (&b.x, b.attr.get("id")) {
            sections.entry(id.to_string()).or_insert_with(|| title.clone());
        }
        block_parts(b, &mut |part| match part {
            Part::Inlines(ils) => visit_inlines(ils, &mut |i| {
                if let InlineType::Anchor(id, label) = &i.x {
                    inline.entry(id.clone()).or_insert_with(|| label.clone());
                }
            }),
            Part::Blocks(bs) => anchors(bs, sections, inline),
        });
    }
}

/// `prepare` normalizes the text of included files.
pub fn resolve(doc: &mut Document, path: &str, prepare: &dyn Fn(String) -> String, env: &Env) -> Result<()> {
    expand_includes(&mut doc.blocks, &mut vec![path.to_string()], prepare, env)?;
    let attributes = &doc.meta.attributes;
    if attributes.contains_key("sectids") {
        let get = |k: &str| attributes.get(k).map_or("_", String::as_str);
        add_identifiers(&mut doc.blocks, get("idprefix"), get("idseparator"), &mut HashMap::new());
    }
    let mut attribute_reference = |i: &mut Inline| {
        if let InlineType::AttributeReference(name) = &i.x {
            if let Some(v) = attributes.get(name) {
                i.x = InlineType::Str(v.clone());
            }
        }
    };
    map_inlines(&mut doc.meta.title, &mut attribute_reference);
    map_block_inlines(&mut doc.blocks, &mut attribute_reference);

    let mut labels = HashMap::new();
    let mut inline = HashMap::new();
    anchors(&mut doc.blocks, &mut labels, &mut inline);
    for (id, label) in inline {
        labels.entry(id).or_insert(label);
    }
    let mut cross_reference = |i: &mut Inline| {
        if let InlineType::CrossReference(target, None) = &i.x {
            let id = target.rsplit('#').next().unwrap_or_default();
            if let Some(label) = labels.get(id) {
                i.x = InlineType::CrossReference(id.to_string(), Some(label.clone()));
            }
        }
    };
    map_inlines(&mut doc.meta.title, &mut cross_reference);
    map_block_inlines(&mut doc.blocks, &mut cross_reference);
    Ok(())
}
