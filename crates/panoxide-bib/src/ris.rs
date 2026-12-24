//! RIS files: records of lines with a two-letter tag, from `TY` to `ER`.

use crate::bibtex::names::parse_plain_name;
use crate::bibtex::parse::Source;
use crate::inlines::Inlines;
use crate::model::{raw_date_edtf, Date, Name, Reference, Val};
use panoxide_core::ast::Inline;
use panoxide_core::Result;
use std::collections::HashMap;

/// The variable of a tag whose first value counts.
fn text_variable(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "TI" | "T1" | "CT" => "title",
        "BT" | "JF" | "JO" | "T2" => "container-title",
        "AB" => "abstract",
        "DO" => "DOI",
        "ET" => "edition",
        "IS" => "issue",
        "LA" => "language",
        "LK" | "UR" => "url",
        "NV" => "number-of-volumes",
        "PB" => "publisher",
        "PP" => "publisher-place",
        "SN" => "ISSN",
        "VL" => "volume",
        _ => return None,
    })
}

fn csl_type(t: &str) -> &'static str {
    match t {
        "ABST" | "EJOUR" | "SER" => "article",
        "ADVS" | "MPCT" => "motion-picture",
        "AGGR" | "DATA" | "DBASE" => "dataset",
        "ANCIENT" | "BOOK" | "CLSWK" | "DICT" | "EBOOK" | "EDBOOK" => "book",
        "ART" | "CHART" | "SLIDE" | "VIDEO" => "graphic",
        "BILL" | "UNBILL" => "bill",
        "BLOG" => "post-weblog",
        "CASE" | "LEGAL" => "legal_case",
        "CHAP" | "ECHAP" => "chapter",
        "COMP" => "program",
        "CONF" | "CPAPER" => "paper-conference",
        "CTLG" => "catalog",
        "ENCYC" => "entry-encyclopedia",
        "EQUA" | "FIGURE" => "figure",
        "GEN" => "entry",
        "GOVDOC" | "HEAR" | "RPRT" | "STAND" => "report",
        "ICOMM" | "PCOMM" => "personal_communication",
        "INPR" | "JFULL" | "JOUR" => "article-journal",
        "MANSCPT" => "manuscript",
        "MAP" => "map",
        "MGZN" => "article-magazine",
        "MULTI" | "WEB" => "webpage",
        "MUSIC" | "SOUND" => "musical_score",
        "NEWS" => "article-newspaper",
        "PAMP" => "pamphlet",
        "PAT" => "patent",
        "STAT" => "legislation",
        "THES" => "thesis",
        "UNPB" => "unpublished",
        _ => "misc",
    }
}

type Record<'a> = Vec<(&'a str, &'a str)>;

pub fn read(source: Source) -> Result<Vec<Reference<Inlines>>> {
    // How often an identifier was used.
    let mut used: HashMap<String, u32> = HashMap::new();
    let mut refs = Vec::new();
    for record in records(source)? {
        let mut r = reference(&record);
        let n = used.entry(r.id.clone()).or_insert(0);
        if *n > 0 {
            r.id.extend(char::from_u32('a' as u32 + *n - 1));
        }
        *n += 1;
        refs.push(r);
    }
    Ok(refs)
}

