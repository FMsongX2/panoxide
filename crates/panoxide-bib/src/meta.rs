//! References as document metadata, the form in which readers return them.

use crate::csljson::{CslFmt, CslJson, CslNode};
use crate::inlines::{children, Inlines};
use crate::model::*;
use crate::output::{CiteprocOutput, FontWeight};
use crate::unicode::read_int;
use panoxide_core::ast::*;
use panoxide_core::builder::append_inlines;
use panoxide_core::util::{blocks_to_inlines, stringify};
use std::collections::BTreeMap;

/// How pandoc interprets a metadata field; newer CSL name variables are not known to it.
fn field_type(v: &Variable) -> VariableType {
    match variable_type(v) {
        VariableType::Name
            if !matches!(
                v.key(),
                "author"
                    | "collection-editor"
                    | "composer"
                    | "container-author"
                    | "director"
                    | "editor"
                    | "editorial-director"
                    | "illustrator"
                    | "interviewer"
                    | "original-author"
                    | "recipient"
                    | "reviewed-author"
                    | "translator"
            ) =>
        {
            VariableType::Unknown
        }
        VariableType::Date if v.is("available-date") => VariableType::Unknown,
        t => t,
    }
}

// ---------------------------------------------------------------- reading metadata

/// All references in a `references` metadata field. Entries without an id are skipped.
pub fn references_from_meta(m: &MetaValue) -> Vec<Reference<Inlines>> {
    match m {
        MetaValue::MetaList(l) => l.iter().filter_map(reference_from_meta).collect(),
        _ => Vec::new(),
    }
}

pub fn reference_from_meta(m: &MetaValue) -> Option<Reference<Inlines>> {
    let MetaValue::MetaMap(map) = m else { return None };
    let id = meta_text(map.get("id")?)?;
    let type_ = map.get("type").and_then(meta_text).unwrap_or_default();
    let mut r = Reference { id, type_, vars: BTreeMap::new() };
    for (k, v) in map {
        if k == "id" || k == "type" {
            continue;
        }
        let k = Variable::new(k);
        let val = match field_type(&k) {
            VariableType::Name => Val::Names(names_from_meta(v)),
            VariableType::Date => Val::Date(date_from_meta(v)),
            _ => match v {
                MetaValue::MetaString(s) => Val::Text(s.clone()),
                v => Val::Fancy(meta_inlines(v)),
            },
        };
        r.set(k, val);
    }
    Some(r)
}

/// Plain text of a scalar, or of a list joined with spaces.
pub fn meta_text(m: &MetaValue) -> Option<String> {
    match m {
        MetaValue::MetaString(s) => Some(s.clone()),
        MetaValue::MetaInlines(i) => Some(stringify(i)),
        MetaValue::MetaBlocks(b) => Some(stringify(&blocks_to_inlines(b, &[Inline::LineBreak]))),
        MetaValue::MetaList(l) => Some(l.iter().filter_map(meta_text).collect::<Vec<_>>().join(" ")),
        MetaValue::MetaBool(_) | MetaValue::MetaMap(_) => None,
    }
}

fn meta_inlines(m: &MetaValue) -> Inlines {
    match m {
        MetaValue::MetaString(s) => vec![Inline::Str(s.clone())],
        MetaValue::MetaInlines(i) => i.clone(),
        MetaValue::MetaBlocks(b) => blocks_to_inlines(b, &[Inline::LineBreak]),
        MetaValue::MetaBool(b) => vec![Inline::Str(b.to_string())],
        MetaValue::MetaList(_) | MetaValue::MetaMap(_) => Vec::new(),
    }
}

fn meta_flag(m: &MetaValue) -> bool {
    match m {
        MetaValue::MetaBool(b) => *b,
        m => meta_text(m).is_some_and(|t| t == "true"),
    }
}

fn names_from_meta(m: &MetaValue) -> Vec<Name> {
    match m {
        MetaValue::MetaList(l) => l.iter().filter_map(name_from_meta).collect(),
        m => name_from_meta(m).into_iter().collect(),
    }
}

fn name_from_meta(m: &MetaValue) -> Option<Name> {
    let MetaValue::MetaMap(map) = m else {
        return Some(Name { literal: Some(meta_text(m)?), ..Default::default() });
    };
    let text = |k: &str| map.get(k).and_then(meta_text);
    Some(Name {
        family: text("family"),
        given: text("given"),
        dropping_particle: text("dropping-particle"),
        non_dropping_particle: text("non-dropping-particle"),
        suffix: text("suffix"),
        comma_suffix: map.get("comma-suffix").is_some_and(meta_flag),
        static_ordering: map.get("static-ordering").is_some_and(meta_flag),
        literal: text("literal"),
    })
}

