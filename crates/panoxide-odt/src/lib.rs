//! Readers: odt, fodt. Writers: odt, fodt, opendocument.

mod reader;
mod writer;

use panoxide_core::{ast::Pandoc, Env, Input, ReaderOptions, Result};

/// Reads `odt`.
pub fn read_odt(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    reader::read_odt(input, opts, env)
}

/// Reads `fodt`.
pub fn read_fodt(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    reader::read_fodt(input, opts, env)
}

pub use writer::{default_reference_doc, write_fodt, write_odt, write_opendocument};
