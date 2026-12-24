//! `--citeproc`: citations and bibliographies in documents.

mod locator;
mod notes;

use crate::locale::merge_locales;
use crate::style::parse_style;
use crate::types::{Citation as CslCitation, CitationItem, CitationItemType, CiteprocOptions, Str, Style};
use locator::{split_locator, LocatorTerms};
use notes::{InNotes, MakeNotes, NotePlacement};
use panoxide_bib::inlines::Inlines;
use panoxide_bib::lang::Lang;
use panoxide_bib::meta::{meta_text, references_from_meta};
use panoxide_bib::model::{raw_date_edtf, Reference, Val};
use panoxide_bib::output::CiteprocOutput;
use panoxide_bib::unicode::is_punctuation;
use panoxide_core::ast::*;
use panoxide_core::walk::{walk_block, walk_inline, walk_meta, Visitor};
use panoxide_core::{Env, Error, Result};
use std::collections::HashSet;
use std::path::Path;

/// The CSL style used without `--csl`.
pub const DEFAULT_STYLE: &str = include_str!("../../data/styles/chicago-author-date.csl");

/// Resolves citations and appends the bibliography, like `pandoc --citeproc`.
/// Reads `bibliography`, `references`, `csl`, `nocite`, `link-citations`, ... from the metadata.
pub fn process_citations(doc: &mut Pandoc, env: &mut Env) -> Result<()> {
    let mut style = load_style(&doc.meta, env)?;
    if let Some(path) = doc.meta.get("citation-abbreviations").and_then(meta_text) {
        style.abbreviations = Some(load_abbreviations(&path, env)?);
    }
    let lang = document_language(&doc.meta);
    let locale = merge_locales(lang.as_ref(), &style);
    if let Some(collation) = lang.as_ref().filter(|l| l.language == "zh").and_then(|l| l.unicode_keyword("co")) {
        return Err(Error::not_implemented(format!("collation {collation} for Chinese")));
    }

    let terms = LocatorTerms::new(&locale);
    let mut collector = Collector { terms: &terms, citations: Vec::new(), reset: false };
    walk_cites(doc, &mut collector);
    let citations = collector.citations;
    let cited = cited_ids(doc);
    let mut refs = load_references(&doc.meta, &cited, locale.language.as_ref(), env)?;
    for r in &mut refs {
        prepare_reference(r);
    }
    let flag = |meta: &Meta, k: &str| meta.get(k).and_then(meta_flag);
    let suppress_bibliography = flag(&doc.meta, "suppress-bibliography") == Some(true);
    let opts = CiteprocOptions {
        // Links need the entries of the bibliography as their targets.
        link_citations: flag(&doc.meta, "link-citations") == Some(true) && !suppress_bibliography,
        link_bibliography: flag(&doc.meta, "link-bibliography").unwrap_or(true),
    };
    let result = crate::citeproc(opts, &style, lang.as_ref(), refs, &citations);
    for w in &result.warnings {
        env.warn(format!("Citeproc: {w}"));
    }

    let mut replacer = Replacer { results: result.citations.into_iter() };
    walk_cites(doc, &mut replacer);
    let mut placement = NotePlacement {
        after_punctuation: flag(&doc.meta, "notes-after-punctuation").unwrap_or(style.options.is_note_style),
        punctuation_in_quote: locale.punctuation_in_quote == Some(true),
    };
    let bibliography: Vec<(Str, Inlines)> = if suppress_bibliography { Vec::new() } else { result.bibliography };
    if style.options.is_note_style {
        for_text(doc, &mut InNotes);
        for_text(doc, &mut MakeNotes);
    }
    for_text(doc, &mut placement);
    for_text(doc, &mut RemoveQuoteClass);
    if !bibliography.is_empty() {
        insert_bibliography(doc, &style, bibliography);
    }
    Ok(())
}

fn document_language(meta: &Meta) -> Option<Lang> {
    let lang = ["lang", "locale"].iter().find_map(|k| meta.get(*k)).and_then(meta_text);
    lang.as_deref().and_then(Lang::parse)
}

fn meta_flag(m: &MetaValue) -> Option<bool> {
    match m {
        MetaValue::MetaBool(b) => Some(*b),
        m => match meta_text(m)?.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
    }
}

// ---------------------------------------------------------------- files

fn is_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

