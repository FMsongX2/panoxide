//! BibTeX and BibLaTeX databases.
//!
//! The mapping to CSL variables follows the output of pandoc for inputs that were written to
//! find it out; the file format and the meaning of fields are documented in the manuals of
//! BibTeX and biblatex.

mod convert;
mod inherit;
mod latex;
pub(crate) mod names;
pub(crate) mod parse;
mod tables;
mod write;

pub use write::write;

use crate::inlines::Inlines;
use crate::lang::Lang;
use crate::model::Reference;
use panoxide_core::{Env, Result};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Bibtex,
    Biblatex,
}

/// `lang` is the language of the document. Titles only get sentence case in English documents.
pub fn read(
    source: parse::Source,
    variant: Variant,
    lang: Option<&Lang>,
    env: &mut Env,
) -> Result<Vec<Reference<Inlines>>> {
    let strings = tables::Strings::new(lang);
    let mut entries = parse::parse(source, &strings)?;
    inherit::resolve(&mut entries, variant == Variant::Biblatex);
    entries.retain(|e| e.kind != "xdata");
    let english = lang.is_none_or(|l| l.language == "en");
    let mut latex = latex::Latex::new(strings, env);
    entries.iter().map(|e| convert::reference(&mut latex, e, variant, english)).collect()
}
