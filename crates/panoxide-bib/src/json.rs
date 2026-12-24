//! The `csljson` reader and writer.

use crate::csljson::render_csl_json;
use crate::inlines::Inlines;
use crate::meta::*;
use crate::model::*;
use crate::output::Quotes;
use panoxide_core::ast::*;
use panoxide_core::{Error, Result};
use serde_json::{json, Map, Value};

/// References in a CSL JSON array, or in the `items` of an object.
pub fn read(text: &str) -> Result<Vec<Reference<Inlines>>> {
    let fail = |e: String| Error::Parse(format!("Error in {e}"));
    let v: Value = serde_json::from_str(text).map_err(|e| Error::Parse(e.to_string()))?;
    let items = match &v {
        Value::Array(a) => a,
        Value::Object(o) => match o.get("items") {
            Some(Value::Array(a)) => a,
            Some(v) => return mismatch(LIST, v).map_err(|e| fail(format!("$.items: {}", e.message))),
            None => return Err(fail("$: key \"items\" not found".into())),
        },
        _ => return Err(Error::Parse("expecting Object or Array".into())),
    };
    items
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let r = reference_from_json(v).map_err(|e| fail(format!("$[{i}]{}: {}", e.path, e.message)))?;
            Ok(r.map(csl_json_to_inlines))
        })
        .collect()
}

pub fn write(doc: &Pandoc) -> String {
    let refs = doc.meta.get("references").map(references_from_meta).unwrap_or_default();
    let quotes = Quotes::default();
    let json: Vec<Value> = refs.iter().map(|r| reference_to_json(r, &quotes)).collect();
    let mut out = serde_json::to_string_pretty(&json).expect("JSON values can be serialized");
    out.push('\n');
    out
}

fn reference_to_json(r: &Reference<Inlines>, quotes: &Quotes) -> Value {
    let mut map = Map::new();
    for (k, v) in &r.vars {
        let v = match v {
            Val::Text(t) => json!(t),
            Val::Fancy(x) => json!(render_csl_json(false, quotes, &inlines_to_csl_json(x, MathMarkup::Delimited))),
            Val::Num(n) => json!(n),
            Val::Names(ns) => ns.iter().map(name_to_json).collect(),
            Val::Date(d) => date_to_json(d),
            Val::Substituted => Value::Null,
        };
        map.insert(key(k), v);
    }
    map.insert("id".into(), json!(r.id));
    map.insert("type".into(), json!(r.type_));
    sorted(map)
}

/// Objects are written with their keys in order.
fn sorted(map: Map<String, Value>) -> Value {
    let mut entries: Vec<_> = map.into_iter().collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Value::Object(entries.into_iter().collect())
}

fn name_to_json(n: &Name) -> Value {
    let mut map = Map::new();
    for (k, v) in [
        ("family", &n.family),
        ("given", &n.given),
        ("dropping-particle", &n.dropping_particle),
        ("non-dropping-particle", &n.non_dropping_particle),
        ("suffix", &n.suffix),
        ("literal", &n.literal),
    ] {
        if let Some(v) = v {
            map.insert(k.into(), json!(v));
        }
    }
    for (k, v) in [("comma-suffix", n.comma_suffix), ("static-ordering", n.static_ordering)] {
        if v {
            map.insert(k.into(), json!(true));
        }
    }
    sorted(map)
}

fn date_to_json(d: &Date) -> Value {
    let mut map = Map::new();
    if d.circa {
        map.insert("circa".into(), json!(true));
    }
    map.insert("date-parts".into(), json!(d.parts));
    if let Some(l) = &d.literal {
        map.insert("literal".into(), json!(l));
    }
    if let Some(s) = d.season {
        map.insert("season".into(), json!(s));
    }
    Value::Object(map)
}

/// The usual spelling of a variable in CSL JSON.
fn key(v: &Variable) -> String {
    match v.key() {
        k @ ("doi" | "isbn" | "issn" | "pmcid" | "pmid" | "url") => k.to_uppercase(),
        _ if variable_type(v) == VariableType::Unknown => v.as_str().to_string(),
        k => k.to_string(),
    }
}
