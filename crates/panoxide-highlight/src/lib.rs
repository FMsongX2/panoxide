//! Syntax highlighting. Tokenization follows KDE's documented syntax-definition
//! format; output layout is matched to pandoc by observation.

mod adjust;
mod definition;
mod format;
mod index;
mod regex;
mod registry;
mod style;
mod style_data;
mod tokenizer;

pub use format::{HtmlBlock, HtmlInline};
use panoxide_core::ast::Attr;
use registry::Failure;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Token classes, in the order pandoc lists them in style definitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TokenType {
    Keyword,
    DataType,
    DecVal,
    BaseN,
    Float,
    Constant,
    Char,
    SpecialChar,
    String,
    VerbatimString,
    SpecialString,
    Import,
    Comment,
    Documentation,
    Annotation,
    CommentVar,
    Other,
    Function,
    Variable,
    ControlFlow,
    Operator,
    BuiltIn,
    Extension,
    Preprocessor,
    Attribute,
    RegionMarker,
    Information,
    Warning,
    Alert,
    Error,
    Normal,
}

pub type Token = (TokenType, String);
pub type SourceLine = Vec<Token>;

/// Appearance of one token class; colors are `#rrggbb`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TokenStyle {
    pub color: Option<String>,
    pub background: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Style {
    pub tokens: Vec<(TokenType, TokenStyle)>,
    pub default_color: Option<String>,
    pub background: Option<String>,
    pub line_number_color: Option<String>,
    pub line_number_background: Option<String>,
}

/// Which highlighted output to produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// HTML5 on unwrapped lines; see [`html_block`] for the pieces.
    HtmlBlock,
    HtmlInline,
    LatexBlock,
    LatexInline,
    ContextBlock,
    ContextInline,
    TypstBlock,
    TypstInline,
}

/// Adds the definition file at `path` (`--syntax-definition`), replacing one
/// for the same language. The file name determines the language's short name.
pub fn add_syntax_definition(path: &Path) -> Result<(), String> {
    registry::add(path)
}

/// Uses the definition files in `dir` (the `syntax` folder of the user data
/// directory) besides the bundled ones. `PANOXIDE_SYNTAX_DIR` takes precedence.
pub fn set_syntax_directory(dir: &Path) {
    registry::set_directory(dir);
}

/// The directory searched for definition files besides the bundled ones.
pub fn syntax_directory() -> Option<PathBuf> {
    registry::directory()
}

/// A definition file that is not bundled because of its license.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnbundledDefinition {
    /// Commit of KDE's syntax-highlighting repository.
    pub revision: &'static str,
    pub file: &'static str,
    pub sha256: &'static str,
    /// License as stated in the file, or `not stated`.
    pub license: &'static str,
}

/// The files `panoxide install-syntax` downloads.
pub fn unbundled_definitions() -> impl Iterator<Item = UnbundledDefinition> {
    include_str!("../unbundled.txt").lines().filter(|l| !l.starts_with('#')).filter_map(|l| {
        let mut f = l.splitn(4, ' ');
        Some(UnbundledDefinition { revision: f.next()?, file: f.next()?, sha256: f.next()?, license: f.next()? })
    })
}

/// Display name of the syntax for a code block class, found by syntax name
/// (ignoring case) or by lowercase file extension: `hs` is `Haskell`.
pub fn syntax_for(class: &str) -> Option<String> {
    registry::syntax_name(class)
}

/// Whether code of this class can be highlighted, if the definition of its
/// language is installed.
pub fn is_language(class: &str) -> bool {
    registry::find(class).is_some()
}

fn language(attr: &Attr) -> Option<registry::Found> {
    attr.1.iter().find_map(|c| registry::find(c))
}

