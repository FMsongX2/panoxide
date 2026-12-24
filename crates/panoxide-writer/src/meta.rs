//! Title, authors and date of a document, and wording shared by writers.

use panoxide_core::ast::{Block, Inline, Meta, MetaValue};

/// A metadata value as inlines, if it is text: inlines, a string, or a single paragraph.
pub fn meta_inlines(v: Option<&MetaValue>) -> Vec<Inline> {
    match v {
        Some(MetaValue::MetaInlines(x)) => x.clone(),
        Some(MetaValue::MetaString(s)) => vec![Inline::Str(s.clone())],
        Some(MetaValue::MetaBlocks(b)) => match &b[..] {
            [Block::Plain(x) | Block::Para(x)] => x.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// The authors of a document as pandoc collects them for metadata: in a list,
/// first the values that are inlines, then single paragraphs, then strings.
/// An author outside of a list cannot be a paragraph.
pub fn authors(meta: &Meta) -> Vec<Vec<Inline>> {
    let (values, is_list) = match meta.get("author") {
        Some(MetaValue::MetaList(l)) => (&l[..], true),
        Some(v) => (std::slice::from_ref(v), false),
        None => return Vec::new(),
    };
    let mut out = Vec::with_capacity(values.len());
    let mut add = |wanted: fn(&MetaValue) -> bool| {
        out.extend(values.iter().filter(|v| wanted(v)).map(|v| meta_inlines(Some(v))));
    };
    add(|v| matches!(v, MetaValue::MetaInlines(_)));
    if is_list {
        add(|v| matches!(v, MetaValue::MetaBlocks(b) if matches!(b[..], [Block::Plain(_) | Block::Para(_)])));
    }
    add(|v| matches!(v, MetaValue::MetaString(_)));
    out
}

/// Whether the document has a title, an author or a date, so that a title
/// block or title page makes sense.
pub fn has_title_block(meta: &Meta) -> bool {
    let text = |v: &MetaValue| match v {
        MetaValue::MetaInlines(x) => !x.is_empty(),
        MetaValue::MetaString(_) => true,
        _ => false,
    };
    let author = match meta.get("author") {
        Some(MetaValue::MetaList(l)) => l.iter().any(text),
        a => a.is_some_and(text),
    };
    author || !meta_inlines(meta.get("title")).is_empty() || !meta_inlines(meta.get("date")).is_empty()
}

/// Warning for a formula that cannot be converted, with the parser's message if any.
pub fn math_warning(tex: &str, reason: &str) -> String {
    let mut msg = format!("Could not convert TeX math {tex}, rendering as TeX");
    if !reason.is_empty() {
        msg.push(':');
        for l in reason.lines() {
            msg.push_str("\n  ");
            msg.push_str(l);
        }
    }
    msg
}