fn meta_int(m: &MetaValue) -> Option<i64> {
    meta_text(m).and_then(|t| read_int(&t))
}

fn date_from_meta(m: &MetaValue) -> Date {
    let map = match m {
        MetaValue::MetaMap(map) => map,
        // Dates in the format of pandoc-citeproc.
        MetaValue::MetaList(l) => {
            let parts = l.iter().filter_map(|d| match d {
                MetaValue::MetaMap(map) => year_month_day(map),
                _ => None,
            });
            return Date { parts: parts.collect(), ..Default::default() };
        }
        m => return meta_text(m).and_then(|t| raw_date_edtf(&t)).unwrap_or_default(),
    };
    if let Some(raw) = map.get("raw") {
        return meta_text(raw).and_then(|t| raw_date_edtf(&t)).unwrap_or_default();
    }
    let parts = match map.get("date-parts") {
        Some(MetaValue::MetaList(ds)) => ds
            .iter()
            .filter_map(|d| match d {
                MetaValue::MetaList(xs) => Some(xs.iter().map(|x| meta_int(x).unwrap_or(0)).collect()),
                _ => None,
            })
            .collect(),
        Some(_) => Vec::new(),
        None => year_month_day(map).into_iter().collect(),
    };
    Date {
        parts,
        circa: map.get("circa").is_some_and(meta_flag),
        season: map.get("season").and_then(meta_int),
        literal: map.get("literal").and_then(meta_text),
    }
}

fn year_month_day(map: &BTreeMap<String, MetaValue>) -> Option<Vec<i64>> {
    let get = |k: &str| map.get(k).and_then(meta_int);
    let mut parts = vec![get("year")?];
    match (get("month"), get("season")) {
        (Some(m), _) => {
            parts.push(m);
            parts.extend(get("day"));
        }
        (None, Some(s)) => parts.push(s + 20),
        _ => {}
    }
    Some(parts)
}

// ---------------------------------------------------------------- writing metadata

fn string(s: &str) -> MetaValue {
    MetaValue::MetaString(s.to_string())
}

/// The metadata of a document made of references, all of them cited by `nocite`.
pub fn references_document(refs: Vec<Reference<Inlines>>) -> Pandoc {
    let all = Citation {
        id: "*".into(),
        prefix: vec![],
        suffix: vec![],
        mode: CitationMode::NormalCitation,
        note_num: 0,
        hash: 0,
    };
    let cite = Inline::Cite(vec![all], vec![Inline::Str("[@*]".into())]);
    let meta = [
        ("nocite".to_string(), MetaValue::MetaInlines(vec![cite])),
        ("references".to_string(), MetaValue::MetaList(refs.into_iter().map(reference_to_meta).collect())),
    ];
    Pandoc::new(meta.into(), Vec::new())
}

pub fn reference_to_meta(r: Reference<Inlines>) -> MetaValue {
    let mut map: BTreeMap<String, MetaValue> = r
        .vars
        .into_iter()
        .map(|(k, v)| {
            let v = match v {
                Val::Text(t) => MetaValue::MetaString(t),
                Val::Fancy(x) => MetaValue::MetaInlines(x),
                Val::Num(n) => MetaValue::MetaString(n.to_string()),
                Val::Names(ns) => MetaValue::MetaList(ns.iter().map(name_to_meta).collect()),
                Val::Date(d) => MetaValue::MetaString(date_to_edtf(&d)),
                Val::Substituted => MetaValue::MetaBool(false),
            };
            (k.as_str().to_string(), v)
        })
        .collect();
    map.insert("id".into(), string(&r.id));
    map.insert("type".into(), string(&r.type_));
    MetaValue::MetaMap(map)
}

fn name_to_meta(n: &Name) -> MetaValue {
    let mut map = BTreeMap::new();
    for (k, v) in [
        ("family", &n.family),
        ("given", &n.given),
        ("dropping-particle", &n.dropping_particle),
        ("non-dropping-particle", &n.non_dropping_particle),
        ("suffix", &n.suffix),
        ("literal", &n.literal),
    ] {
        if let Some(v) = v {
            map.insert(k.to_string(), string(v));
        }
    }
    for (k, v) in [("comma-suffix", n.comma_suffix), ("static-ordering", n.static_ordering)] {
        if v {
            map.insert(k.to_string(), MetaValue::MetaBool(true));
        }
    }
    MetaValue::MetaMap(map)
}