thread_local! {
    static MISSING: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// Languages that code on this thread needed since the last call, but whose
/// definitions are neither bundled nor installed. Such code is treated like
/// code in an unknown language.
pub fn take_missing_languages() -> Vec<String> {
    MISSING.with(|m| m.take().into_iter().collect())
}

/// Tokenizes code in language `l`; `None` if its definition is not installed.
fn run(l: &registry::Found, code: &str) -> Result<Option<Vec<SourceLine>>, String> {
    match registry::definition(l).and_then(|d| tokenizer::run(d, code)) {
        Ok(lines) => Ok(Some(lines)),
        Err(Failure::Invalid(e)) => Err(e),
        Err(Failure::Missing(short)) => {
            MISSING.with(|m| m.borrow_mut().insert(short));
            Ok(None)
        }
    }
}

/// Like [`tokenize`]; the error is the text pandoc prints below "Could not
/// highlight code block", after which it writes the code unhighlighted.
pub fn try_tokenize(attr: &Attr, code: &str) -> Result<Option<Vec<SourceLine>>, String> {
    language(attr).map_or(Ok(None), |l| run(&l, code))
}

/// Tokenizes `code` in the language named by the first known class of `attr`.
/// `None` when no class names a known language, or its definition is missing
/// (see [`take_missing_languages`]).
pub fn tokenize(attr: &Attr, code: &str) -> Option<Vec<SourceLine>> {
    try_tokenize(attr, code).ok().flatten()
}

/// `code` as lines of a single `Normal` token.
fn plain(code: &str) -> Vec<SourceLine> {
    tokenizer::lines(code)
        .map(|l| if l.is_empty() { Vec::new() } else { vec![(TokenType::Normal, l.to_owned())] })
        .collect()
}

/// Tokens of code without a known language where the format highlights it
/// regardless: in HTML if it is numbered, elsewhere if a block has classes.
fn tokens_or_plain(attr: &Attr, code: &str, always: bool) -> Result<Option<(String, Vec<SourceLine>)>, String> {
    if let Some(l) = language(attr) {
        if let Some(lines) = run(&l, code)? {
            return Ok(Some((l.short, lines)));
        }
    }
    let forced = always || attr.1.iter().any(|c| format::is_number_class(c));
    Ok(forced.then(|| (String::new(), plain(code))))
}

/// The pieces of a highlighted HTML block. `attr` must carry the block's id
/// (`cb1`, … if it has none). `html4` omits the ARIA attributes.
pub fn html_block(attr: &Attr, code: &str, id_prefix: &str, html4: bool) -> Result<Option<HtmlBlock>, String> {
    let found = tokens_or_plain(attr, code, false)?;
    Ok(found.map(|(language, lines)| format::html_block(attr, &language, &lines, id_prefix, html4)))
}

/// The pieces of highlighted inline code in HTML.
pub fn html_inline(attr: &Attr, code: &str, id_prefix: &str) -> Result<Option<HtmlInline>, String> {
    let found = tokens_or_plain(attr, code, false)?;
    Ok(found.map(|(language, lines)| format::html_inline(attr, &language, &lines, id_prefix)))
}

/// Highlighted markup for `target`, honouring `numberLines`, `startFrom` and
/// the element's own id/classes. `Ok(None)` if the format writes this code
/// unhighlighted; errors as for [`try_tokenize`]. LaTeX, ConTeXt and Typst
/// markup does not include the anchor for the element's id.
pub fn try_format(target: Target, attr: &Attr, code: &str, id_prefix: &str) -> Result<Option<String>, String> {
    let tokens = |always| Ok::<_, String>(tokens_or_plain(attr, code, always)?.map(|t| t.1));
    Ok(match target {
        Target::HtmlBlock => html_block(attr, code, id_prefix, false)?.map(|b| b.render()),
        Target::HtmlInline => html_inline(attr, code, id_prefix)?.map(|i| i.render()),
        Target::LatexBlock => tokens(!attr.1.is_empty())?.map(|l| format::latex_block(attr, &l)),
        Target::LatexInline => tokens(false)?.map(|l| format::latex_inline(&l)),
        Target::ContextBlock => tokens(false)?.map(|l| format::context_block(attr, &l)),
        Target::ContextInline => tokens(false)?.map(|l| format::context_inline(&l)),
        Target::TypstBlock => tokens(true)?.map(|l| format::typst_block(attr, &l)),
        Target::TypstInline => tokens(true)?.map(|l| format::typst_inline(&l)),
    })
}

/// [`try_format`] without the reason for a failure.
pub fn format(target: Target, attr: &Attr, code: &str, id_prefix: &str) -> Option<String> {
    try_format(target, attr, code, id_prefix).ok().flatten()
}

/// The `\*[KeywordTok "…"]` strings groff `ms` output consists of, one line per
/// source line; `escape` is the writer's escaping of text.
pub fn format_ms(attr: &Attr, code: &str, escape: &dyn Fn(&str) -> String) -> Result<Option<String>, String> {
    let found = tokens_or_plain(attr, code, false)?;
    Ok(found.map(|(_, lines)| format::ms_tokens(&lines, escape)))
}

/// First line number of a numbered code block (`numberLines`/`startFrom`).
pub fn first_line_number(attr: &Attr) -> Option<i64> {
    Some(format::numbering(attr)).filter(|n| n.enabled).map(|n| n.start)
}

/// Registers a `.theme` file by its contents; [`style`] then finds it under `name`.
pub fn add_style(name: &str, json: &str) -> Result<(), String> {
    style::add(name, json)
}

/// A built-in style by name, or a KDE theme file by path (`*.theme`). The
/// error is the message pandoc prints.
pub fn style(name: &str) -> Result<Style, String> {
    style::load(name)
}

/// Built-in styles in the order of `--list-highlight-styles`.
pub fn style_names() -> &'static [&'static str] {
    &style_data::NAMES
}

/// The JSON printed by `--print-highlight-style`, without a final newline.
pub fn style_to_json(style: &Style) -> String {
    style::to_json(style)
}

/// CSS printed in the `highlighting-css` template variable.
pub fn style_to_css(style: &Style) -> String {
    style::to_css(style)
}

/// LaTeX macros printed in the `highlighting-macros` template variable.
pub fn style_to_latex(style: &Style) -> String {
    style::to_latex(style)
}

/// ConTeXt commands printed in the `highlighting-commands` template variable.
pub fn style_to_context(style: &Style) -> String {
    style::to_context(style)
}

/// groff macros printed in the `highlighting-macros` template variable of ms.
pub fn style_to_ms(style: &Style) -> String {
    style::to_ms(style)
}

/// Typst functions printed in the `highlighting-definitions` template variable.
pub fn style_to_typst(style: &Style) -> String {
    style::to_typst(style)
}

/// Languages known to the highlighter, as `pandoc --list-highlight-languages`
/// prints them. Some may need their definition installed first.
pub fn languages() -> Vec<String> {
    registry::short_names()
}
