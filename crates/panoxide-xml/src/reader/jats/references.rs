//! Reference lists as CSL metadata.

use super::{reference_id, Reader};
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline};
use panoxide_core::xml::Element;
use std::collections::BTreeMap;

type Map = BTreeMap<String, MetaValue>;

impl<'a> Reader<'a> {
    /// Records the references and leaves a place for the bibliography.
    pub(super) fn reference_list(&mut self, e: &'a Element, out: &mut Vec<Block>) {
        let references = e.children("ref").map(|r| MetaValue::MetaMap(self.reference(r))).collect();
        self.meta.insert("references".to_string(), MetaValue::MetaList(references));
        if let Some(t) = e.child("title") {
            out.push(Block::Header(1, Attr::empty(), self.inlines(&t.nodes)));
        }
        out.push(Block::Div(Attr("refs".to_string(), Vec::new(), Vec::new()), Vec::new()));
    }

    fn reference(&mut self, r: &'a Element) -> Map {
        let mut map = Map::new();
        map.insert("id".to_string(), MetaValue::MetaString(reference_id(r.attr_or_empty("id"))));
        let Some(citation) = r.child("element-citation") else {
            return map;
        };
        let kind = match citation.attr_or_empty("publication-type") {
            "journal" => "article-journal",
            other => other,
        };
        map.insert("type".to_string(), MetaValue::MetaString(kind.to_string()));

        // Of repeated elements the last one counts.
        let last = |name| citation.children(name).next_back();
        let has_article = last("article-title").is_some();
        let fields = [
            ("article-title", "title"),
            ("source", if has_article { "container-title" } else { "title" }),
            ("volume", "volume"),
            ("issue", "issue"),
            ("publisher-name", "publisher"),
            ("publisher-loc", "publisher-place"),
            ("isbn", "ISBN"),
            ("issn", "ISSN"),
            ("uri", "url"),
        ];
        for (name, key) in fields {
            if let Some(f) = last(name) {
                map.insert(key.to_string(), MetaValue::MetaInlines(self.trimmed_inlines(&f.nodes)));
            }
        }
        if let Some(edition) = last("edition") {
            let digits = edition.own_text().chars().filter(char::is_ascii_digit).collect();
            map.insert("edition".to_string(), MetaValue::MetaString(digits));
        }
        if let Some(year) = last("year") {
            let issued = self.hyphenated(year, last("month"));
            map.insert("issued".to_string(), issued);
        }
        if let Some(first) = last("fpage") {
            let last_page = last("lpage");
            let key = if last_page.is_some() { "page" } else { "page-first" };
            map.insert(key.to_string(), self.hyphenated(first, last_page));
        }
        for id in citation.children("pub-id") {
            let key = match id.attr_or_empty("pub-id-type") {
                "doi" => "DOI",
                "pmid" => "PMID",
                _ => continue,
            };
            map.insert(key.to_string(), MetaValue::MetaString(id.own_text()));
        }
        for group in citation.children("person-group") {
            let names = group.children("name").map(|n| self.person(n)).collect();
            map.insert(group.attr_or_empty("person-group-type").to_string(), MetaValue::MetaList(names));
        }
        map
    }

    fn hyphenated(&mut self, first: &'a Element, second: Option<&'a Element>) -> MetaValue {
        let mut out = self.trimmed_inlines(&first.nodes);
        if let Some(s) = second {
            push_inline(&mut out, Inline::Str("-".to_string()));
            append_inlines(&mut out, self.trimmed_inlines(&s.nodes));
        }
        MetaValue::MetaInlines(out)
    }

    fn person(&mut self, name: &'a Element) -> MetaValue {
        let mut part = |tag: &str| {
            let nodes = name.child(tag).map_or(&[][..], |p| &p.nodes);
            MetaValue::MetaInlines(self.trimmed_inlines(nodes))
        };
        MetaValue::MetaMap(Map::from([
            ("given".to_string(), part("given-names")),
            ("family".to_string(), part("surname")),
        ]))
    }
}
