//! Readers: none. Writers: latex, beamer.

mod writer;

use panoxide_core::{ast::Pandoc, Env, Output, Result, WriterOptions};

/// Writes `latex`.
pub fn write_latex(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    writer::write(doc, opts, env, false)
}

/// Writes `beamer`.
pub fn write_beamer(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    writer::write(doc, opts, env, true)
}
