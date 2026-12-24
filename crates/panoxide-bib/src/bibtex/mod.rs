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
use crate::model::Reference;
use panoxide_core::{Env, Result};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Bibtex,
    Biblatex,
}

/// `english` is whether entries without a language are English.
pub fn read(src: &str, variant: Variant, english: bool, env: &mut Env) -> Result<Vec<Reference<Inlines>>> {
    let mut entries = parse::parse(src)?;
    inherit::resolve(&mut entries, variant == Variant::Biblatex);
    entries.retain(|e| e.kind != "xdata");
    let mut latex = latex::Latex::new(env);
    entries.iter().map(|e| convert::reference(&mut latex, e, variant, english)).collect()
}
