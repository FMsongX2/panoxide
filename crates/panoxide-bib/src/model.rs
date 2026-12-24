// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Types.
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Bibliographic references in the CSL data model and their CSL JSON encoding.

use crate::csljson::CslJson;
use crate::markup::parse_csl_json;
use crate::output::{CiteprocOutput, Quotes};
use crate::unicode::*;
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// Variable name, compared case-insensitively.
#[derive(Debug, Clone)]
pub struct Variable {
    name: String,
    /// Case-folded name; `None` when it equals `name`.
    folded: Option<String>,
}

impl Variable {
    pub fn new(name: &str) -> Self {
        let folded = fold_case(name);
        Variable { folded: (folded != name).then_some(folded), name: name.to_string() }
    }
    pub fn as_str(&self) -> &str {
        &self.name
    }
    pub fn key(&self) -> &str {
        self.folded.as_deref().unwrap_or(&self.name)
    }
    pub fn is(&self, lowercase_name: &str) -> bool {
        self.key() == lowercase_name
    }
}

impl From<&str> for Variable {
    fn from(s: &str) -> Self {
        Variable::new(s)
    }
}
impl PartialEq for Variable {
    fn eq(&self, o: &Self) -> bool {
        self.key() == o.key()
    }
}
impl Eq for Variable {}
impl PartialOrd for Variable {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Variable {
    fn cmp(&self, o: &Self) -> Ordering {
        self.key().cmp(o.key())
    }
}
/// Lets maps keyed by [`Variable`] be searched with a lowercase name.
impl std::borrow::Borrow<str> for Variable {
    fn borrow(&self) -> &str {
        self.key()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariableType {
    Date,
    Name,
    Number,
    /// Never contains markup (identifiers).
    String,
    Standard,
    Unknown,
}

pub fn variable_type(v: &Variable) -> VariableType {
    match v.key() {
        "accessed" | "available-date" | "container" | "event-date" | "issued" | "original-date" | "submitted" => {
            VariableType::Date
        }
        "author" | "chair" | "collection-editor" | "composer" | "compiler" | "container-author" | "contributor"
        | "curator" | "director" | "editor" | "editor-translator" | "editorial-director" | "executive-producer"
        | "guest" | "host" | "illustrator" | "interviewer" | "narrator" | "original-author" | "organizer"
        | "performer" | "producer" | "recipient" | "reviewed-author" | "script-writer" | "series-creator"
        | "translator" => VariableType::Name,
        "chapter-number"
        | "citation-number"
        | "collection-number"
        | "edition"
        | "first-reference-note-number"
        | "issue"
        | "locator"
        | "number"
        | "number-of-pages"
        | "number-of-volumes"
        | "page"
        | "page-first"
        | "part-number"
        | "printing-number"
        | "section"
        | "supplement-number"
        | "version"
        | "volume" => VariableType::Number,
        "doi" | "isbn" | "issn" | "pmid" | "pmcid" | "url" => VariableType::String,
        "abstract"
        | "annote"
        | "archive"
        | "archive_collection"
        | "archive_location"
        | "archive-place"
        | "authority"
        | "call-number"
        | "citation-key"
        | "citation-label"
        | "collection-title"
        | "container-title"
        | "container-title-short"
        | "dimensions"
        | "division"
        | "event"
        | "event-place"
        | "event-title"
        | "genre"
        | "jurisdiction"
        | "keyword"
        | "language"
        | "license"
        | "medium"
        | "note"
        | "original-publisher"
        | "original-publisher-place"
        | "original-title"
        | "part-title"
        | "publisher"
        | "publisher-place"
        | "references"
        | "reviewed-genre"
        | "reviewed-title"
        | "scale"
        | "source"
        | "status"
        | "title"
        | "title-short"
        | "volume-title"
        | "year-suffix" => VariableType::Standard,
        _ => VariableType::Unknown,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Name {
    pub family: Option<String>,
    pub given: Option<String>,
    pub dropping_particle: Option<String>,
    pub non_dropping_particle: Option<String>,
    pub suffix: Option<String>,
    pub comma_suffix: bool,
    pub static_ordering: bool,
    pub literal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Date {
    /// One or two dates of up to three components (year, month, day). A year 0 is an open end.
    pub parts: Vec<Vec<i64>>,
    pub circa: bool,
    pub season: Option<i64>,
    pub literal: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Val<O> {
    Text(String),
    Fancy(O),
    Num(i64),
    Names(Vec<Name>),
    Date(Date),
    /// Suppressed because it was used as a substitute.
    Substituted,
}

impl<O: CiteprocOutput> Val<O> {
    pub fn to_text(&self) -> Option<String> {
        match self {
            Val::Text(t) => Some(t.clone()),
            Val::Fancy(x) => Some(x.to_text()),
            Val::Num(n) => Some(n.to_string()),
            _ => None,
        }
    }
    pub fn is_nonempty(&self) -> bool {
        match self {
            Val::Text(t) => !t.is_empty(),
            Val::Fancy(x) => *x != O::default(),
            Val::Names(n) => !n.is_empty(),
            Val::Date(d) => !(d.parts.is_empty() && d.season.is_none() && d.literal.is_none()),
            Val::Num(_) | Val::Substituted => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reference<O> {
    pub id: String,
    pub type_: String,
    pub vars: BTreeMap<Variable, Val<O>>,
}

impl<O> Default for Reference<O> {
    fn default() -> Self {
        Reference { id: String::new(), type_: String::new(), vars: BTreeMap::new() }
    }
}

impl<O> Reference<O> {
    pub fn get(&self, lowercase_name: &str) -> Option<&Val<O>> {
        self.vars.get(lowercase_name)
    }
    pub fn insert(&mut self, name: &str, v: Val<O>) {
        self.set(Variable::new(name), v);
    }
    /// Sets a variable; the spelling of its name is replaced as well.
    pub fn set(&mut self, k: Variable, v: Val<O>) {
        self.vars.remove(&k);
        self.vars.insert(k, v);
    }
    /// Converts formatted values to another output type.
    pub fn map<P>(self, f: impl Fn(O) -> P) -> Reference<P> {
        let vars = self
            .vars
            .into_iter()
            .map(|(k, v)| {
                let v = match v {
                    Val::Text(t) => Val::Text(t),
                    Val::Fancy(x) => Val::Fancy(f(x)),
                    Val::Num(n) => Val::Num(n),
                    Val::Names(n) => Val::Names(n),
                    Val::Date(d) => Val::Date(d),
                    Val::Substituted => Val::Substituted,
                };
                (k, v)
            })
            .collect();
        Reference { id: self.id, type_: self.type_, vars }
    }
}

// ---------------------------------------------------------------- names

fn fix_apostrophe(s: &str) -> String {
    s.replace('\'', "’")
}

fn is_particle_punct(c: char) -> bool {
    matches!(c, '\'' | '’' | '-' | '\u{2013}' | '.')
}

fn is_particle(s: &str) -> bool {
    s.chars().all(|c| is_lower(c) || is_particle_punct(c))
}

fn unquote(s: &str) -> Option<&str> {
    if s == "\"" {
        return Some("");
    }
    s.strip_prefix('"')?.strip_suffix('"')
}

fn words(s: &str) -> Vec<&str> {
    s.split(is_space).filter(|w| !w.is_empty()).collect()
}

/// Splits suffixes and particles off unstructured given and family names.
pub fn extract_particles(mut n: Name) -> Name {
    if n.suffix.is_none() {
        if let Some(t) = n.given.take() {
            let t = match unquote(&t) {
                Some(q) => q.to_string(),
                None => match t.find(',') {
                    Some(i) if i > 0 => {
                        let b = &t[i..];
                        let suffix = match b.strip_prefix(",!") {
                            Some(s) => {
                                n.comma_suffix = true;
                                s
                            }
                            None => &b[1..],
                        };
                        n.suffix = Some(suffix.trim_matches(is_space).to_string());
                        t[..i].to_string()
                    }
                    _ => t,
                },
            };
            n.given = Some(t);
        }
    }
    if n.dropping_particle.is_none() {
        if let Some(t) = &n.given {
            let ws = words(t);
            let i = ws.iter().position(|w| is_particle(w)).unwrap_or(ws.len());
            if i > 0 && i < ws.len() && ws[i..].iter().all(|w| is_particle(w)) {
                n.dropping_particle = Some(ws[i..].join(" "));
                n.given = Some(ws[..i].join(" "));
            }
        }
    }
    if n.non_dropping_particle.is_none() {
        if let Some(t) = n.family.take() {
            if let Some(q) = unquote(&t) {
                n.family = Some(q.to_string());
                return n;
            }
            let ws = words(&t);
            let i = ws.iter().position(|w| !is_particle(w)).unwrap_or(ws.len());
            if i == 0 {
                let parts: Vec<&str> = t.split(is_particle_punct).collect();
                if let [x, y] = parts[..] {
                    if is_particle(x) {
                        n.non_dropping_particle = Some(t[..t.len() - y.len()].to_string());
                        n.family = Some(y.to_string());
                        return n;
                    }
                }
            } else if i < ws.len() {
                n.non_dropping_particle = Some(ws[..i].join(" "));
                n.family = Some(ws[i..].join(" "));
                return n;
            }
            n.family = Some(t);
        }
    }
    n
}

/// Name syntax of the `note` field: `Family || Given`.
fn parse_cheater_name(t: &str) -> Name {
    let mut parts = t.split("||");
    extract_particles(Name {
        family: parts.next().map(|s| s.trim_matches(is_space).to_string()),
        given: parts.next().map(|s| s.trim_matches(is_space).to_string()),
        ..Default::default()
    })
}

/// True for scripts written like Latin (family and given name separated by a space).
pub fn is_byzantine_name(n: &Name) -> bool {
    n.family.as_deref().is_some_and(|f| f.chars().any(is_byzantine_char))
}

fn is_byzantine_char(c: char) -> bool {
    c == '-'
        || c.is_ascii_alphanumeric()
        || matches!(c,
            '\u{0e01}'..='\u{0e5b}'
            | '\u{00c0}'..='\u{017f}'
            | '\u{0370}'..='\u{03ff}'
            | '\u{0400}'..='\u{052f}'
            | '\u{0590}'..='\u{05d4}'
            | '\u{05d6}'..='\u{05ff}'
            | '\u{1f00}'..='\u{1fff}'
            | '\u{0600}'..='\u{06ff}'
            | '\u{200c}'..='\u{200e}'
            | '\u{2018}'..='\u{2019}'
            | '\u{021a}'..='\u{021b}'
            | '\u{202a}'..='\u{202e}')
}

// ---------------------------------------------------------------- dates

/// Parses an EDTF date or range, falling back to older formats and finally to a literal.
pub fn raw_date(t: &str) -> Date {
    raw_date_edtf(t)
        .or_else(|| raw_date_old(t))
        .unwrap_or_else(|| Date { literal: Some(t.to_string()), ..Default::default() })
}

pub fn raw_date_edtf(t: &str) -> Option<Date> {
    let parts: Vec<&str> = t.split('/').collect();
    let expanded = match parts[..] {
        [x] if x.contains('u') => format!("{}/{}", x.replace('u', "0"), x.replace('u', "9")),
        [x, "open" | "unknown"] => format!("{x}/"),
        _ => t.to_string(),
    };
    let ranges: Vec<&str> = expanded.split('/').map(|s| s.trim_matches(is_space)).collect();
    let circa = ranges.iter().any(|r| r.ends_with('~'));
    let parts = ranges.iter().map(|r| iso_date_parts(r)).collect::<Option<Vec<_>>>()?;
    Some(Date { parts, circa, ..Default::default() })
}

fn iso_date_parts(t: &str) -> Option<Vec<i64>> {
    let (has_y, t) = t.strip_prefix('y').map_or((false, t), |r| (true, r));
    let (neg, t) = t.strip_prefix('-').map_or((false, t), |r| (true, r));
    let t = t.split(['~', '?', '%', 'T']).next().unwrap_or("");
    let year = |y: &str| {
        let n = y.chars().count();
        if n != 4 && !(has_y && n >= 4) {
            return None;
        }
        let y = read_int(y)?;
        // EDTF counts 0000 as 1 BC.
        Some(if neg {
            -y - 1
        } else if y == 0 {
            -1
        } else {
            y
        })
    };
    let two = |s: &str| if s.chars().count() == 2 { read_int(s) } else { None };
    let fields: Vec<&str> = t.split('-').collect();
    match fields[..] {
        [""] => Some(vec![0]),
        [y] => Some(vec![year(y)?]),
        [y, m] => Some(vec![year(y)?, two(m)?]),
        [y, m, d] => Some(vec![year(y)?, two(m)?, two(d)?]),
        _ => None,
    }
}

fn raw_date_old(raw: &str) -> Option<Date> {
    const MONTHS: [&str; 16] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec", "spr", "sum", "fal", "win",
    ];
    let month = |m: &str| {
        read_int(m).or_else(|| {
            let key: String = m.chars().take(3).flat_map(char::to_lowercase).collect();
            MONTHS.iter().position(|x| *x == key).map(|i| i as i64 + 1)
        })
    };
    let parts = raw
        .split('-')
        .map(|r| {
            let f: Vec<&str> = r.trim_matches(is_space).split([' ', '/', ',']).collect();
            match f[..] {
                [m, d, y] => Some(vec![read_int(y)?, month(m)?, read_int(d)?]),
                [m, y] => Some(vec![read_int(y)?, month(m)?]),
                [y] => Some(vec![read_int(y)?]),
                _ => None,
            }
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Date { parts, ..Default::default() })
}

// ---------------------------------------------------------------- CSL JSON

/// What is wrong with a value in CSL JSON, and where: `['date-parts'][0]`, `[0].family`.
#[derive(Debug, Default)]
pub struct JsonError {
    pub path: String,
    pub message: String,
}

impl JsonError {
    fn new(message: impl Into<String>) -> Self {
        JsonError { path: String::new(), message: message.into() }
    }
    fn at(self, place: impl std::fmt::Display) -> Self {
        JsonError { path: format!("{place}{}", self.path), ..self }
    }
}

type JsonResult<T> = Result<T, JsonError>;

// Types as they are named in messages.
const TEXT: &str = "parsing Text failed, expected String";
pub(crate) const LIST: &str = "parsing [] failed, expected Array";

pub(crate) fn mismatch<T>(expected: &str, v: &Value) -> JsonResult<T> {
    let kind = match v {
        Value::Null => "Null",
        Value::Bool(_) => "Boolean",
        Value::Number(_) => "Number",
        Value::String(_) => "String",
        Value::Array(_) => "Array",
        Value::Object(_) => "Object",
    };
    Err(JsonError::new(format!("{expected}, but encountered {kind}")))
}

pub fn json_int(v: &Value) -> Option<i64> {
    let n = v.as_number()?;
    n.as_i64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9e18).map(|f| f as i64))
}

fn read_string(v: &Value) -> JsonResult<String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Number(_) => match json_int(v) {
            Some(n) => Ok(n.to_string()),
            None => not_an_integer(v),
        },
        _ => mismatch("expected String or Number", v),
    }
}

fn as_bool(v: &Value) -> JsonResult<bool> {
    match v {
        Value::String(s) => Ok(s == "true"),
        Value::Bool(b) => Ok(*b),
        Value::Number(_) => Ok(json_int(v) == Some(1)),
        _ => mismatch("expected Bool", v),
    }
}

fn not_an_integer<T>(v: &Value) -> JsonResult<T> {
    let message = "parsing Int failed, value is either floating or will cause over or underflow";
    Err(JsonError::new(format!("{message} {v}")))
}

fn as_int(v: &Value) -> JsonResult<i64> {
    match v {
        Value::String(s) => read_int(s).ok_or_else(|| JsonError::new("not a number")),
        Value::Number(_) => json_int(v).map_or_else(|| not_an_integer(v), Ok),
        _ => mismatch("expected Number", v),
    }
}

pub fn name_from_json(v: &Value) -> JsonResult<Name> {
    let o = match v {
        Value::String(t) => return Ok(parse_cheater_name(t)),
        Value::Object(o) => o,
        _ => return mismatch("parsing Name failed, expected Object", v),
    };
    let text = |k: &str| match o.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(fix_apostrophe(s))),
        Some(v) => mismatch(TEXT, v).map_err(|e| e.at(format!(".{k}"))),
    };
    let flag = |k: &str| match o.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(v) => as_bool(v),
    };
    let strip = |s: Option<String>| s.map(|s| unquote(&s).map(String::from).unwrap_or(s));
    Ok(Name {
        family: strip(text("family")?),
        given: strip(text("given")?),
        dropping_particle: text("dropping-particle")?,
        non_dropping_particle: text("non-dropping-particle")?,
        suffix: text("suffix")?,
        comma_suffix: flag("comma-suffix")?,
        static_ordering: flag("static-ordering")?,
        literal: text("literal")?,
    })
}

pub fn date_from_json(v: &Value) -> JsonResult<Date> {
    let o = match v {
        Value::String(t) => return Ok(raw_date(t)),
        Value::Object(o) => o,
        _ => return mismatch("parsing Date failed, expected Object", v),
    };
    if let Some(Value::String(raw)) = o.get("raw") {
        return Ok(raw_date(raw));
    }
    let parts = match o.get("date-parts") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(ds)) => ds
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let part = match d {
                    Value::Array(xs) => xs.iter().filter(|x| x.as_str() != Some("")).map(as_int).collect(),
                    _ => mismatch(LIST, d),
                };
                part.map_err(|e: JsonError| e.at(format!("['date-parts'][{i}]")))
            })
            .collect::<JsonResult<Vec<_>>>()?,
        Some(v) => return mismatch(LIST, v).map_err(|e| e.at("['date-parts']")),
    };
    Ok(Date {
        parts,
        circa: o.get("circa").is_some_and(|v| as_bool(v).unwrap_or(false)),
        season: o.get("season").and_then(|v| as_int(v).ok()),
        literal: match o.get("literal") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(v) => return mismatch(TEXT, v).map_err(|e| e.at(".literal")),
        },
    })
}

