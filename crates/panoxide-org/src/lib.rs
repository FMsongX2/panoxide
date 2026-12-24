//! Readers: org. Writers: org.

mod reader;
mod writer;

use panoxide_core::{ast::Pandoc, Env, Output, Result, WriterOptions};

pub use reader::read_org;

/// Writes `org`.
pub fn write_org(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    writer::write(doc, opts, env)
}
