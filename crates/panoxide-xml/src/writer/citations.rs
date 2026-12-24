//! Entries of the list of references in JATS, marked up field by field.

use super::markup::{block_tag, escape, inline_tag};
use panoxide_bib::inlines::Inlines;
use panoxide_bib::model::{Date, Name, Reference, Val};
use panoxide_layout::{literal, vcat, Doc};

/// Writes a reference as `element-citation`.
pub(super) fn element_citation(reference: &Reference<Inlines>) -> Doc {
    let text = |variable: &str| reference.get(variable).and_then(Val::to_text);
    let field = |variable, tag| text(variable).map(|t| element(tag, &t));
    let id = |variable, kind: &'static str| {
        text(variable).map(|t| inline_tag("pub-id", &[("pub-id-type", kind.into())], literal(&escape(&t))))
    };
    // The title of a book is its source.
    let (title, source) = match reference.type_.as_str() {
        "book" => (None, field("title", "source")),
        _ => (field("title", "article-title"), field("container-title", "source")),
    };
    let pages = text("page").map(|p| {
        let (first, last) = p.split_once(is_dash).unwrap_or((&p, ""));
        element("fpage", first).above(element("lpage", last.trim_start_matches(is_dash)))
    });
    let fields = [
        names(reference, "author"),
        title,
        source,
        names(reference, "editor"),
        field("publisher", "publisher-name"),
        field("publisher-place", "publisher-loc"),
        date(reference, "issued"),
        date(reference, "accessed")
            .map(|d| inline_tag("date-in-citation", &[("content-type", "access-date".into())], d)),
        field("volume", "volume"),
        field("issue", "issue"),
        field("edition", "edition"),
        field("page-first", "fpage"),
        field("isbn", "isbn"),
        field("issn", "issn"),
        field("url", "uri"),
        id("doi", "doi"),
        id("pmid", "pmid"),
        pages,
    ];
    let kind = reference.type_.as_str();
    let attrs = if kind.is_empty() { vec![] } else { vec![("publication-type", kind.into())] };
    block_tag("element-citation", &attrs, vcat(fields.into_iter().flatten()))
}

fn is_dash(c: char) -> bool {
    matches!(c, '-' | '–')
}

fn element(tag: &str, text: &str) -> Doc {
    inline_tag(tag, &[], literal(&escape(text)))
}

fn names(reference: &Reference<Inlines>, variable: &'static str) -> Option<Doc> {
    let Val::Names(names) = reference.get(variable)? else { return None };
    let names = vcat(names.iter().map(name));
    Some(block_tag("person-group", &[("person-group-type", variable.into())], names))
}

fn name(n: &Name) -> Doc {
    if let (None, Some(whole)) = (&n.family, &n.literal) {
        return if whole == "others" { literal("<etal/>") } else { element("string-name", whole) };
    }
    let join = |a: Option<&str>, b: Option<&str>| [a, b].into_iter().flatten().collect::<Vec<_>>().join(" ");
    let mut parts = Vec::new();
    if let Some(family) = &n.family {
        parts.push(element("surname", &join(n.non_dropping_particle.as_deref(), Some(family))));
    }
    if let Some(given) = &n.given {
        parts.push(element("given-names", &join(Some(given), n.dropping_particle.as_deref())));
    }
    if let Some(suffix) = &n.suffix {
        parts.push(element("suffix", suffix));
    }
    if parts.is_empty() {
        return Doc::Empty;
    }
    inline_tag("name", &[], parts.into_iter().fold(Doc::Empty, |a, b| a + b))
}

/// The first day of a date.
fn date(reference: &Reference<Inlines>, variable: &str) -> Option<Doc> {
    let Val::Date(Date { parts, .. }) = reference.get(variable)? else { return None };
    let parts = parts.first()?.iter().zip([("year", 4), ("month", 2), ("day", 2)]);
    let mut iso = String::new();
    let parts: Vec<(&str, String)> = parts.map(|(n, (tag, width))| (tag, fixed_width(*n, width))).collect();
    for (_, digits) in &parts {
        if !iso.is_empty() {
            iso.push('-');
        }
        iso.push_str(digits);
    }
    let doc = parts.iter().map(|(tag, digits)| match *tag {
        "year" => inline_tag(tag, &[("iso-8601-date", iso.as_str().into())], literal(digits)),
        tag => element(tag, digits),
    });
    doc.reduce(|a, b| a + b)
}

/// The last `width` characters of a number, padded with zeros in front of the sign.
fn fixed_width(n: i64, width: usize) -> String {
    let digits = format!("{n:0>width$}", n = n.to_string());
    digits[digits.len() - width..].to_string()
}
