//! Writers: html, html4, html5, s5, slidy, slideous, dzslides, revealjs,
//! chunkedhtml, and the pages of EPUB files.

mod attributes;
mod buf;
mod chunked;
mod document;
mod writer;

pub use document::DZSLIDES_CORE;

use panoxide_ast::{Attr, Block, Meta, Pandoc};
use panoxide_core::{Env, Output, Result, WriterOptions};

/// Kind of HTML to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Html4,
    Html5,
    S5,
    Slidy,
    Slideous,
    DzSlides,
    RevealJs,
    Epub2,
    Epub3,
}

impl Flavor {
    pub fn is_html5(self) -> bool {
        matches!(self, Flavor::Html5 | Flavor::DzSlides | Flavor::RevealJs | Flavor::Epub3)
    }
    pub fn is_slides(self) -> bool {
        matches!(self, Flavor::S5 | Flavor::Slidy | Flavor::Slideous | Flavor::DzSlides | Flavor::RevealJs)
    }
    pub fn is_epub(self) -> bool {
        matches!(self, Flavor::Epub2 | Flavor::Epub3)
    }
}

macro_rules! writers {
    ($($name:ident => $flavor:ident),* $(,)?) => {$(
        pub fn $name(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
            document::write(doc, opts, Flavor::$flavor, env)
        }
    )*};
}

writers! {
    write_html => Html5,
    write_html4 => Html4,
    write_html5 => Html5,
    write_s5 => S5,
    write_slidy => Slidy,
    write_slideous => Slideous,
    write_dzslides => DzSlides,
    write_revealjs => RevealJs,
}

/// Writes `chunkedhtml`.
pub fn write_chunkedhtml(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    chunked::write(doc, opts, env)
}

/// Writes a page of an EPUB file (`flavor` is `Epub2` or `Epub3`) from blocks
/// that `make_sections` has already been applied to.
pub fn write_epub_page(
    meta: &Meta,
    sections: &[Block],
    opts: &WriterOptions,
    flavor: Flavor,
    env: &mut Env,
) -> Result<Output> {
    document::write_sections(meta, sections, None, opts, flavor, None, env)
}

/// Identifier, classes and other attributes as written in an HTML5 start tag,
/// each with a space before it.
pub fn attributes(attr: &Attr) -> String {
    writer::attributes(attr)
}
