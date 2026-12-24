//! Fields entries get from others by `crossref` and `xdata`, with the default rules of biblatex
//! (appendix B of its manual).

use super::parse::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};

type Fields = BTreeMap<String, String>;

pub fn resolve(entries: &mut [Entry], biblatex: bool) {
    let by_key: HashMap<String, usize> = entries.iter().enumerate().map(|(i, e)| (e.key.clone(), i)).collect();
    let parents: Vec<Vec<usize>> = entries.iter().map(|e| parents(e, &by_key)).collect();
    let mut resolved = Vec::new();
    for (i, e) in entries.iter().enumerate().filter(|(i, _)| !parents[*i].is_empty()) {
        // All ancestors in the order of their importance, each with what it means for this entry.
        let mut fields = e.fields.clone();
        let mut seen = HashSet::from([i]);
        // Along with the names of fields that were in an entry on the way.
        let mut stack: Vec<(usize, HashSet<&str>)> = parents[i].iter().rev().map(|p| (*p, HashSet::new())).collect();
        while let Some((p, mut hidden)) = stack.pop() {
            if !seen.insert(p) {
                continue;
            }
            let parent = &entries[p];
            let new = if biblatex { inherited(parent, &e.kind) } else { parent.fields.clone() };
            for (name, value) in new {
                if !hidden.contains(name.as_str()) {
                    fields.entry(name).or_insert(value);
                }
            }
            hidden.extend(parent.fields.keys().map(String::as_str));
            stack.extend(parents[p].iter().rev().map(|p| (*p, hidden.clone())));
        }
        resolved.push((i, fields));
    }
    for (i, fields) in resolved {
        entries[i].fields = fields;
    }
}

/// Parent entries, the most important first.
fn parents(e: &Entry, by_key: &HashMap<String, usize>) -> Vec<usize> {
    let lists = ["xdata", "crossref"].iter().filter_map(|f| e.fields.get(*f));
    lists.flat_map(|l| l.rsplit(',')).filter_map(|k| by_key.get(k.trim()).copied()).collect()
}

const NOT_INHERITED: &[&str] = &[
    "crossref",
    "entryset",
    "entrysubtype",
    "execute",
    "ids",
    "label",
    "options",
    "presort",
    "related",
    "relatedoptions",
    "relatedstring",
    "relatedtype",
    "shorthand",
    "shorthandintro",
    "sortkey",
    "xdata",
    "xref",
];

const TITLES: &[&str] = &["title", "subtitle", "titleaddon"];

/// Fields of a parent under their names in the child.
fn inherited(parent: &Entry, child: &str) -> Fields {
    let fields = parent.fields.iter().filter(|(k, _)| !NOT_INHERITED.contains(&k.as_str()));
    let Some(titles) = titles_for(&parent.kind, child) else {
        return fields.map(|(k, v)| (k.clone(), v.clone())).collect();
    };
    let written = matches!(parent.kind.as_str(), "mvbook" | "book");
    let mut out = Fields::new();
    let mut renamed = Vec::new();
    for (name, value) in fields {
        let title = TITLES.iter().position(|t| t == name).and_then(|i| titles[i]);
        if let Some(new) = title {
            renamed.push((new, value));
        } else if !matches!(name.as_str(), "shorttitle" | "sorttitle" | "indextitle" | "indexsorttitle") {
            out.insert(name.clone(), value.clone());
        }
    }
    out.extend(renamed.into_iter().map(|(k, v)| (k.to_string(), v.clone())));
    if let (true, Some(author)) = (written, out.get("author").cloned()) {
        out.entry("bookauthor".into()).or_insert(author);
    }
    out
}

/// What the title fields of a parent become in a child, if anything else.
fn titles_for(parent: &str, child: &str) -> Option<[Option<&'static str>; 3]> {
    const MAIN: [Option<&str>; 3] = [Some("maintitle"), Some("mainsubtitle"), Some("maintitleaddon")];
    const BOOK: [Option<&str>; 3] = [Some("booktitle"), Some("booksubtitle"), Some("booktitleaddon")];
    const JOURNAL: [Option<&str>; 3] = [Some("journaltitle"), Some("journalsubtitle"), None];
    match (parent, child) {
        ("mvbook", "book" | "inbook" | "bookinbook" | "suppbook") => Some(MAIN),
        (
            "mvcollection" | "mvreference",
            "collection" | "reference" | "incollection" | "inreference" | "suppcollection",
        ) => Some(MAIN),
        ("mvproceedings", "proceedings" | "inproceedings") => Some(MAIN),
        ("book", "inbook" | "bookinbook" | "suppbook") => Some(BOOK),
        ("collection" | "reference", "incollection" | "inreference" | "suppcollection") => Some(BOOK),
        ("proceedings", "inproceedings") => Some(BOOK),
        ("periodical", "article" | "suppperiodical") => Some(JOURNAL),
        _ => None,
    }
}