/// Contents of a file from the working directory, the resource path or a URL.
fn fetch(name: &str, env: &mut Env) -> Option<Result<Vec<u8>>> {
    if is_url(name) {
        return Some(match env.http {
            Some(get) => {
                get(name, env).map(|r| r.0).map_err(|e| Error::Other(61, format!("Could not fetch {name}\n{e}")))
            }
            None if env.sandbox.is_some() => return None,
            None => Err(Error::Other(61, "pandoc was compiled without HTTP support".into())),
        });
    }
    let path = Path::new(name);
    if path.is_absolute() || env.resource_path.is_empty() {
        let bytes = env.read_file(path).ok()?;
        env.info(format!("Loaded {name} from {name}"));
        return Some(Ok(bytes));
    }
    let (bytes, path) = env.resource_path.iter().find_map(|d| {
        let p = if d.as_os_str() == "." { path.to_path_buf() } else { d.join(path) };
        Some((env.read_file(&p).ok()?, p))
    })?;
    env.info(format!("Loaded {name} from {}", path.display()));
    Some(Ok(bytes))
}

fn not_found(name: &str) -> Error {
    Error::Other(99, format!("File '{name}' not found in resource path"))
}

fn decode(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn load_style(meta: &Meta, env: &mut Env) -> Result<Style> {
    let name = ["csl", "citation-style"].iter().find_map(|k| meta.get(*k)).and_then(meta_text);
    let text = match &name {
        Some(n) => {
            let with_extension =
                |n: &str| if Path::new(n).extension().is_some() { n.into() } else { format!("{n}.csl") };
            let file = with_extension(n);
            let bytes = fetch(n, env)
                .or_else(|| fetch(&file, env))
                .or_else(|| env.data_file(&format!("csl/{file}")).map(Ok))
                .unwrap_or_else(|| Err(not_found(&file)))?;
            decode(bytes)
        }
        None => match env.data_file("default.csl") {
            Some(b) => decode(b),
            None => DEFAULT_STYLE.to_string(),
        },
    };
    let mut failure = None;
    let style = parse_style::<String>(&text, |url| {
        // Parents of dependent styles may be installed in the user data directory.
        let base = url.rsplit('/').next().unwrap_or(url);
        let local = env.data_file(&format!("csl/{base}.csl")).or_else(|| env.data_file(&format!("csl/{base}")));
        if let Some(b) = local {
            return Ok(decode(b));
        }
        fetch(url, env).unwrap_or_else(|| Err(not_found(url))).map(decode).map_err(|e| {
            failure = Some(e.clone());
            e.to_string()
        })
    });
    style.map_err(|e| failure.unwrap_or(Error::Other(4, e)))
}

fn load_abbreviations(path: &str, env: &mut Env) -> Result<crate::types::Abbreviations> {
    let bytes = fetch(path, env).unwrap_or_else(|| Err(not_found(path)))?;
    panoxide_bib::read_abbreviations(&bytes)
}

/// References that are cited in the document or listed in `nocite`, or all of them for `@*`.
/// Those from the files in `bibliography` come first, then those in `references`, which take
/// precedence where identifiers are the same.
pub fn cited_references(doc: &Pandoc, env: &mut Env) -> Result<Vec<Reference<Inlines>>> {
    let cited = cited_ids(&mut doc.clone());
    let lang = document_language(&doc.meta);
    load_references(&doc.meta, &cited, lang.as_ref(), env)
}

fn cited_ids(doc: &mut Pandoc) -> HashSet<String> {
    let mut cited = CitedIds(HashSet::new());
    for (k, m) in doc.meta.iter_mut() {
        if k != "references" {
            walk_meta(&mut cited, m);
        }
    }
    cited.blocks(&mut doc.blocks);
    cited.0
}

fn load_references(
    meta: &Meta,
    cited: &HashSet<String>,
    lang: Option<&Lang>,
    env: &mut Env,
) -> Result<Vec<Reference<Inlines>>> {
    let files: Vec<String> = match meta.get("bibliography") {
        Some(MetaValue::MetaList(l)) => l.iter().filter_map(meta_text).collect(),
        Some(m) => meta_text(m).into_iter().collect(),
        None => Vec::new(),
    };
    let mut refs = Vec::new();
    for f in files {
        let bytes = fetch(&f, env).unwrap_or_else(|| Err(not_found(&f)))?;
        refs.extend(panoxide_bib::read_bibliography(&f, &bytes, lang, env)?);
    }
    refs.extend(meta.get("references").map(references_from_meta).unwrap_or_default());
    if !cited.contains("*") {
        refs.retain(|r| cited.contains(&r.id));
    }
    Ok(refs)
}

fn prepare_reference(r: &mut Reference<Inlines>) {
    for v in r.vars.values_mut() {
        match v {
            Val::Fancy(x) => quotes_to_spans(x),
            Val::Date(d) => {
                // Old notation for ranges: 1996_2004
                let range = d.literal.as_deref().filter(|l| l.contains('_'));
                if let Some(parsed) = range.and_then(|l| raw_date_edtf(&l.replace('_', "/"))) {
                    *d = parsed;
                }
            }
            _ => {}
        }
    }
}

/// Lets the processor localize the quotation marks in bibliographic data.
fn quotes_to_spans(ils: &mut Inlines) {
    struct V;
    impl Visitor for V {
        fn inline(&mut self, i: &mut Inline) {
            if let Inline::Quoted(_, x) = i {
                let x = std::mem::take(x);
                *i = x.quoted().pop().expect("quoting makes one element");
            }
        }
    }
    V.inlines(ils);
}

// ---------------------------------------------------------------- citations

/// Visits text in metadata and body, but not the references themselves.
fn for_text<V: Visitor>(doc: &mut Pandoc, v: &mut V) {
    for (k, m) in doc.meta.iter_mut() {
        if k != "nocite" && k != "references" {
            walk_meta(v, m);
        }
    }
    v.blocks(&mut doc.blocks);
}

/// Something that is done to all citations in the order of the document.
trait CiteVisitor: Visitor {
    fn top_level_heading(&mut self, _attr: &Attr) {}
}

fn walk_cites<V: CiteVisitor>(doc: &mut Pandoc, v: &mut V) {
    for (k, m) in doc.meta.iter_mut() {
        if k != "nocite" && k != "references" {
            walk_meta(v, m);
        }
    }
    for b in &mut doc.blocks {
        if let Block::Header(_, attr, _) = b {
            v.top_level_heading(attr);
        }
        walk_block(v, b);
    }
}

struct Collector<'a> {
    terms: &'a LocatorTerms,
    citations: Vec<CslCitation<Inlines>>,
    /// Forget earlier citations at the next one.
    reset: bool,
}