/// Extended Date/Time Format, which pandoc uses for dates in metadata.
fn date_to_edtf(d: &Date) -> String {
    let part = |p: &Vec<i64>| {
        let Some(&y) = p.first() else { return String::new() };
        if y == 0 && p.len() == 1 {
            return String::new();
        }
        // Years without a year 0, so 1 BC is -1 but 0000 in EDTF.
        let mut s = match y {
            // What pandoc writes instead of 0000.
            -1 => "-001".to_string(),
            y if y < 0 => format!("-{:04}", -y - 1),
            y => format!("{y:04}"),
        };
        if s.trim_start_matches('-').len() > 4 {
            s.insert(0, 'y');
        }
        for x in &p[1..] {
            s.push_str(&format!("-{x:02}"));
        }
        s
    };
    let mut s = match &d.literal {
        Some(l) => l.clone(),
        None => d.parts.iter().map(part).collect::<Vec<_>>().join("/"),
    };
    if d.circa {
        s.push('~');
    }
    s
}

// ---------------------------------------------------------------- CSL JSON markup

/// What [`inlines_to_csl_json`] does with elements CSL JSON has no markup for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MathMarkup {
    /// Formula with TeX delimiters.
    Delimited,
    /// Formula without delimiters.
    Bare,
}

pub fn inlines_to_csl_json(ils: &[Inline], math: MathMarkup) -> CslJson {
    let mut out = Vec::new();
    for i in ils {
        let fmt = match i {
            Inline::Str(t) => {
                out.push(CslNode::Text(t.clone()));
                continue;
            }
            Inline::Space | Inline::SoftBreak => {
                out.push(CslNode::Text(" ".into()));
                continue;
            }
            Inline::LineBreak => {
                out.push(CslNode::Text("\n".into()));
                continue;
            }
            Inline::Code(_, t) => {
                out.push(CslNode::Text(t.clone()));
                continue;
            }
            Inline::Math(t, x) => {
                let d = match (math, t) {
                    (MathMarkup::Bare, _) => "",
                    (_, MathType::InlineMath) => "$",
                    (_, MathType::DisplayMath) => "$$",
                };
                out.push(CslNode::Text(format!("{d}{x}{d}")));
                continue;
            }
            Inline::RawInline(..) | Inline::Note(_) => continue,
            Inline::Emph(_) => CslFmt::Italic,
            Inline::Strong(_) => CslFmt::Bold,
            Inline::Underline(_) => CslFmt::Underline,
            Inline::SmallCaps(_) => CslFmt::SmallCaps,
            Inline::Superscript(_) => CslFmt::Sup,
            Inline::Subscript(_) => CslFmt::Sub,
            Inline::Quoted(..) => CslFmt::Quoted,
            Inline::Span(a, _) if a.1.iter().any(|c| c == "nocase") => CslFmt::NoCase,
            Inline::Span(a, _) if a.1.iter().any(|c| c.starts_with("csl-")) => {
                let class = a.1.iter().find(|c| c.starts_with("csl-")).cloned().unwrap_or_default();
                CslFmt::Div(class)
            }
            i => {
                out.extend(inlines_to_csl_json(children(i).unwrap_or(&[]), math).0);
                continue;
            }
        };
        out.push(CslNode::Fmt(fmt, inlines_to_csl_json(children(i).unwrap_or(&[]), math)));
    }
    CslJson(out)
}

/// CSL JSON markup as pandoc inlines.
pub fn csl_json_to_inlines(x: CslJson) -> Inlines {
    let mut out = Inlines::new();
    for n in x.0 {
        let part = match n {
            CslNode::Text(t) => Inlines::from_text(&t),
            CslNode::Fmt(f, x) => {
                let x = csl_json_to_inlines(x);
                match f {
                    CslFmt::Quoted => vec![Inline::Quoted(QuoteType::DoubleQuote, x)],
                    CslFmt::Italic => vec![Inline::Emph(x)],
                    CslFmt::Bold => x.font_weight(FontWeight::Bold),
                    CslFmt::Underline => vec![Inline::Underline(x)],
                    CslFmt::SmallCaps => vec![Inline::SmallCaps(x)],
                    CslFmt::Sup => vec![Inline::Superscript(x)],
                    CslFmt::Sub => vec![Inline::Subscript(x)],
                    CslFmt::NoCase => vec![Inline::Span(crate::inlines::class_attr("nocase"), x)],
                    CslFmt::NoDecoration => vec![Inline::Span(crate::inlines::class_attr("nodecoration"), x)],
                    CslFmt::Normal | CslFmt::Baseline => x,
                    CslFmt::Div(c) => vec![Inline::Span(crate::inlines::class_attr(&format!("csl-{c}")), x)],
                    CslFmt::Link(u) => vec![Inline::Link(Attr::empty(), x, Target(u, String::new()))],
                }
            }
        };
        append_inlines(&mut out, part);
    }
    out
}
