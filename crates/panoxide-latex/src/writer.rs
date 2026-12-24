//! LaTeX and beamer writers.

mod beamer;
mod block;
mod cite;
mod code;
mod document;
mod escape;
mod inline;
mod lang;
mod md5;
mod query;
mod table;

pub use document::write;

use escape::Escaper;
use panoxide_core::lang::Lang;
use panoxide_core::{Env, WriterOptions};
use panoxide_layout::Doc;

/// Features used by the document, reported to the template.
#[derive(Default)]
struct Features {
    code_in_note: bool,
    highlighting: bool,
    listings: bool,
    table: bool,
    multirow: bool,
    strikeout: bool,
    graphics: bool,
    svg: bool,
    subfigure: bool,
    csl_refs: bool,
    cancel: bool,
}

/// The kind of table cell text is part of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellMode {
    None,
    /// Paragraphs and line breaks are not possible.
    Simple,
    /// In a column of a given width.
    Wide,
    /// In a `minipage` within a cell.
    Minipage,
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
    beamer: bool,
    escaper: Escaper,
    csquotes: bool,
    /// Headings of level 1 are chapters because of the document class.
    chapters: bool,
    /// Language of the document.
    lang: Option<Lang>,
    features: Features,

    /// Contents of footnotes to be printed after the current block.
    notes: Vec<Doc>,
    in_note: bool,
    /// Footnotes are not possible here: print a mark and keep the text.
    external_notes: bool,
    /// Print no footnotes at all.
    skip_notes: bool,
    in_heading: bool,
    /// Within the contents of a figure, where others get no environment.
    in_figure: bool,
    in_caption: bool,
    in_term: bool,
    /// In an argument of a `soul` command, which cannot contain some commands.
    in_soul: bool,
    in_quote: bool,
    in_cite: bool,
    cell: CellMode,
    /// Beamer: list items appear one by one.
    incremental: bool,
    /// Beamer: level of headings that start slides.
    slide_level: i64,
    enumerate_level: usize,
    /// In the first block of a definition.
    starts_definition: bool,
    /// No text since the last line break or the start of the paragraph.
    empty_line: bool,
}

/// Runs `$body` with a field of the writer changed.
macro_rules! with {
    ($w:ident . $field:ident = $value:expr, $body:expr) => {{
        let value = $value;
        let saved = std::mem::replace(&mut $w.$field, value);
        let result = $body;
        $w.$field = saved;
        result
    }};
}
use with;