fn markup(s: &str) -> CslJson {
    parse_csl_json(&Quotes::default(), None, s)
}

/// Reads a reference from a CSL JSON object.
pub fn reference_from_json(v: &Value) -> JsonResult<Reference<CslJson>> {
    let Value::Object(o) = v else { return mismatch("parsing Map failed, expected Object", v) };
    let mut fields: Vec<(Variable, &Value)> = o.iter().map(|(k, v)| (Variable::new(k), v)).collect();
    fields.sort_by(|a, b| a.0.cmp(&b.0));
    let mut r = Reference::default();
    for (k, v) in fields {
        set_field(&mut r, k, v)?;
    }
    Ok(r)
}

fn set_field(r: &mut Reference<CslJson>, k: Variable, v: &Value) -> JsonResult<()> {
    match k.key() {
        "id" => {
            r.id = read_string(v)?;
            return Ok(());
        }
        "type" => {
            r.type_ = read_string(v)?;
            return Ok(());
        }
        // Names used by old versions of citeproc-js.
        "journalabbreviation" | "shorttitle" => return set_field(r, "container-title-short".into(), v),
        "note" => {
            let Value::String(t) = v else { return mismatch(TEXT, v) };
            let (kvs, rest) = parse_note(t);
            for (k, v) in consolidate_names(kvs) {
                if k.is("note") {
                    // A nested note would be parsed for fields again.
                    if let Value::String(s) = &v {
                        r.set(k, Val::Text(s.clone()));
                    }
                } else {
                    set_field(r, k, &v)?;
                }
            }
            if !rest.is_empty() {
                r.insert("note", Val::Text(rest.to_string()));
            }
            return Ok(());
        }
        _ => {}
    }
    let val = match variable_type(&k) {
        VariableType::String => Val::Text(read_string(v)?),
        VariableType::Standard => match v {
            Value::String(s) => Val::Fancy(markup(s)),
            _ => Val::Text(read_string(v)?),
        },
        VariableType::Number => match v {
            Value::String(s) => Val::Fancy(markup(s)),
            Value::Number(_) => Val::Num(as_int(v).or_else(|_| mismatch(TEXT, v))?),
            _ => return mismatch("expected String or Number", v),
        },
        VariableType::Date => Val::Date(date_from_json(v)?),
        VariableType::Name => match v {
            Value::Array(ns) => {
                let names = ns.iter().enumerate().map(|(i, n)| name_from_json(n).map_err(|e| e.at(format!("[{i}]"))));
                Val::Names(names.collect::<JsonResult<_>>()?)
            }
            _ => return mismatch(LIST, v),
        },
        VariableType::Unknown => match v {
            Value::String(s) => Val::Fancy(markup(s)),
            Value::Number(_) => Val::Text(read_string(v)?),
            _ => return Ok(()),
        },
    };
    r.set(k, val);
    Ok(())
}

