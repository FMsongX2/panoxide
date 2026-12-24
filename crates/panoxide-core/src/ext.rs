//! Pandoc extensions and format specifications such as `markdown+smart-raw_html`.

use crate::format_data::{EXTENSION_NAMES, FORMATS};
use crate::Error;

/// One extension, identified by its index in [`EXTENSION_NAMES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Extension(pub u32);

impl Extension {
    pub fn from_name(name: &str) -> Option<Self> {
        EXTENSION_NAMES.iter().position(|n| *n == name).map(|i| Extension(i as u32))
    }
    pub fn name(self) -> &'static str {
        EXTENSION_NAMES[self.0 as usize]
    }
}

/// Named constants for every extension, e.g. `ext::SMART`.
macro_rules! ext_consts {
    ($($name:ident),* $(,)?) => {
        $(pub const $name: Extension = Extension(crate::format_data::ext_index::$name);)*
    };
}

ext_consts!(
    ABBREVIATIONS,
    ALERTS,
    ALL_SYMBOLS_ESCAPABLE,
    AMUSE,
    ANGLE_BRACKETS_ESCAPABLE,
    ASCII_IDENTIFIERS,
    ATTRIBUTES,
    AUTO_IDENTIFIERS,
    AUTOLINK_BARE_URIS,
    BACKTICK_CODE_BLOCKS,
    BLANK_BEFORE_BLOCKQUOTE,
    BLANK_BEFORE_HEADER,
    BRACKETED_SPANS,
    CITATIONS,
    DEFINITION_LISTS,
    EAST_ASIAN_LINE_BREAKS,
    ELEMENT_CITATIONS,
    EMOJI,
    EMPTY_PARAGRAPHS,
    EPUB_HTML_EXTS,
    ESCAPED_LINE_BREAKS,
    EXAMPLE_LISTS,
    FANCY_LISTS,
    FENCED_CODE_ATTRIBUTES,
    FENCED_CODE_BLOCKS,
    FENCED_DIVS,
    FOOTNOTES,
    FOUR_SPACE_RULE,
    GFM_AUTO_IDENTIFIERS,
    GRID_TABLES,
    GUTENBERG,
    HARD_LINE_BREAKS,
    HEADER_ATTRIBUTES,
    IGNORE_LINE_BREAKS,
    IMPLICIT_FIGURES,
    IMPLICIT_HEADER_REFERENCES,
    INLINE_CODE_ATTRIBUTES,
    INLINE_NOTES,
    INTRAWORD_UNDERSCORES,
    LATEX_MACROS,
    LINE_BLOCKS,
    LINK_ATTRIBUTES,
    LISTS_WITHOUT_PRECEDING_BLANKLINE,
    LITERATE_HASKELL,
    MARK,
    MARKDOWN_ATTRIBUTE,
    MARKDOWN_IN_HTML_BLOCKS,
    MMD_HEADER_IDENTIFIERS,
    MMD_LINK_ATTRIBUTES,
    MMD_TITLE_BLOCK,
    MULTILINE_TABLES,
    NATIVE_DIVS,
    NATIVE_NUMBERING,
    NATIVE_SPANS,
    NTB,
    OLD_DASHES,
    PANDOC_TITLE_BLOCK,
    PIPE_TABLES,
    RAW_ATTRIBUTE,
    RAW_HTML,
    RAW_MARKDOWN,
    RAW_TEX,
    REBASE_RELATIVE_PATHS,
    SHORT_SUBSUPERSCRIPTS,
    SHORTCUT_REFERENCE_LINKS,
    SIMPLE_TABLES,
    SMART,
    SMART_QUOTES,
    SOURCEPOS,
    SPACE_IN_ATX_HEADER,
    SPACED_REFERENCE_LINKS,
    SPECIAL_STRINGS,
    STARTNUM,
    STRIKEOUT,
    STYLES,
    SUBSCRIPT,
    SUPERSCRIPT,
    TABLE_ATTRIBUTES,
    TABLE_CAPTIONS,
    TAGGING,
    TASK_LISTS,
    TEX_MATH_DOLLARS,
    TEX_MATH_DOUBLE_BACKSLASH,
    TEX_MATH_GFM,
    TEX_MATH_SINGLE_BACKSLASH,
    WIKILINKS_TITLE_AFTER_PIPE,
    WIKILINKS_TITLE_BEFORE_PIPE,
    XREFS_NAME,
    XREFS_NUMBER,
    YAML_METADATA_BLOCK,
);