impl Visitor for Collector<'_> {
    /// Citations are numbered before those inside of them, but `Replacer` sees the inner ones
    /// first. pandoc mixes them up in the same way.
    fn inlines(&mut self, v: &mut Vec<Inline>) {
        for i in v {
            self.collect(i);
            walk_inline(self, i);
        }
    }
}

impl Collector<'_> {
    fn collect(&mut self, i: &Inline) {
        let Inline::Cite(cs, _) = i else { return };
        let items = cs.iter().flat_map(|c| citation_items(self.terms, c)).collect();
        self.citations.push(CslCitation {
            note_number: cs.first().map(|c| c.note_num),
            reset_position: std::mem::take(&mut self.reset),
            ..CslCitation::new(items)
        });
    }
}

impl CiteVisitor for Collector<'_> {
    fn top_level_heading(&mut self, attr: &Attr) {
        self.reset |= attr.1.iter().any(|c| c == "reset-citation-positions");
    }
}

fn citation_items(terms: &LocatorTerms, c: &Citation) -> Vec<CitationItem<Inlines>> {
    let mut prefix = c.prefix.clone();
    if !prefix.is_empty() && !prefix.to_text().ends_with(' ') {
        prefix.push(Inline::Space);
    }
    let (locator, mut suffix) = split_locator(terms, &c.suffix);
    let separated = match suffix.first() {
        None | Some(Inline::Space) => true,
        Some(Inline::Str(t)) => t.starts_with(|c: char| is_punctuation(c) || c == ' '),
        _ => false,
    };
    if locator.is_none() && !separated {
        suffix.splice(0..0, [Inline::Str(",".into()), Inline::Space]);
    }
    let (label, locator) = locator.map(|l| (l.label, l.locator)).unzip();
    let item = CitationItem {
        label,
        locator,
        prefix: (!prefix.is_empty()).then_some(prefix),
        suffix: (!suffix.is_empty()).then_some(suffix),
        type_: match c.mode {
            CitationMode::NormalCitation => CitationItemType::NormalCite,
            _ => CitationItemType::SuppressAuthor,
        },
        ..CitationItem::new(&c.id)
    };
    if c.mode != CitationMode::AuthorInText {
        return vec![item];
    }
    // The author goes in the text, the rest in parentheses or in a note.
    let author =
        CitationItem { type_: CitationItemType::AuthorOnly, prefix: item.prefix.clone(), ..CitationItem::new(&c.id) };
    vec![author, CitationItem { prefix: None, ..item }]
}

