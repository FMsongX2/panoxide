//! Tables of contents.

use panoxide_core::ast::{Attr, Block, Inline, Target};

/// A section in a table of contents.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TocEntry {
    /// The heading as written in the document.
    pub title: Vec<Inline>,
    pub number: Option<String>,
    pub id: String,
    /// Link target, usually `#id`.
    pub path: String,
    pub level: i64,
    pub children: Vec<TocEntry>,
}

/// The table of contents of blocks prepared by
/// [`make_sections`](crate::make_sections). Sections of class `unlisted` are
/// left out with everything below them unless they are numbered.
pub fn toc_tree(sections: &[Block]) -> Vec<TocEntry> {
    let mut out = Vec::new();
    for mut b in sections {
        // Wrappers around a single section do not hide it.
        while let (None, Block::Div(_, inner)) = (as_section(b), b) {
            match inner.as_slice() {
                [only] => b = only,
                _ => break,
            }
        }
        let Some((Attr(id, ..), heading)) = as_section(b) else { continue };
        let Heading { level, attr: Attr(_, classes, kvs), title, contents } = heading;
        let number = kvs.iter().find(|(k, _)| k == "number").map(|(_, v)| v.clone());
        if number.is_none() && classes.iter().any(|c| c == "unlisted") {
            continue;
        }
        out.push(TocEntry {
            title: title.to_vec(),
            number,
            id: id.clone(),
            path: format!("#{id}"),
            level,
            children: toc_tree(contents),
        });
    }
    out
}

/// Heading of a section and what follows it.
pub(crate) struct Heading<'a> {
    pub level: i64,
    pub attr: &'a Attr,
    pub title: &'a [Inline],
    pub contents: &'a [Block],
}

/// The attributes and heading of a section made by `make_sections`.
pub(crate) fn as_section(b: &Block) -> Option<(&Attr, Heading<'_>)> {
    let Block::Div(section, bs) = b else { return None };
    match bs.split_first() {
        Some((Block::Header(level, attr, title), contents)) if section.1.iter().any(|c| c == "section") => {
            Some((section, Heading { level: *level, attr, title, contents }))
        }
        _ => None,
    }
}

/// Nested bullet lists of links to the entries up to level `depth`. The links
/// have the identifier `toc-id`; with `numbers`, they start with a `Span` of
/// class `toc-section-number`.
pub fn toc_to_list(entries: &[TocEntry], depth: i64, numbers: bool) -> Block {
    let mut items = Vec::new();
    for e in entries.iter().filter(|e| e.level <= depth) {
        let mut text = Vec::new();
        if let (true, Some(n)) = (numbers, &e.number) {
            let class = vec!["toc-section-number".to_string()];
            text.push(Inline::Span(Attr(String::new(), class, Vec::new()), vec![Inline::Str(n.clone())]));
            text.push(Inline::Space);
        }
        without_links(&e.title, &mut text);
        if !e.id.is_empty() {
            let attr = Attr(format!("toc-{}", e.id), Vec::new(), Vec::new());
            text = vec![Inline::Link(attr, text, Target(e.path.clone(), String::new()))];
        }
        let mut item = vec![Block::Plain(text)];
        match toc_to_list(&e.children, depth, numbers) {
            Block::BulletList(sub) if sub.is_empty() => {}
            list => item.push(list),
        }
        items.push(item);
    }
    Block::BulletList(items)
}

/// Copies inlines without footnotes; links are replaced by their text.
fn without_links(v: &[Inline], out: &mut Vec<Inline>) {
    let inner = |v: &[Inline]| {
        let mut out = Vec::with_capacity(v.len());
        without_links(v, &mut out);
        out
    };
    for i in v {
        out.push(match i {
            Inline::Note(_) => continue,
            Inline::Link(_, v, _) => {
                without_links(v, out);
                continue;
            }
            Inline::Emph(v) => Inline::Emph(inner(v)),
            Inline::Underline(v) => Inline::Underline(inner(v)),
            Inline::Strong(v) => Inline::Strong(inner(v)),
            Inline::Strikeout(v) => Inline::Strikeout(inner(v)),
            Inline::Superscript(v) => Inline::Superscript(inner(v)),
            Inline::Subscript(v) => Inline::Subscript(inner(v)),
            Inline::SmallCaps(v) => Inline::SmallCaps(inner(v)),
            Inline::Quoted(q, v) => Inline::Quoted(*q, inner(v)),
            Inline::Cite(c, v) => Inline::Cite(c.clone(), inner(v)),
            Inline::Image(a, v, t) => Inline::Image(a.clone(), inner(v), t.clone()),
            Inline::Span(a, v) => Inline::Span(a.clone(), inner(v)),
            i => i.clone(),
        });
    }
}
