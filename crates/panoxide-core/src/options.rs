//! Reader and writer options, mirroring pandoc's `ReaderOptions` and `WriterOptions`.

use crate::ext::Extensions;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct ReaderOptions {
    pub format: String,
    pub extensions: Extensions,
    pub standalone: bool,
    pub columns: usize,
    pub tab_stop: usize,
    pub preserve_tabs: bool,
    pub indented_code_classes: Vec<String>,
    pub abbreviations: Vec<String>,
    pub default_image_extension: String,
    pub track_changes: TrackChanges,
    pub strip_comments: bool,
    /// `--typst-input`: values of `sys.inputs`.
    pub typst_inputs: Vec<(String, String)>,
}

impl Default for ReaderOptions {
    fn default() -> Self {
        ReaderOptions {
            format: String::new(),
            extensions: Extensions::empty(),
            standalone: false,
            columns: 80,
            tab_stop: 4,
            preserve_tabs: false,
            indented_code_classes: Vec::new(),
            abbreviations: Vec::new(),
            default_image_extension: String::new(),
            track_changes: TrackChanges::Accept,
            strip_comments: false,
            typst_inputs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackChanges {
    Accept,
    Reject,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrapOption {
    Auto,
    None,
    Preserve,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HtmlMathMethod {
    Plain,
    WebTeX(String),
    GladTeX,
    MathML,
    MathJax(String),
    KaTeX(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CiteMethod {
    Citeproc,
    Natbib,
    Biblatex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObfuscationMethod {
    None,
    References,
    JavaScript,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopLevelDivision {
    Default,
    Part,
    Chapter,
    Section,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceLocation {
    EndOfBlock,
    EndOfSection,
    EndOfDocument,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionPosition {
    Above,
    Below,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadingStyle {
    Atx,
    Setext,
}

/// How code is highlighted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Highlighting {
    /// No highlighting (`--syntax-highlighting=none`).
    None,
    /// Format-native highlighting, e.g. LaTeX `listings` (`idiomatic`).
    Idiomatic,
    /// Highlighting with a named style or theme file (`default` is `pygments`).
    Style(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct WriterOptions {
    pub format: String,
    pub extensions: Extensions,
    /// Template text when producing standalone output.
    pub template: Option<String>,
    /// Path of a user-supplied template; partials are looked up next to it.
    pub template_path: Option<String>,
    /// `-s` was given (true even for formats without a default template).
    pub standalone_requested: bool,
    /// Template variables (`-V`), as JSON values (strings, booleans, lists, maps).
    pub variables: BTreeMap<String, Value>,
    pub tab_stop: usize,
    pub table_of_contents: bool,
    pub toc_depth: i64,
    pub list_of_figures: bool,
    pub list_of_tables: bool,
    pub incremental: bool,
    pub html_math_method: HtmlMathMethod,
    pub number_sections: bool,
    pub number_offset: Vec<i64>,
    pub section_divs: bool,
    pub reference_links: bool,
    pub dpi: u32,
    pub wrap: WrapOption,
    pub columns: usize,
    pub email_obfuscation: ObfuscationMethod,
    pub identifier_prefix: String,
    pub cite_method: CiteMethod,
    pub html_q_tags: bool,
    pub slide_level: Option<i64>,
    pub top_level_division: TopLevelDivision,
    pub listings: bool,
    pub highlighting: Highlighting,
    pub setext_headers: bool,
    pub list_tables: bool,
    pub ascii: bool,
    pub reference_location: ReferenceLocation,
    pub figure_caption_position: CaptionPosition,
    pub table_caption_position: CaptionPosition,
    pub epub_subdirectory: String,
    pub epub_metadata: Option<String>,
    pub epub_fonts: Vec<String>,
    pub epub_chapter_level: i64,
    pub epub_cover_image: Option<String>,
    pub epub_title_page: bool,
    pub split_level: i64,
    pub chunk_template: String,
    pub toc_title: Option<String>,
    pub reference_doc: Option<String>,
    pub link_images: bool,
    pub ipynb_output: String,
    pub eol: Eol,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eol {
    Lf,
    Crlf,
    Native,
}

impl Default for WriterOptions {
    fn default() -> Self {
        WriterOptions {
            format: String::new(),
            extensions: Extensions::empty(),
            template: None,
            template_path: None,
            standalone_requested: false,
            variables: BTreeMap::new(),
            tab_stop: 4,
            table_of_contents: false,
            toc_depth: 3,
            list_of_figures: false,
            list_of_tables: false,
            incremental: false,
            html_math_method: HtmlMathMethod::MathML,
            number_sections: false,
            number_offset: vec![0; 6],
            section_divs: false,
            reference_links: false,
            dpi: 96,
            wrap: WrapOption::Auto,
            columns: 72,
            email_obfuscation: ObfuscationMethod::None,
            identifier_prefix: String::new(),
            cite_method: CiteMethod::Citeproc,
            html_q_tags: false,
            slide_level: None,
            top_level_division: TopLevelDivision::Default,
            listings: false,
            highlighting: Highlighting::Style("pygments".into()),
            setext_headers: false,
            list_tables: false,
            ascii: false,
            reference_location: ReferenceLocation::EndOfDocument,
            figure_caption_position: CaptionPosition::Below,
            table_caption_position: CaptionPosition::Above,
            epub_subdirectory: "EPUB".into(),
            epub_metadata: None,
            epub_fonts: Vec::new(),
            epub_chapter_level: 1,
            epub_cover_image: None,
            epub_title_page: true,
            split_level: 1,
            chunk_template: "%s-%i.html".into(),
            toc_title: None,
            reference_doc: None,
            link_images: false,
            ipynb_output: "best".into(),
            eol: Eol::Native,
        }
    }
}

impl WriterOptions {
    pub fn standalone(&self) -> bool {
        self.template.is_some()
    }
    pub fn has(&self, e: crate::ext::Extension) -> bool {
        self.extensions.has(e)
    }
}

impl ReaderOptions {
    pub fn has(&self, e: crate::ext::Extension) -> bool {
        self.extensions.has(e)
    }
}
