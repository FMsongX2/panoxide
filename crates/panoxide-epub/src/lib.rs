//! Readers: epub. Writers: epub, epub2, epub3.

mod reader;
mod writer;

use panoxide_core::{ast::Pandoc, Env, Output, Result, WriterOptions};

pub use reader::read_epub;

/// The stylesheet used without `--css`.
pub const DEFAULT_CSS: &str = writer::DEFAULT_CSS;

/// Writes `epub`, which is EPUB 3.
pub fn write_epub(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write_epub3(doc, opts, env)
}

/// Writes `epub2`.
pub fn write_epub2(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    writer::write(doc, opts, writer::Version::V2, env)
}

/// Writes `epub3`.
pub fn write_epub3(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    writer::write(doc, opts, writer::Version::V3, env)
}
