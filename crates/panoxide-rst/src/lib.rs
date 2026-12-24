//! Readers: rst. Writers: rst.

mod reader;
mod writer;

use panoxide_core::{ast::Pandoc, Env, Output, Result, WriterOptions};

pub use reader::read_rst;

/// Writes `rst`.
pub fn write_rst(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    writer::write(doc, opts, env)
}
