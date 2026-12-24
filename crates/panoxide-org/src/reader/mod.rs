//! Org mode reader.
//!
//! The text is split into headlines and blocks line by line; inline markup is
//! parsed by recursive descent. Links to targets and footnotes that may be
//! defined later become placeholders, which `resolve` replaces at the end.

mod block;
mod cite;
mod headline;
mod inline;
mod keyword;
mod latex;
mod resolve;
mod source;
mod table;

use panoxide_core::ast::*;
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::{ext, util, Env, Error, Extensions, Input, ReaderOptions, Result};
use source::Source;
use std::collections::HashMap;

/// Reads `org`.
pub fn read_org(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = input.text();
    let mut r = Reader::new(opts, env);
    let text = source::expand_tabs(&text, r.tab_stop);
    r.inline.allowance = allowance(&text);
    r.end_line = text.matches('\n').count() + 2;
    let mut blocks = r.document(&Source::new(&text), block::Context::Normal);
    r.resolve(&mut blocks);
    if let Some(e) = r.error {
        return Err(e);
    }
    let meta = r.take_meta();
    Ok(Pandoc::new(meta, blocks))
}

fn allowance(text: &str) -> usize {
    1_000_000 + 64 * text.len()
}

/// Lists and blocks nested deeper than this are refused.
const MAX_DEPTH: usize = 200;

/// Export settings from `#+OPTIONS:`.
#[derive(Clone)]
struct Settings {
    archived: Archived,
    drawers: Drawers,
    emphasis: bool,
    entities: bool,
    footnotes: bool,
    headline_levels: usize,
    planning: bool,
    preserve_breaks: bool,
    smart_quotes: bool,
    special_strings: bool,
    sub_superscripts: SubSuperscripts,
    tables: bool,
    tags: bool,
    todo: bool,
    tex: Tex,
    with_author: bool,
    with_creator: bool,
    with_email: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Archived {
    Yes,
    No,
    HeadlineOnly,
}

#[derive(Clone, PartialEq)]
enum Drawers {
    Except(Vec<String>),
    Only(Vec<String>),
}

#[derive(Clone, Copy, PartialEq)]
enum SubSuperscripts {
    Yes,
    No,
    Braces,
}

#[derive(Clone, Copy, PartialEq)]
enum Tex {
    Yes,
    No,
    Verbatim,
}

struct Reader<'e> {
    env: &'e mut Env,
    settings: Settings,
    fancy_lists: bool,
    task_lists: bool,
    citations: bool,
    extensions: Extensions,
    columns: usize,
    ids: UsedIdentifiers,
    /// Whether the title has its identifier, which headings then avoid.
    title_id: bool,
    /// States that mean "open" and "done", from `#+TODO:`.
    todo_states: Vec<(String, bool)>,
    custom_todo_states: bool,
    exclude_tags: Option<Vec<String>>,
    select_tags: Option<Vec<String>>,
    macros: HashMap<String, String>,
    macro_depth: usize,
    link_abbreviations: HashMap<String, String>,
    /// Anchor names and their identifiers.
    anchors: HashMap<String, String>,
    notes: HashMap<String, Vec<Block>>,
    meta: Meta,
    inline: inline::State,
    include_stack: Vec<String>,
    /// Whether an included file ended within an element.
    broken_include: bool,
    /// Properties at the top of the document.
    document_properties: Vec<(String, String)>,
    tab_stop: usize,
    /// Number of the line after the last one, where headings get identifiers.
    end_line: usize,
    /// First line of the enclosing element in its source, to locate warnings.
    chunk: Option<usize>,
    in_list: bool,
    depth: usize,
    error: Option<Error>,
}

impl<'e> Reader<'e> {
    fn new(opts: &ReaderOptions, env: &'e mut Env) -> Self {
        let smart = opts.has(ext::SMART);
        Reader {
            env,
            settings: Settings {
                archived: Archived::HeadlineOnly,
                drawers: Drawers::Except(vec!["LOGBOOK".into()]),
                emphasis: true,
                entities: true,
                footnotes: true,
                headline_levels: 3,
                planning: false,
                preserve_breaks: false,
                smart_quotes: smart || opts.has(ext::SMART_QUOTES),
                special_strings: smart || opts.has(ext::SPECIAL_STRINGS),
                sub_superscripts: SubSuperscripts::Yes,
                tables: true,
                tags: true,
                todo: true,
                tex: Tex::Yes,
                with_author: true,
                with_creator: true,
                with_email: true,
            },
            fancy_lists: opts.has(ext::FANCY_LISTS),
            task_lists: opts.has(ext::TASK_LISTS),
            citations: opts.has(ext::CITATIONS),
            extensions: opts.extensions,
            columns: opts.columns,
            ids: UsedIdentifiers::new(),
            title_id: false,
            todo_states: vec![("TODO".into(), false), ("DONE".into(), true)],
            custom_todo_states: false,
            exclude_tags: None,
            select_tags: None,
            macros: HashMap::new(),
            macro_depth: 0,
            link_abbreviations: HashMap::new(),
            anchors: HashMap::new(),
            notes: HashMap::new(),
            meta: Meta::new(),
            inline: inline::State::default(),
            include_stack: Vec::new(),
            broken_include: false,
            document_properties: Vec::new(),
            tab_stop: if opts.preserve_tabs { 0 } else { opts.tab_stop },
            end_line: 0,
            chunk: None,
            in_list: false,
            depth: 0,
            error: None,
        }
    }

    /// Records the first error; parsing goes on but the result is discarded.
    fn fail(&mut self, e: Error) {
        self.error.get_or_insert(e);
    }

    /// Runs `f` one nesting level deeper, or gives up when that is too deep.
    fn nested<T: Default>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        if self.depth >= MAX_DEPTH {
            self.fail(Error::not_implemented("Org elements nested this deeply"));
            return T::default();
        }
        self.depth += 1;
        let out = f(self);
        self.depth -= 1;
        out
    }

    fn claim_title_id(&mut self) {
        if !std::mem::replace(&mut self.title_id, true) {
            if let Some(MetaValue::MetaInlines(title)) = self.meta.get("title").cloned() {
                self.heading_id(&title);
            } else {
                self.ids.insert("section".into());
            }
        }
    }

    /// Records an identifier given in the document.
    fn claim_id(&mut self, id: &str) {
        self.claim_title_id();
        if !self.ids.insert(id.to_string()) {
            let line = self.end_line;
            self.env.warn(format!("Duplicate identifier '{id}' at {}line {line} column 1", self.source_name()));
        }
    }

    /// Name of the file being read, with a space after it.
    fn source_name(&self) -> String {
        let main = || self.env.sources.first().map(|s| &s.0).filter(|s| !s.is_empty());
        self.include_stack.last().or_else(main).map_or(String::new(), |name| format!("{name} "))
    }

    /// Identifier for a heading, unique within the document.
    fn heading_id(&mut self, content: &[Inline]) -> String {
        self.claim_title_id();
        util::heading_identifier(content, self.extensions)
            .map_or(String::new(), |id| self.ids.unique(&id))
    }
}

#[cfg(test)]
mod tests;
