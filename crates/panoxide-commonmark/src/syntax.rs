//! The syntax elements selected by the reader's extensions.

use panoxide_core::{ext, Extensions};

/// Enabled syntax extensions.
#[derive(Debug, Clone, Copy, Default)]
pub struct Syntax {
    pub alerts: bool,
    pub attributes: bool,
    pub autolinks: bool,
    pub auto_identifiers: bool,
    pub ascii_identifiers: bool,
    pub bracketed_spans: bool,
    pub definition_lists: bool,
    pub emoji: bool,
    pub fancy_lists: bool,
    pub fenced_divs: bool,
    pub footnotes: bool,
    pub hard_line_breaks: bool,
    pub implicit_header_references: bool,
    pub math: bool,
    pub pipe_tables: bool,
    pub raw_attribute: bool,
    pub rebase_relative_paths: bool,
    pub smart: bool,
    pub sourcepos: bool,
    pub strikeout: bool,
    pub subscript: bool,
    pub superscript: bool,
    pub task_lists: bool,
    pub wikilinks: Option<TitlePosition>,
}

/// Which side of the pipe holds the text of a wikilink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitlePosition {
    BeforePipe,
    AfterPipe,
}

impl Syntax {
    pub fn new(e: Extensions) -> Self {
        Syntax {
            alerts: e.has(ext::ALERTS),
            attributes: e.has(ext::ATTRIBUTES),
            autolinks: e.has(ext::AUTOLINK_BARE_URIS),
            auto_identifiers: e.has(ext::GFM_AUTO_IDENTIFIERS),
            ascii_identifiers: e.has(ext::ASCII_IDENTIFIERS),
            bracketed_spans: e.has(ext::BRACKETED_SPANS),
            definition_lists: e.has(ext::DEFINITION_LISTS),
            emoji: e.has(ext::EMOJI),
            fancy_lists: e.has(ext::FANCY_LISTS),
            fenced_divs: e.has(ext::FENCED_DIVS),
            footnotes: e.has(ext::FOOTNOTES),
            hard_line_breaks: e.has(ext::HARD_LINE_BREAKS),
            implicit_header_references: e.has(ext::IMPLICIT_HEADER_REFERENCES),
            math: e.has(ext::TEX_MATH_DOLLARS),
            pipe_tables: e.has(ext::PIPE_TABLES),
            raw_attribute: e.has(ext::RAW_ATTRIBUTE),
            rebase_relative_paths: e.has(ext::REBASE_RELATIVE_PATHS),
            smart: e.has(ext::SMART),
            sourcepos: e.has(ext::SOURCEPOS),
            strikeout: e.has(ext::STRIKEOUT),
            subscript: e.has(ext::SUBSCRIPT),
            superscript: e.has(ext::SUPERSCRIPT),
            task_lists: e.has(ext::TASK_LISTS),
            wikilinks: if e.has(ext::WIKILINKS_TITLE_AFTER_PIPE) {
                Some(TitlePosition::AfterPipe)
            } else if e.has(ext::WIKILINKS_TITLE_BEFORE_PIPE) {
                Some(TitlePosition::BeforePipe)
            } else {
                None
            },
        }
    }
}
