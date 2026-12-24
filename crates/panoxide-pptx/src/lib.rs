//! Readers: pptx. Writers: pptx.

mod reader;

mod writer;

use panoxide_core::{ast::Pandoc, Env, Input, Output, ReaderOptions, Result, WriterOptions};

/// The presentation used without `--reference-doc`.
pub fn default_reference_doc() -> Result<Vec<u8>> {
    writer::default_reference_doc()
}

/// Reads `pptx`.
pub fn read_pptx(input: &Input, _opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    reader::read(input, env)
}

/// Writes `pptx`.
pub fn write_pptx(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    writer::write(doc, opts, env)
}