/// Several lines for one name variable form a list of names.
fn consolidate_names(kvs: Vec<(Variable, String)>) -> Vec<(Variable, Value)> {
    let mut out: Vec<(Variable, Value)> = Vec::new();
    for (k, v) in kvs {
        if variable_type(&k) == VariableType::Name {
            if let Some((_, Value::Array(a))) = out.iter_mut().find(|(k2, _)| *k2 == k) {
                a.push(Value::String(v));
            } else {
                out.push((k, Value::Array(vec![Value::String(v)])));
            }
        } else {
            out.push((k, Value::String(v)));
        }
    }
    out
}

/// Splits `key: value` lines and `{:key: value}` fields off the start of a note.
fn parse_note(t: &str) -> (Vec<(Variable, String)>, &str) {
    fn field(s: &str) -> Option<(Variable, String, &str)> {
        let (braced, body) = match s.strip_prefix("{:") {
            Some(b) if parse(b, '}').is_some() => (true, b),
            _ => (false, s),
        };
        parse(body, if braced { '}' } else { '\n' })
    }
    fn parse(s: &str, end: char) -> Option<(Variable, String, &str)> {
        let n = s.find(|c| !(is_letter(c) || c == '-')).filter(|&n| n > 0)?;
        let val = s[n..].strip_prefix(':')?;
        let (val, rest) = match val.split_once(end) {
            Some(x) => x,
            None if end == '\n' => (val, ""),
            None => return None,
        };
        Some((Variable::new(&s[..n]), val.trim_matches(is_space).to_string(), rest))
    }
    let mut rest = t;
    let mut out = Vec::new();
    while let Some((k, v, r)) = field(rest) {
        out.push((k, v));
        rest = r;
    }
    (out, rest)
}
