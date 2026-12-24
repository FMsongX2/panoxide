//! Citations inserted by reference managers.
//!
//! Zotero and Mendeley store CSL JSON in the field instruction, EndNote XML
//! in its own format. Both contain the data of the cited references.

use panoxide_bib::csljson::render_csl_json;
use panoxide_bib::meta::reference_to_meta;
use panoxide_bib::model::{reference_from_json, Reference, Val, Variable};
use panoxide_bib::output::Quotes;
use panoxide_core::ast::{Citation as Cited, CitationMode, Inline, MetaValue, Pandoc};
use panoxide_core::builder::text;
use panoxide_core::xml::{self, Element};
use panoxide_core::{Env, Input, ReaderOptions};
use serde_json::Value;

/// A citation field.
#[derive(Debug, Clone, PartialEq)]
pub struct Citation {
    pub cited: Vec<Cited>,
    /// Ids and metadata of the references that come with the citation.
    pub references: Vec<(String, MetaValue)>,
}

/// Locators precede the suffix, like in `, page 5 etc.`.
fn suffix(label: &str, locator: Option<&str>, suffix: &str) -> Vec<Inline> {
    let Some(locator) = locator else { return text(suffix) };
    let label = if label.is_empty() { String::new() } else { format!("{label} ") };
    text(&format!(", {label}{locator} {suffix}"))
}

impl Citation {
    /// From CSL JSON; `None` if it is not in the expected form.
    pub fn from_csl(json: &str) -> Option<Self> {
        let json: Value = serde_json::from_str(json.trim()).ok()?;
        let mut out = Citation { cited: Vec::new(), references: Vec::new() };
        for item in json.get("citationItems")?.as_array()? {
            let string = |key| match item.get(key) {
                None | Some(Value::Null) => Some(""),
                Some(v) => v.as_str(),
            };
            let flag = |key| match item.get(key) {
                None | Some(Value::Null) => Some(false),
                Some(v) => v.as_bool(),
            };
            let scalar = |key| match item.get(key) {
                None | Some(Value::Null) => Some(None),
                Some(Value::String(s)) => Some(Some(s.clone())),
                Some(Value::Number(n)) => Some(Some(n.to_string())),
                Some(_) => None,
            };
            let id = scalar("id")??;
            let mode = match (flag("author-only")?, flag("suppress-author")?) {
                (_, true) => CitationMode::SuppressAuthor,
                (true, _) => CitationMode::AuthorInText,
                _ => CitationMode::NormalCitation,
            };
            out.cited.push(Cited {
                id: id.clone(),
                prefix: text(string("prefix")?),
                suffix: suffix(string("label")?, scalar("locator")?.as_deref(), string("suffix")?),
                mode,
                note_num: 0,
                hash: 0,
            });
            if let Some(data) = item.get("itemData").filter(|d| !d.is_null()) {
                let reference = csl_reference(&id, data)?;
                out.references.push((id, reference));
            }
        }
        Some(out)
    }

    /// From EndNote's XML; the error is a description for a warning.
    pub fn from_endnote(source: &str) -> Result<Option<Self>, String> {
        let root = xml::parse(source.trim()).map_err(|e| e.trim_start_matches("Invalid XML:\n").to_string())?;
        let mut out = Citation { cited: Vec::new(), references: Vec::new() };
        for cite in root.children("Cite").filter(|c| c.elements().next().is_some()) {
            let get = |name| cite.child(name).map(Element::text);
            let record = cite.child("record");
            let id = record.and_then(|r| r.child("rec-number")).map(Element::text).unwrap_or_default();
            out.cited.push(Cited {
                id: id.clone(),
                prefix: text(&get("Prefix").unwrap_or_default()),
                suffix: suffix("", get("Pages").as_deref(), &get("Suffix").unwrap_or_default()),
                mode: CitationMode::NormalCitation,
                note_num: 0,
                hash: 0,
            });
            if let Some(reference) = record.and_then(endnote_reference) {
                out.references.push((id, reference));
            }
        }
        Ok(Some(out).filter(|c| !c.cited.is_empty()))
    }
}

/// Pandoc does not interpret the markup in the fields of these references.
fn csl_reference(id: &str, data: &Value) -> Option<MetaValue> {
    let Reference { type_, vars, .. } = reference_from_json(data).ok()?;
    let source = |k: &Variable| {
        let fields = data.as_object()?.iter();
        let is_short_title = |name: &str| ["shorttitle", "journalabbreviation"].contains(&name);
        fields
            .filter(|(name, _)| {
                let name = Variable::new(name);
                name == *k || k.is("container-title-short") && is_short_title(name.key())
            })
            // The last one counts, in the order of the lower case names.
            .max_by_key(|(name, _)| name.to_lowercase())?
            .1
            .as_str()
    };
    let quotes = Quotes { outer: ("\"".into(), "\"".into()), inner: ("'".into(), "'".into()) };
    let vars = vars
        .into_iter()
        .map(|(k, v)| {
            let v = match v {
                Val::Fancy(x) => Val::Fancy(match source(&k) {
                    Some(raw) => text(raw),
                    // From the note, where Zotero users add fields.
                    None => text(&render_csl_json(false, &quotes, &x)),
                }),
                Val::Text(s) => Val::Text(s),
                Val::Num(n) => Val::Num(n),
                Val::Names(n) => Val::Names(n),
                Val::Date(d) => Val::Date(d),
                Val::Substituted => Val::Substituted,
            };
            (k, v)
        })
        .collect();
    Some(reference_to_meta(Reference { id: id.to_string(), type_, vars }))
}

/// The metadata of an EndNote record, as the `endnotexml` reader gives it.
fn endnote_reference(record: &Element) -> Option<MetaValue> {
    let source = Input::Text(format!("<xml><records>{}</records></xml>", record.to_xml()));
    let Pandoc { mut meta, .. } =
        panoxide_xml::read_endnotexml(&source, &ReaderOptions::default(), &mut Env::default()).ok()?;
    match meta.remove("references")? {
        MetaValue::MetaList(l) => l.into_iter().next(),
        _ => None,
    }
}
