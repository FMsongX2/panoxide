//! Readers: none. Writers: context.

mod writer;

use panoxide_core::{ast::Pandoc, Env, Output, Result, WriterOptions};

/// Writes `context`.
pub fn write_context(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    writer::write(doc, opts, env)
}