struct CitedIds(HashSet<String>);

impl Visitor for CitedIds {
    fn inline(&mut self, i: &mut Inline) {
        if let Inline::Cite(cs, _) = i {
            self.0.extend(cs.iter().map(|c| c.id.clone()));
        }
    }
}

struct Replacer {
    results: std::vec::IntoIter<Inlines>,
}

impl Visitor for Replacer {
    fn inline(&mut self, i: &mut Inline) {
        if let Inline::Cite(_, content) = i {
            if let Some(x) = self.results.next() {
                *content = x;
            }
        }
    }
}

impl CiteVisitor for Replacer {}

/// Quotation marks are part of the text once they are localized.
struct RemoveQuoteClass;

impl Visitor for RemoveQuoteClass {
    fn inline(&mut self, i: &mut Inline) {
        if let Inline::Span(a, _) = i {
            a.1.retain(|c| c != "csl-quoted");
        }
    }
}

// ---------------------------------------------------------------- bibliography

fn insert_bibliography(doc: &mut Pandoc, style: &Style, entries: Vec<(Str, Inlines)>) {
    let entries: Vec<Block> = entries
        .into_iter()
        .map(|(id, mut x)| {
            FinishEntry.inlines(&mut x);
            Block::Div(Attr(format!("ref-{id}"), vec!["csl-entry".into()], vec![]), vec![Block::Para(x)])
        })
        .collect();
    let mut classes = vec!["references".to_string(), "csl-bib-body".into()];
    if style.options.hanging_indent {
        classes.push("hanging-indent".into());
    }
    let mut attributes = Vec::new();
    for (k, v) in [
        ("entry-spacing", style.options.entry_spacing),
        ("line-spacing", style.options.line_spacing.filter(|n| *n > 1)),
    ] {
        if let Some(v) = v {
            attributes.push((k.to_string(), v.to_string()));
        }
    }

    let mut target = RefsDiv { entries, classes, attributes, found: false };
    target.blocks(&mut doc.blocks);
    for m in doc.meta.values_mut() {
        walk_meta(&mut target, m);
    }
    if target.found {
        return;
    }
    if let Some(title) = doc.meta.get("reference-section-title") {
        let title = match title {
            MetaValue::MetaInlines(i) => i.clone(),
            MetaValue::MetaString(s) => vec![Inline::Str(s.clone())],
            MetaValue::MetaBlocks(b) => match &b[..] {
                [Block::Plain(i) | Block::Para(i)] => i.clone(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        if !title.is_empty() {
            doc.blocks.push(Block::Header(1, Attr("bibliography".into(), vec!["unnumbered".into()], vec![]), title));
        }
    }
    if let Some(Block::Header(_, attr, _)) = doc.blocks.last_mut() {
        if !attr.1.iter().any(|c| c == "unnumbered") {
            attr.1.insert(0, "unnumbered".into());
        }
    }
    doc.blocks.push(Block::Div(Attr("refs".into(), target.classes, target.attributes), target.entries));
}

struct FinishEntry;

impl Visitor for FinishEntry {
    fn inlines(&mut self, v: &mut Vec<Inline>) {
        let has_class = |i: &Inline, c: &str| matches!(i, Inline::Span(a, _) if a.1.iter().any(|x| x == c));
        // Separates the number from the entry where margins are not supported.
        if let [first, second, ..] = &mut v[..] {
            if has_class(first, "csl-left-margin") && has_class(second, "csl-right-inline") {
                if let Inline::Span(_, x) = first {
                    if x.last() != Some(&Inline::Space) {
                        x.push(Inline::Space);
                    }
                }
            }
        }
        v.iter_mut().for_each(|i| walk_inline(self, i));
    }
    fn inline(&mut self, i: &mut Inline) {
        RemoveQuoteClass.inline(i);
    }
}

/// Fills divs with the identifier `refs`.
struct RefsDiv {
    entries: Vec<Block>,
    classes: Vec<String>,
    attributes: Vec<(String, String)>,
    found: bool,
}

impl Visitor for RefsDiv {
    fn block(&mut self, b: &mut Block) {
        let Block::Div(attr, bs) = b else { return };
        if attr.0 != "refs" && !attr.0.ends_with("__refs") {
            return;
        }
        self.found = true;
        for c in &self.classes {
            if !attr.1.contains(c) {
                attr.1.push(c.clone());
            }
        }
        attr.2.extend(self.attributes.iter().cloned());
        bs.extend(self.entries.iter().cloned());
    }
}
