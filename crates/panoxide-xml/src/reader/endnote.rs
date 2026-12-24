//! Reader for EndNote XML exports: every record becomes a CSL reference.

use panoxide_core::xml::{parse_document, Element};
use panoxide_core::ast::*;
use panoxide_core::builder::{text, trim_inlines};
use panoxide_core::{Env, Input, ReaderOptions, Result};
use std::collections::BTreeMap;

type Map = BTreeMap<String, MetaValue>;

/// Reads `endnotexml`.
pub fn read_endnotexml(input: &Input, opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let root = parse_document(&input.text(), opts, "EndNote references")?;
    let mut references = Vec::new();
    records(&root, &mut references);
    let cite_all = Citation {
        id: "*".to_string(),
        prefix: Vec::new(),
        suffix: Vec::new(),
        mode: CitationMode::NormalCitation,
        note_num: 0,
        hash: 0,
    };
    let nocite = vec![Inline::Cite(vec![cite_all], vec![Inline::Str("[@*]".to_string())])];
    let meta = Meta::from([
        ("nocite".to_string(), MetaValue::MetaInlines(nocite)),
        ("references".to_string(), MetaValue::MetaList(references)),
    ]);
    Ok(Pandoc::new(meta, Vec::new()))
}

fn records(e: &Element, out: &mut Vec<MetaValue>) {
    if e.is("record") {
        out.push(MetaValue::MetaMap(reference(e)));
    } else {
        e.elements().for_each(|c| records(c, out));
    }
}

fn reference(rec: &Element) -> Map {
    let mut map = Map::new();
    let mut set = |key: &str, val: MetaValue| map.insert(key.to_string(), val);
    let key = rec.children("foreign-keys").flat_map(|k| k.children("key")).next().or(rec.child("rec-number"));
    set("id", MetaValue::MetaString(key.map(|k| k.own_text().trim().to_string()).unwrap_or_default()));
    let kind = rec.child("ref-type").map_or("", |t| t.attr_or_empty("name"));
    set("type", MetaValue::MetaString(csl_type(kind).to_string()));
    for e in rec.elements() {
        match e.name.as_str() {
            "titles" => {
                for t in e.elements() {
                    match t.name.as_str() {
                        "title" => set("title", styled(t)),
                        "secondary-title" => set("container-title", styled(t)),
                        _ => None,
                    };
                }
            }
            "dates" => {
                let years: Vec<_> = e.children("year").map(|y| year(&y.text())).filter(|y| !y.is_empty()).collect();
                set("issued", MetaValue::MetaString(years.join("/")));
            }
            "abstract" | "isbn" | "number" | "pages" | "publisher" | "volume" => {
                set(&e.name, styled(e));
            }
            "orig-pub" => {
                set("original-publisher", styled(e));
            }
            "pub-location" => {
                set("publisher-place", styled(e));
            }
            _ => {}
        }
    }
    let authors: Vec<_> = rec
        .children("contributors")
        .flat_map(|c| c.children("authors"))
        .flat_map(|a| a.children("author"))
        .map(|a| MetaValue::MetaMap(name(&a.text())))
        .collect();
    if !authors.is_empty() {
        set("author", MetaValue::MetaList(authors));
    }
    map
}

fn styled(e: &Element) -> MetaValue {
    let mut v = text(&e.text());
    trim_inlines(&mut v);
    MetaValue::MetaInlines(v)
}

/// A year in EDTF notation, which counts BC years from 0; empty if it is not a number.
fn year(s: &str) -> String {
    let s = s.trim();
    let digits = s.strip_prefix('-').unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return String::new();
    }
    let n = digits.bytes().fold(0i64, |n, b| n.wrapping_mul(10).wrapping_add(i64::from(b - b'0')));
    match if s.starts_with('-') { n.wrapping_neg() } else { n } {
        0 => String::new(),
        -1 => "-001".to_string(),
        n if n > 9999 => format!("y{n}"),
        n if n < -10000 => format!("y{}", n.wrapping_add(1)),
        n if n < 0 => format!("-{:04}", -(n + 1)),
        n => format!("{n:04}"),
    }
}

/// Splits a personal name the way BibTeX does: `First von Last`,
/// `von Last, First` or `von Last, Jr, First`.
fn name(s: &str) -> Map {
    let parts: Vec<Vec<&str>> = s.split(',').map(|p| p.split_whitespace().collect()).collect();
    let capitalized = |w: &&str| w.starts_with(|c: char| c.is_uppercase() || matches!(c, 'ǅ' | 'ǈ' | 'ǋ' | 'ǲ'));
    let main = &parts[0][..];
    let (given, rest, suffix) = match parts.len() {
        1 => {
            let n = main.iter().take(main.len().saturating_sub(1)).take_while(|w| capitalized(w)).count();
            (&main[..n], &main[n..], &[][..])
        }
        2 => (&parts[1][..], main, &[][..]),
        _ => (&parts[2][..], main, &parts[1][..]),
    };
    let n = rest.iter().take(rest.len().saturating_sub(1)).take_while(|w| !capitalized(w)).count();
    [("family", &rest[n..]), ("given", given), ("dropping-particle", &rest[..n]), ("suffix", suffix)]
        .into_iter()
        .filter(|(_, words)| !words.is_empty())
        .map(|(key, words)| (key.to_string(), MetaValue::MetaString(words.join(" "))))
        .collect()
}

fn csl_type(endnote: &str) -> &'static str {
    match endnote {
        "Aggregated Database" | "Dataset" | "Online Database" => "dataset",
        "Ancient Text" | "Classical Work" => "classic",
        "Artwork" | "Audiovisual Material" | "Chart or Table" | "Figure" => "graphic",
        "Bill" | "Statute" => "legislation",
        "Blog" => "post-weblog",
        "Book" | "Dictionary" | "Edited Book" | "Electronic Book" | "Encyclopedia" => "book",
        "Book Section" | "Electronic Book Section" => "chapter",
        "Case" => "legal_case",
        "Conference Paper" | "Electronic Article" => "article",
        "Conference Proceedings" | "Serial" => "periodical",
        "Film or Broadcast" => "motion_picture",
        "Hearing" => "hearing",
        "Interview" => "interview",
        "Journal Article" => "article-journal",
        "Legal Rule or Regulation" => "regulation",
        "Magazine Article" => "article-magazine",
        "Manuscript" => "manuscript",
        "Map" => "map",
        "Music" => "musical_score",
        "Newspaper Article" => "article-newspaper",
        "Online Multimedia" | "Web Page" => "webpage",
        "Pamphlet" => "pamphlet",
        "Patent" => "patent",
        "Personal Communication" => "personal_communication",
        "Press Release" | "Report" => "report",
        "Standard" => "standard",
        "Thesis" => "thesis",
        "Unpublished Work" => "unpublished",
        _ => "document",
    }
}
