//! Metadata of a book, from the document and `--epub-metadata`.

use super::relators::RELATORS;
use panoxide_core::ast::{Block, Inline, Meta, MetaValue};
use panoxide_core::util::stringify;
use panoxide_core::walk::Visitor;
use panoxide_core::xml::{Element, Node};
use panoxide_core::{time, WriterOptions};
use panoxide_writer::meta::{authors, meta_inlines};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Identifier {
    pub text: String,
    pub scheme: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Title {
    pub text: String,
    pub file_as: Option<String>,
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Creator {
    pub text: String,
    /// MARC relator code.
    pub role: Option<String>,
    pub file_as: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Date {
    pub text: String,
    pub event: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Subject {
    pub text: String,
    pub authority: Option<String>,
    pub term: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    pub identifiers: Vec<Identifier>,
    pub titles: Vec<Title>,
    pub dates: Vec<Date>,
    pub language: String,
    pub creators: Vec<Creator>,
    pub contributors: Vec<Creator>,
    pub subjects: Vec<Subject>,
    pub description: Option<String>,
    pub kind: Option<String>,
    pub format: Option<String>,
    pub publisher: Option<String>,
    pub source: Option<String>,
    pub relation: Option<String>,
    pub coverage: Option<String>,
    pub rights: Option<String>,
    pub collection: Option<String>,
    pub group_position: Option<String>,
    /// `ltr` or `rtl`.
    pub direction: Option<&'static str>,
    pub ibooks: Vec<(String, String)>,
    pub access_modes: Vec<String>,
    pub access_modes_sufficient: Vec<String>,
    pub accessibility_features: Vec<String>,
    pub accessibility_hazards: Vec<String>,
    pub accessibility_summary: Option<String>,
}

impl Metadata {
    /// Entries of `xml` come first; its single values win over those of the document.
    pub fn new(meta: &Meta, xml: &[Node], opts: &WriterOptions) -> Metadata {
        let mut m = Metadata::from_xml(xml);
        m.add_document(meta);
        if m.language.is_empty() {
            let variable = opts.variables.get("lang").and_then(|v| v.as_str()).filter(|l| !l.is_empty());
            m.language = variable.map_or_else(locale_language, str::to_string);
        }
        if m.dates.is_empty() {
            m.dates.push(Date { text: time::iso8601(time::timestamp()), event: None });
        }
        if m.identifiers.is_empty() {
            m.identifiers.push(Identifier { text: format!("urn:uuid:{}", random_uuid()), scheme: None });
        }
        m
    }

    fn from_xml(nodes: &[Node]) -> Metadata {
        let mut m = Metadata::default();
        for e in nodes.iter().filter_map(Node::elem) {
            let text = e.own_text();
            let once = |field: &mut Option<String>, text: String| {
                field.get_or_insert(text);
            };
            if e.prefix.is_none() && e.name == "meta" {
                if let Some(key) = e.attr("name").or(e.attr("property")).and_then(|n| n.strip_prefix("ibooks:")) {
                    m.ibooks.push((key.to_string(), text));
                }
                continue;
            }
            if e.prefix.as_deref() != Some("dc") {
                continue;
            }
            match e.name.as_str() {
                "identifier" => m.identifiers.push(Identifier { text, scheme: opf(e, "scheme") }),
                "title" => m.titles.push(Title { text, file_as: opf(e, "file-as"), kind: opf(e, "type") }),
                "date" => m.dates.push(Date { text, event: opf(e, "event") }),
                "language" if m.language.is_empty() => m.language = text,
                "creator" | "contributor" => {
                    let c = Creator {
                        text,
                        role: opf(e, "role").and_then(|r| relator(&r)),
                        file_as: opf(e, "file-as"),
                    };
                    if e.name == "creator" { &mut m.creators } else { &mut m.contributors }.push(c);
                }
                "subject" => {
                    m.subjects.push(Subject { text, authority: opf(e, "authority"), term: opf(e, "term") });
                }
                "description" => once(&mut m.description, text),
                "type" => once(&mut m.kind, text),
                "format" => once(&mut m.format, text),
                "publisher" => once(&mut m.publisher, text),
                "source" => once(&mut m.source, text),
                "relation" => once(&mut m.relation, text),
                "coverage" => once(&mut m.coverage, text),
                "rights" => once(&mut m.rights, text),
                _ => {}
            }
        }
        m
    }

    fn add_document(&mut self, meta: &Meta) {
        for v in entries(meta, "identifier") {
            self.identifiers.push(Identifier { text: item_text(v), scheme: field(v, "scheme") });
        }
        for v in entries(meta, "title") {
            self.titles.push(Title { text: item_text(v), file_as: field(v, "file-as"), kind: field(v, "type") });
        }
        for v in entries(meta, "date") {
            let text = normalize_date(&item_text(v)).unwrap_or_default();
            self.dates.push(Date { text, event: field(v, "event") });
        }
        if self.language.is_empty() {
            self.language = meta.get("language").or(meta.get("lang")).map(text).unwrap_or_default();
        }
        if self.creators.is_empty() {
            let author = |v: Vec<Inline>| Creator { text: stringify(&v), role: Some("aut".into()), file_as: None };
            self.creators.extend(authors(meta).into_iter().map(author));
        }
        let creator = |v: &MetaValue| Creator {
            text: item_text(v),
            role: field(v, "role").and_then(|r| relator(&r)),
            file_as: field(v, "file-as"),
        };
        self.creators.extend(entries(meta, "creator").iter().map(creator));
        self.contributors.extend(entries(meta, "contributor").iter().map(creator));
        for v in entries(meta, "subject") {
            self.subjects.push(Subject {
                text: item_text(v),
                authority: field(v, "authority"),
                term: field(v, "term"),
            });
        }
        let single = |field: &mut Option<String>, key: &str| {
            if field.is_none() {
                *field = meta.get(key).map(text);
            }
        };
        single(&mut self.description, "description");
        single(&mut self.kind, "type");
        single(&mut self.format, "format");
        single(&mut self.publisher, "publisher");
        single(&mut self.source, "source");
        single(&mut self.relation, "relation");
        single(&mut self.coverage, "coverage");
        single(&mut self.rights, "rights");
        single(&mut self.collection, "belongs-to-collection");
        single(&mut self.group_position, "group-position");
        single(&mut self.accessibility_summary, "accessibilitySummary");
        self.direction = match meta.get("page-progression-direction").map(|v| text(v).to_lowercase()).as_deref() {
            Some("ltr") => Some("ltr"),
            Some("rtl") => Some("rtl"),
            _ => None,
        };
        if let Some(MetaValue::MetaMap(ibooks)) = meta.get("ibooks") {
            self.ibooks.extend(ibooks.iter().map(|(k, v)| (k.clone(), text(v))));
        }
        let list = |key: &str, default: &[&str]| match meta.get(key) {
            Some(MetaValue::MetaList(l)) => l.iter().map(text).collect(),
            _ => default.iter().map(|s| s.to_string()).collect(),
        };
        self.access_modes = list("accessModes", &["textual"]);
        self.access_modes_sufficient = list("accessModeSufficient", &["textual"]);
        self.accessibility_features = list(
            "accessibilityFeatures",
            &["alternativeText", "readingOrder", "structuralNavigation", "tableOfContents"],
        );
        self.accessibility_hazards = list("accessibilityHazards", &["none"]);
    }
}

fn opf(e: &Element, name: &str) -> Option<String> {
    let found = e.attrs.iter().find(|a| a.name == name && a.prefix.as_deref() == Some("opf"));
    found.map(|a| a.value.clone())
}

fn entries<'a>(meta: &'a Meta, key: &str) -> &'a [MetaValue] {
    match meta.get(key) {
        Some(MetaValue::MetaList(l)) => l,
        Some(v) => std::slice::from_ref(v),
        None => &[],
    }
}

/// Text of a plain value; lists and maps have none.
pub fn text(v: &MetaValue) -> String {
    match v {
        MetaValue::MetaString(s) => s.clone(),
        MetaValue::MetaInlines(v) => stringify(v),
        MetaValue::MetaBlocks(v) => blocks_text(v),
        MetaValue::MetaBool(b) => b.to_string(),
        MetaValue::MetaList(_) | MetaValue::MetaMap(_) => String::new(),
    }
}

/// Text of all inlines in blocks, one after the other.
fn blocks_text(blocks: &[Block]) -> String {
    struct Text(String);
    impl Visitor for Text {
        fn inlines(&mut self, v: &mut Vec<Inline>) {
            self.0.push_str(&stringify(v));
        }
    }
    let mut text = Text(String::new());
    text.blocks(&mut blocks.to_vec());
    text.0
}

fn map(v: &MetaValue) -> Option<&BTreeMap<String, MetaValue>> {
    match v {
        MetaValue::MetaMap(m) => Some(m),
        _ => None,
    }
}

/// Text of a list item that may be a map with a `text` field.
fn item_text(v: &MetaValue) -> String {
    match map(v) {
        Some(m) => m.get("text").map(text).unwrap_or_default(),
        None => text(v),
    }
}

fn field(v: &MetaValue, key: &str) -> Option<String> {
    map(v)?.get(key).map(text)
}

/// The main title: all titles that are plain or marked as `main`.
pub fn main_title(meta: &Meta) -> Vec<Inline> {
    fn inlines(v: &MetaValue) -> Vec<Inline> {
        match v {
            MetaValue::MetaInlines(v) => v.clone(),
            MetaValue::MetaString(s) => vec![Inline::Str(s.clone())],
            _ => Vec::new(),
        }
    }
    match meta.get("title") {
        Some(MetaValue::MetaList(l)) => l
            .iter()
            .flat_map(|v| match map(v) {
                Some(m) if field(v, "type").as_deref() == Some("main") => {
                    m.get("text").map(inlines).unwrap_or_default()
                }
                Some(_) => Vec::new(),
                None => meta_inlines(Some(v)),
            })
            .collect(),
        v => meta_inlines(v),
    }
}

fn relator(role: &str) -> Option<String> {
    if RELATORS.iter().any(|(_, code)| *code == role) {
        return Some(role.to_string());
    }
    let term = role.trim().to_lowercase();
    RELATORS.binary_search_by(|(t, _)| (*t).cmp(term.as_str())).ok().map(|i| RELATORS[i].1.to_string())
}

/// Years and months stay as they are; other dates become `YYYY-MM-DD`.
fn normalize_date(s: &str) -> Option<String> {
    let s = s.trim();
    let digits = |s: &[u8]| s.iter().all(u8::is_ascii_digit);
    let partial = match s.as_bytes() {
        b @ [_, _, _, _] => digits(b),
        [year @ .., b'-', a, b] if year.len() == 4 => digits(year) && digits(&[*a, *b]),
        _ => false,
    };
    if partial {
        return Some(s.to_string());
    }
    time::normalize_date(s)
}

/// Language of the locale, like `en-US`.
fn locale_language() -> String {
    match std::env::var("LANG") {
        Ok(l) => l.split('.').next().unwrap_or_default().replace('_', "-"),
        Err(_) => "en-US".into(),
    }
}

/// A random UUID (version 4).
fn random_uuid() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let bits = || u128::from(RandomState::new().build_hasher().finish());
    let n = bits() << 64 | bits();
    let n = n & !(0xf << 76) & !(0x3 << 62) | 0x4 << 76 | 0x2 << 62;
    let hex = format!("{n:032x}");
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let n = |s| normalize_date(s).unwrap_or_default();
        assert_eq!(n("2020"), "2020");
        assert_eq!(n("2020-13"), "2020-13");
        assert_eq!(n("March  5, 2012"), "2012-03-05");
        assert_eq!(n("12é"), "");
    }

    #[test]
    fn relators() {
        assert!(RELATORS.is_sorted());
        assert_eq!(relator(" Editor ").as_deref(), Some("edt"));
        assert_eq!(relator("edt").as_deref(), Some("edt"));
        assert_eq!(relator("EDT"), None);
    }

    #[test]
    fn uuids_are_version_4() {
        let id = random_uuid();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"));
    }
}
