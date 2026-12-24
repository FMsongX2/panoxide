//! Document metadata from `article-meta` and `book-meta`.

use super::super::common::read_int;
use super::Reader;
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, text, trim_inlines};
use panoxide_core::xml::Element;
use std::collections::BTreeMap;

const ALI_NAMESPACE: &str = "http://www.niso.org/schemas/ali/1.0/";

fn descendant<'e>(e: &'e Element, name: &str) -> Option<&'e Element> {
    e.find(&|c| c.is(name))
}

/// The outermost descendants for which `wanted` holds.
fn descendants<'e>(e: &'e Element, wanted: &dyn Fn(&Element) -> bool, out: &mut Vec<&'e Element>) {
    for c in e.elements() {
        match wanted(c) {
            true => out.push(c),
            false => descendants(c, wanted, out),
        }
    }
}

impl<'a> Reader<'a> {
    pub(super) fn metadata(&mut self, e: &'a Element) {
        self.resolve_notes = false;
        let (titles, name) = match self.in_book {
            true => (descendant(e, "book-title-group"), "book-title"),
            false => (Some(e), "article-title"),
        };
        let title = titles.and_then(|g| descendant(g, name));
        if let Some(t) = title {
            let title = self.trimmed_inlines(&t.nodes);
            if !title.is_empty() {
                self.set("title", MetaValue::MetaInlines(title));
            }
        }
        if let Some(t) = titles.and_then(|g| descendant(g, "subtitle")) {
            let mut subtitle = vec![Inline::Str(":".to_string()), Inline::Space];
            append_inlines(&mut subtitle, self.trimmed_inlines(&t.nodes));
            self.set("subtitle", MetaValue::MetaInlines(subtitle));
        }
        self.authors(e);
        let affiliations: Vec<_> =
            e.children("aff").map(|a| MetaValue::MetaInlines(self.trimmed_inlines(&a.nodes))).collect();
        if !affiliations.is_empty() {
            self.set("institute", MetaValue::MetaList(affiliations));
        }
        if let Some(d) = descendant(e, "pub-date") {
            self.set("date", MetaValue::MetaInlines(publication_date(d)));
        }
        if let Some(a) = descendant(e, "abstract") {
            let blocks = self.blocks(&a.nodes);
            self.set("abstract", MetaValue::MetaBlocks(blocks));
        }
        self.resolve_notes = true;

        let string = |e: &'a Element| MetaValue::MetaString(e.own_text());
        let mut copyright = BTreeMap::new();
        for (key, name) in
            [("statement", "copyright-statement"), ("year", "copyright-year"), ("holder", "copyright-holder")]
        {
            if let Some(c) = descendant(e, name) {
                copyright.insert(key.to_string(), string(c));
            }
        }
        self.set_map("copyright", copyright);
        let mut license = BTreeMap::new();
        if let Some(l) = descendant(e, "license") {
            if let Some(kind) = l.attr("license-type") {
                license.insert("type".to_string(), MetaValue::MetaString(kind.to_string()));
            }
            if let Some(p) = descendant(l, "license-p") {
                license.insert("text".to_string(), string(p));
            }
            if let Some(r) = l.find(&|c| c.is("license_ref") && c.ns.as_deref() == Some(ALI_NAMESPACE)) {
                license.insert("link".to_string(), string(r));
            }
        }
        self.set_map("license", license);
    }

    fn set(&mut self, key: &str, value: MetaValue) {
        self.meta.insert(key.to_string(), value);
    }

    fn set_map(&mut self, key: &str, map: BTreeMap<String, MetaValue>) {
        if !map.is_empty() {
            self.set(key, MetaValue::MetaMap(map));
        }
    }

    /// Authors; notes about all of them are appended to the last one.
    fn authors(&mut self, e: &'a Element) {
        let mut groups = vec![e];
        if self.in_book {
            groups.clear();
            descendants(e, &|c| c.is("contrib-group"), &mut groups);
        }
        let is_author = |c: &Element| c.is("contrib") && c.attr("contrib-type") == Some("author");
        let mut contributors = Vec::new();
        groups.into_iter().for_each(|g| descendants(g, &is_author, &mut contributors));
        let mut authors: Vec<_> = contributors.into_iter().map(|c| self.author(c)).collect();
        let mut notes = Vec::new();
        descendants(e, &|c| c.is("author-notes"), &mut notes);
        for n in notes {
            let note = self.trimmed_inlines(&n.nodes);
            if let Some(last) = authors.last_mut() {
                append_inlines(last, note);
            }
        }
        if !authors.is_empty() {
            self.set("author", MetaValue::MetaList(authors.into_iter().map(MetaValue::MetaInlines).collect()));
        }
    }

    fn author(&mut self, contributor: &'a Element) -> Vec<Inline> {
        let mut out = Vec::new();
        for part in ["given-names", "surname"].iter().filter_map(|name| descendant(contributor, name)) {
            if !out.is_empty() {
                push_inline(&mut out, Inline::Space);
            }
            append_inlines(&mut out, self.trimmed_inlines(&part.nodes));
        }
        trim_inlines(&mut out);
        out
    }
}

fn publication_date(d: &Element) -> Vec<Inline> {
    if let Some(iso) = d.attr("iso-8601-date") {
        return text(iso);
    }
    let part = |name| descendant(d, name).and_then(|p| read_int(&p.own_text()));
    let date = match (part("year"), part("month"), part("day")) {
        (Some(y), None, None) => format!("{y:04}"),
        (Some(y), Some(m), None) => format!("{y:04}-{m:02}"),
        (Some(y), Some(m), Some(d)) => format!("{y:04}-{m:02}-{d:02}"),
        (None, ..) => descendant(d, "string-date").map(Element::own_text).unwrap_or_default(),
        _ => String::new(),
    };
    text(&date)
}
