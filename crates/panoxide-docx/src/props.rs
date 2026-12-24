//! Document properties from metadata.

use crate::xml::{escape, DECLARATION};
use panoxide_core::ast::{Block, Caption, Inline, Meta, MetaValue, Row};
use panoxide_core::time;
use panoxide_core::util::{stringify, stringify_meta};
use std::fmt::Write;

/// Fields with a place in the core properties; all others become custom ones.
const CORE_FIELDS: [&str; 7] = ["title", "author", "keywords", "lang", "subject", "description", "category"];

/// `docProps/core.xml`
pub fn core(meta: &Meta) -> String {
    let text = |name: &str| stringify(&meta_inlines(meta.get(name)).unwrap_or_default());
    let authors: Vec<String> = authors(meta).iter().map(|a| stringify(a)).collect();
    let keywords: Vec<String> = match meta.get("keywords") {
        Some(MetaValue::MetaList(l)) => l.iter().map(flat_meta).collect(),
        _ => Vec::new(),
    };
    let mut s = format!(
        "{DECLARATION}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:dcmitype=\"http://purl.org/dc/dcmitype/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><dc:title>{}</dc:title><dc:creator>{}</dc:creator>",
        escape(&text("title")),
        escape(&authors.join("; "))
    );
    for (field, element) in [
        ("category", "cp:category"),
        ("description", "dc:description"),
        ("lang", "dc:language"),
        ("subject", "dc:subject"),
    ] {
        if let Some(v) = meta.get(field) {
            let text = match v {
                MetaValue::MetaBlocks(bs) if field == "description" => {
                    bs.iter().map(|b| plain_text(std::slice::from_ref(b))).collect::<Vec<_>>().join("_x000d_\n")
                }
                MetaValue::MetaBool(_) if field == "description" => String::new(),
                v => flat_meta(v),
            };
            let _ = write!(s, "<{element}>{}</{element}>", escape(&text));
        }
    }
    let now = time::iso8601(time::timestamp());
    let _ = write!(
        s,
        "<cp:keywords>{}</cp:keywords><dcterms:created xsi:type=\"dcterms:W3CDTF\">{now}</dcterms:created><dcterms:modified xsi:type=\"dcterms:W3CDTF\">{now}</dcterms:modified></cp:coreProperties>",
        escape(&keywords.join(", "))
    );
    s
}

/// A metadata value consisting of a single piece of text.
pub fn meta_inlines(v: Option<&MetaValue>) -> Option<Vec<Inline>> {
    match v? {
        MetaValue::MetaInlines(v) => Some(v.clone()),
        MetaValue::MetaString(s) => Some(vec![Inline::Str(s.clone())]),
        MetaValue::MetaBlocks(bs) => match &bs[..] {
            [Block::Plain(v) | Block::Para(v)] => Some(v.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// The document's authors. Those given as plain inlines come first, then
/// blocks, then strings.
pub fn authors(meta: &Meta) -> Vec<Vec<Inline>> {
    let value = meta.get("author");
    let Some(MetaValue::MetaList(list)) = value else {
        return meta_inlines(value.filter(|v| !matches!(v, MetaValue::MetaBlocks(_)))).into_iter().collect();
    };
    let mut authors: Vec<_> = list
        .iter()
        .filter_map(|v| {
            let rank = match v {
                MetaValue::MetaInlines(_) => 0,
                MetaValue::MetaBlocks(bs) if matches!(bs[..], [Block::Plain(_)]) => 1,
                MetaValue::MetaBlocks(_) => 2,
                _ => 3,
            };
            Some((rank, meta_inlines(Some(v))?))
        })
        .collect();
    authors.sort_by_key(|a| a.0);
    authors.into_iter().map(|a| a.1).collect()
}

/// Text of all inlines in `blocks`, without separators.
pub fn plain_text(blocks: &[Block]) -> String {
    let mut s = String::new();
    blocks.iter().for_each(|b| text_of(b, &mut s));
    s
}

fn text_of(b: &Block, s: &mut String) {
    let caption = |c: &Caption, s: &mut String| {
        s.push_str(&stringify(c.0.as_deref().unwrap_or_default()));
        s.push_str(&plain_text(&c.1));
    };
    let rows = |rows: &[Row], s: &mut String| {
        rows.iter().flat_map(|r| &r.1).for_each(|c| s.push_str(&plain_text(&c.4)));
    };
    match b {
        Block::Plain(v) | Block::Para(v) | Block::Header(_, _, v) => s.push_str(&stringify(v)),
        Block::LineBlock(lines) => lines.iter().for_each(|l| s.push_str(&stringify(l))),
        Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
        Block::BlockQuote(bs) | Block::Div(_, bs) => s.push_str(&plain_text(bs)),
        Block::BulletList(items) | Block::OrderedList(_, items) => {
            items.iter().for_each(|i| s.push_str(&plain_text(i)));
        }
        Block::DefinitionList(items) => {
            for (term, defs) in items {
                s.push_str(&stringify(term));
                defs.iter().for_each(|d| s.push_str(&plain_text(d)));
            }
        }
        Block::Figure(_, c, bs) => {
            caption(c, s);
            s.push_str(&plain_text(bs));
        }
        Block::Table(_, c, _, head, bodies, foot) => {
            caption(c, s);
            rows(&head.1, s);
            for body in bodies {
                rows(&body.2, s);
                rows(&body.3, s);
            }
            rows(&foot.1, s);
        }
    }
}

fn flat_meta(v: &MetaValue) -> String {
    match v {
        MetaValue::MetaBlocks(bs) => plain_text(bs),
        MetaValue::MetaBool(b) => if *b { "True" } else { "False" }.into(),
        MetaValue::MetaList(_) | MetaValue::MetaMap(_) => String::new(),
        v => stringify_meta(v),
    }
}

/// `docProps/custom.xml`
pub fn custom(meta: &Meta) -> String {
    let mut s = String::new();
    let fields = meta.iter().filter(|(k, _)| !CORE_FIELDS.contains(&k.as_str()));
    // Identifiers 0 and 1 are reserved.
    for (id, (name, v)) in (2..).zip(fields) {
        let _ = write!(
            s,
            "<property fmtid=\"{{D5CDD505-2E9C-101B-9397-08002B2CF9AE}}\" pid=\"{id}\" name=\"{}\"><vt:lpwstr>{}</vt:lpwstr></property>",
            escape(name),
            escape(&flat_meta(v))
        );
    }
    crate::root(
        "Properties",
        "xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/custom-properties\" xmlns:vt=\"http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes\"",
        &s,
    )
}
