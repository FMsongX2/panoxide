//! `docProps/core.xml` and `docProps/custom.xml`.

use super::xml::{escape, DECL};
use panoxide_core::ast::*;
use panoxide_core::time;
use panoxide_core::util::stringify;

pub fn core(meta: &Meta) -> String {
    let authors: Vec<String> = match meta.get("author") {
        Some(MetaValue::MetaList(l)) => l.iter().map(plain).collect(),
        Some(v @ (MetaValue::MetaInlines(_) | MetaValue::MetaString(_))) => vec![plain(v)],
        _ => Vec::new(),
    };
    let keywords: Vec<String> = match meta.get("keywords") {
        Some(MetaValue::MetaList(l)) => l.iter().map(formatted).collect(),
        _ => Vec::new(),
    };
    let mut s = format!(
        "{DECL}<cp:coreProperties \
         xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" \
         xmlns:dcmitype=\"http://purl.org/dc/dcmitype/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\
         <dc:title>{}</dc:title><dc:creator>{}</dc:creator><cp:keywords>{}</cp:keywords>",
        escape(&meta.get("title").map(formatted).unwrap_or_default()),
        escape(&authors.join("; ")),
        escape(&keywords.join(", ")),
    );
    if let Some(v) = meta.get("subject") {
        s += &format!("<dc:subject>{}</dc:subject>", escape(&formatted(v)));
    }
    let description = match meta.get("description") {
        Some(MetaValue::MetaBlocks(bs)) => {
            // The documented escape for line breaks in this element.
            Some(bs.iter().map(|b| blocks_text(std::slice::from_ref(b))).collect::<Vec<_>>().join("_x000d_\n"))
        }
        Some(v @ (MetaValue::MetaInlines(_) | MetaValue::MetaString(_))) => Some(plain(v)),
        _ => None,
    };
    if let Some(d) = description {
        s += &format!("<dc:description>{}</dc:description>", escape(&d));
    }
    if let Some(v) = meta.get("category") {
        s += &format!("<cp:category>{}</cp:category>", escape(&formatted(v)));
    }
    let now = time::iso8601(time::timestamp());
    s += &format!(
        "<dcterms:created xsi:type=\"dcterms:W3CDTF\">{now}</dcterms:created>\
         <dcterms:modified xsi:type=\"dcterms:W3CDTF\">{now}</dcterms:modified></cp:coreProperties>"
    );
    s
}

/// Metadata fields without a standard property.
pub fn custom(meta: &Meta) -> String {
    const STANDARD: [&str; 7] = ["title", "author", "keywords", "lang", "subject", "description", "category"];
    let mut s = String::new();
    for (i, (k, v)) in meta.iter().filter(|(k, _)| !STANDARD.contains(&k.as_str())).enumerate() {
        s += &format!(
            "<property fmtid=\"{{D5CDD505-2E9C-101B-9397-08002B2CF9AE}}\" pid=\"{}\" name=\"{}\">\
             <vt:lpwstr>{}</vt:lpwstr></property>",
            i + 2,
            escape(k),
            escape(&plain(v)),
        );
    }
    let open = format!(
        "{DECL}<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/custom-properties\" \
         xmlns:vt=\"http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes\""
    );
    if s.is_empty() {
        open + " />"
    } else {
        format!("{open}>{s}</Properties>")
    }
}

/// Text of a single value; lists and maps have none.
fn plain(v: &MetaValue) -> String {
    match v {
        MetaValue::MetaString(s) => s.clone(),
        MetaValue::MetaBool(b) => if *b { "True" } else { "False" }.into(),
        MetaValue::MetaInlines(i) => stringify(i),
        MetaValue::MetaBlocks(b) => blocks_text(b),
        MetaValue::MetaList(_) | MetaValue::MetaMap(_) => String::new(),
    }
}

/// All formatted text of a value; plain strings do not count.
fn formatted(v: &MetaValue) -> String {
    match v {
        MetaValue::MetaInlines(i) => stringify(i),
        MetaValue::MetaBlocks(b) => blocks_text(b),
        MetaValue::MetaList(l) => l.iter().map(formatted).collect(),
        MetaValue::MetaMap(m) => m.values().map(formatted).collect(),
        MetaValue::MetaString(_) | MetaValue::MetaBool(_) => String::new(),
    }
}

/// The text of all paragraphs, without separators.
fn blocks_text(blocks: &[Block]) -> String {
    let mut s = String::new();
    push_blocks(blocks, &mut s);
    s
}

fn push_blocks(blocks: &[Block], out: &mut String) {
    let items = |items: &[Vec<Block>], out: &mut String| items.iter().for_each(|i| push_blocks(i, out));
    for b in blocks {
        match b {
            Block::Plain(i) | Block::Para(i) | Block::Header(_, _, i) => out.push_str(&stringify(i)),
            Block::LineBlock(ls) => ls.iter().for_each(|l| out.push_str(&stringify(l))),
            Block::BlockQuote(bs) | Block::Div(_, bs) => push_blocks(bs, out),
            Block::BulletList(l) | Block::OrderedList(_, l) => items(l, out),
            Block::DefinitionList(l) => {
                for (t, ds) in l {
                    out.push_str(&stringify(t));
                    items(ds, out);
                }
            }
            Block::Figure(_, c, bs) => {
                push_blocks(&c.1, out);
                push_blocks(bs, out);
            }
            Block::Table(_, c, _, head, bodies, foot) => {
                push_blocks(&c.1, out);
                let bodies = bodies.iter().flat_map(|b| b.2.iter().chain(&b.3));
                for cell in head.1.iter().chain(bodies).chain(&foot.1).flat_map(|r| &r.1) {
                    push_blocks(&cell.4, out);
                }
            }
            Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
        }
    }
}
