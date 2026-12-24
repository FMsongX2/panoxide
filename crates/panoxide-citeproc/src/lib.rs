//! Citation processing: a port of citeproc (BSD-2-Clause) plus pandoc's document-level behaviour.

pub mod collate;
mod document;
pub mod eval;
pub mod locale;
pub mod out;
pub mod style;
mod tailor;
pub mod types;

pub use document::{cited_references, process_citations, DEFAULT_STYLE};
use out::Renderer;
use panoxide_bib::lang::Lang;
use panoxide_bib::model::Reference;
use panoxide_bib::output::CiteprocOutput;
use std::collections::BTreeSet;
use types::*;

/// Formatted citations and bibliography.
#[derive(Debug, Clone, PartialEq)]
pub struct Processed<O> {
    pub citations: Vec<O>,
    /// Entries with the ids of their references.
    pub bibliography: Vec<(Str, O)>,
    pub warnings: Vec<String>,
}

/// Formats citations and the bibliography. `lang` overrides the default locale of the style.
pub fn citeproc<O: CiteprocOutput>(
    opts: CiteprocOptions,
    style: &Style,
    lang: Option<&Lang>,
    refs: Vec<Reference<O>>,
    citations: &[Citation<O>],
) -> Processed<O> {
    let locale = locale::merge_locales(lang, style);
    let result = eval::eval_style(style, &locale, lang, refs, citations);
    let finish = |r: &Renderer, x: &out::Out<O>| {
        let mut x = r.render(x);
        if locale.punctuation_in_quote == Some(true) {
            x = x.move_punctuation_inside_quotes();
        }
        x = x.localize_quotes(&r.quotes);
        x.drop_text_while_end(&|c| c == ' ');
        x
    };
    let r = Renderer::new(opts, &locale);
    let cites: Vec<O> = result.citations.iter().map(|x| finish(&r, x)).collect();
    let r = Renderer::new(CiteprocOptions { link_citations: false, ..opts }, &locale);
    let bibliography: Vec<(Str, O)> =
        result.bibliography.iter().map(|(id, x)| (id.clone(), finish(&r, x))).collect();

    let empty = O::default();
    let mut unprinted = BTreeSet::new();
    for (c, x) in citations.iter().zip(&cites) {
        if *x == empty {
            let ids: Vec<&str> = c.items.iter().map(|i| &*i.id).collect();
            unprinted.insert(format!("Citation with no printed form: {}", ids.join(",")));
        }
    }
    for (id, x) in &bibliography {
        if *x == empty {
            unprinted.insert(format!("Bibliography entry with no printed form: {id}"));
        }
    }
    let mut warnings = result.warnings;
    warnings.extend(unprinted);
    Processed { citations: cites, bibliography, warnings }
}