/// A set of extensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Extensions(pub u128);

impl Extensions {
    pub const fn empty() -> Self {
        Extensions(0)
    }
    pub fn has(self, e: Extension) -> bool {
        self.0 & (1u128 << e.0) != 0
    }
    pub fn enable(&mut self, e: Extension) {
        self.0 |= 1u128 << e.0;
    }
    pub fn disable(&mut self, e: Extension) {
        self.0 &= !(1u128 << e.0);
    }
    pub fn with(mut self, e: Extension) -> Self {
        self.enable(e);
        self
    }
    pub fn without(mut self, e: Extension) -> Self {
        self.disable(e);
        self
    }
    pub fn iter(self) -> impl Iterator<Item = Extension> {
        (0..EXTENSION_NAMES.len() as u32).map(Extension).filter(move |e| self.has(*e))
    }
}

/// Static facts about a format known to pandoc.
#[derive(Debug, Clone, Copy)]
pub struct FormatInfo {
    pub name: &'static str,
    pub readable: bool,
    pub writable: bool,
    pub default_extensions: Extensions,
    pub supported_extensions: Extensions,
}

pub fn format_info(name: &str) -> Option<FormatInfo> {
    FORMATS.iter().find(|f| f.0 == name).map(|&(name, r, w, d, s)| FormatInfo {
        name,
        readable: r,
        writable: w,
        default_extensions: d,
        supported_extensions: s,
    })
}

/// Default extensions of a format (empty when unknown).
pub fn default_extensions(name: &str) -> Extensions {
    format_info(name).map(|f| f.default_extensions).unwrap_or_default()
}

/// A parsed format specification: base name plus effective extensions.
#[derive(Debug, Clone, PartialEq)]
pub struct FormatSpec {
    pub name: String,
    pub extensions: Extensions,
}

/// Parses `name(+ext|-ext)*`. `reading` selects which error is reported for
/// an unknown base format.
pub fn parse_format_spec(spec: &str, reading: bool) -> Result<FormatSpec, Error> {
    let cut = spec.find(['+', '-']).unwrap_or(spec.len());
    let (name, mut rest) = spec.split_at(cut);
    // Custom Lua readers/writers are files; keep the name as given.
    let info = format_info(name);
    let known = info.map(|i| if reading { i.readable } else { i.writable }).unwrap_or(false);
    if !known && !name.ends_with(".lua") {
        return Err(if reading {
            Error::UnknownReader(name.to_string())
        } else {
            Error::UnknownWriter(name.to_string())
        });
    }
    let mut exts = info.map(|i| i.default_extensions).unwrap_or_default();
    let supported = info.map(|i| i.supported_extensions).unwrap_or_default();
    while !rest.is_empty() {
        let on = rest.starts_with('+');
        rest = &rest[1..];
        let end = rest.find(['+', '-']).unwrap_or(rest.len());
        let ext_name = match &rest[..end] {
            "lhs" => "literate_haskell",
            other => other,
        };
        rest = &rest[end..];
        let ext = Extension::from_name(ext_name)
            .ok_or_else(|| Error::UnsupportedExtension(ext_name.to_string(), name.to_string()))?;
        if !supported.has(ext) {
            return Err(Error::UnsupportedExtension(ext_name.to_string(), name.to_string()));
        }
        if on {
            exts.enable(ext);
        } else {
            exts.disable(ext);
        }
    }
    Ok(FormatSpec { name: name.to_string(), extensions: exts })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_specs() {
        let s = parse_format_spec("markdown-smart+mark", true).unwrap();
        assert_eq!(s.name, "markdown");
        assert!(!s.extensions.has(SMART));
        assert!(s.extensions.has(MARK));
        assert!(s.extensions.has(FOOTNOTES));
        assert!(matches!(parse_format_spec("nope", true), Err(Error::UnknownReader(_))));
        assert!(matches!(parse_format_spec("pdf", true), Err(Error::UnknownReader(_))));
        assert!(parse_format_spec("pdf", false).is_ok());
    }
}
