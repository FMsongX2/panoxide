//! Readers: typst. Writers: typst.

mod reader;
mod writer;

use panoxide_core::{ast::Pandoc, Env, Input, Output, ReaderOptions, Result, WriterOptions};

/// Reads `typst`.
pub fn read_typst(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    reader::read(input, opts, env)
}

/// Writes `typst`.
pub fn write_typst(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    writer::write(doc, opts, env)
}