fn records(source: Source<'_>) -> Result<Vec<Record<'_>>> {
    let src = source.text;
    let mut records = Vec::new();
    let mut record = Record::new();
    let mut in_record = false;
    if src.trim().is_empty() {
        return Ok(records);
    }
    let start = src.len() - src.trim_start().len();
    if start > 0 {
        return Err(source.error(start, "expecting end of input\n"));
    }
    let mut pos = 0;
    while pos < src.len() {
        let line = src[pos..].lines().next().unwrap_or("");
        let end = pos + src[pos..].find('\n').map_or(src.len() - pos, |i| i + 1);
        if !in_record && line.trim().is_empty() {
            pos = end;
            continue;
        }
        let (tag, value) = match tagged(line) {
            Ok(l) => l,
            Err(0) if !in_record => {
                return Err(source.error(pos, "expecting white space or end of input\n"));
            }
            Err(i) => return Err(source.error(pos + i, "")),
        };
        pos = end;
        in_record = tag != "ER";
        if in_record {
            record.push((tag, value));
        } else {
            records.push(std::mem::take(&mut record));
        }
    }
    if in_record {
        return Err(source.error(src.len(), ""));
    }
    Ok(records)
}

/// Tag and value of a line, or where it is wrong.
fn tagged(line: &str) -> std::result::Result<(&str, &str), usize> {
    let is_tag = |c: &u8| c.is_ascii_uppercase() || c.is_ascii_digit();
    let n = line.bytes().take(2).take_while(is_tag).count();
    if n < 2 {
        return Err(n);
    }
    let rest = line[2..].trim_start_matches(' ');
    let dash = line.len() - rest.len();
    if dash == 2 || !rest.starts_with('-') {
        return Err(dash);
    }
    let value = &rest[1..];
    if !value.is_empty() && !value.starts_with(char::is_whitespace) {
        return Err(dash + 1);
    }
    Ok((&line[..2], value.trim()))
}

fn reference(record: &Record) -> Reference<Inlines> {
    let mut r = Reference::default();
    let mut names: [Vec<Name>; 2] = Default::default();
    let mut id = None;
    let mut key = String::new();
    for &(tag, value) in record {
        match tag {
            "TY" if r.type_.is_empty() => r.type_ = csl_type(value).to_string(),
            "ID" if !value.is_empty() => id = id.or(Some(value)),
            "AU" | "A1" => {
                if !names[0].is_empty() {
                    key.push('_');
                }
                key.push_str(value.split(|c: char| c.is_whitespace() || c == ',').next().unwrap_or(""));
                names[0].push(parse_plain_name(value));
            }
            "ED" | "A2" => names[1].push(parse_plain_name(value)),
            _ => {}
        }
    }
    let [authors, editors] = names;
    for (variable, names) in [("author", authors), ("editor", editors)] {
        if !names.is_empty() {
            r.insert(variable, Val::Names(names));
        }
    }

    let (mut page, mut keywords): (Option<String>, Vec<&str>) = (None, Vec::new());
    // The first of several lines wins, and page numbers are put together from the end.
    for &(tag, value) in record.iter().rev() {
        match tag {
            "SP" => page = Some(format!("{value}{}", page.unwrap_or_default())),
            "EP" => {
                page = Some(match page {
                    Some(p) => format!("{value}-{p}"),
                    None => format!("-{value}"),
                });
            }
            "KW" => keywords.push(value),
            "PY" | "Y1" => r.insert("issued", Val::Date(date(value))),
            _ => {
                if let Some(v) = text_variable(tag) {
                    r.insert(v, Val::Fancy(text(value)));
                }
            }
        }
    }
    if let Some(p) = page {
        r.insert("page", Val::Fancy(text(&p)));
    }
    if !keywords.is_empty() {
        r.insert("keyword", Val::Text(keywords.join(", ")));
    }
    for (_, year) in record.iter().filter(|(t, _)| matches!(*t, "PY" | "Y1")) {
        key.push('_');
        key.push_str(year);
    }
    r.id = id.map_or(key, str::to_string);
    r
}

fn date(s: &str) -> Date {
    match s.parse::<i64>() {
        Ok(year) => Date { parts: vec![vec![year]], ..Date::default() },
        Err(_) => raw_date_edtf(s)
            .filter(|_| s != "-")
            .unwrap_or_else(|| Date { literal: Some(s.to_string()), ..Date::default() }),
    }
}

fn text(s: &str) -> Inlines {
    let mut out = Inlines::new();
    for w in s.split_ascii_whitespace() {
        if !out.is_empty() {
            out.push(Inline::Space);
        }
        out.push(Inline::Str(w.to_string()));
    }
    out
}
