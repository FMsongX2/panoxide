//! reStructuredText reader.
//!
//! The input is parsed line by line into blocks. References, footnotes and
//! substitutions become placeholder links that `resolve` replaces once the
//! whole document is known.

mod block;
mod date;
mod directive;
mod inline;
mod list;
mod resolve;
mod table;

use panoxide_core::ast::*;
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::{ext, util, Env, Error, Extensions, Input, ReaderOptions, Result};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Reads `rst`.
pub fn read_rst(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = input.text();
    let tab_stop = if opts.preserve_tabs { 0 } else { opts.tab_stop };
    let source = match opts.preserve_tabs && text.contains('\t') {
        true => block::pad_tabs(&text, opts.tab_stop).into(),
        false => expand_tabs(&text, tab_stop),
    };
    let mut r = Reader::new(&source, opts, env);
    let lines: Vec<&str> = source.lines().collect();
    let mut blocks = r.blocks(&lines);
    blocks.extend(r.citation_list());
    r.resolve(&mut blocks);
    if let Some(e) = r.error {
        return Err(e);
    }
    for w in std::mem::take(&mut r.warnings) {
        r.env.warn(w);
    }
    let mut meta = Meta::new();
    if opts.standalone {
        take_metadata(&mut blocks, &mut meta);
    }
    Ok(Pandoc::new(meta, blocks))
}

/// Replaces tabs with spaces up to the next tab stop.
fn expand_tabs(text: &str, tab_stop: usize) -> std::borrow::Cow<'_, str> {
    if tab_stop == 0 || !text.contains('\t') {
        return text.into();
    }
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut col = 0;
    for c in text.chars() {
        match c {
            '\t' => {
                let n = tab_stop - col % tab_stop;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            '\n' => {
                out.push(c);
                col = 0;
            }
            _ => {
                out.push(c);
                col += 1;
            }
        }
    }
    out.into()
}

/// Lists, directives and block quotes nested deeper than this are refused.
const MAX_DEPTH: usize = 200;

/// Where a reference points to.
enum Destination {
    Url(String),
    /// Another reference, by normalized name.
    Alias(String),
}

/// What a substitution reference is replaced with.
enum Substitution {
    Inlines(Vec<Inline>),
    Blocks(Vec<Block>),
}

/// A role defined with the `role` directive.
#[derive(Clone, Default)]
struct Role {
    base: Option<String>,
    format: Option<String>,
    classes: Vec<String>,
}

struct Reader<'e> {
    env: &'e mut Env,
    /// The main text, to locate warnings.
    source: &'e str,
    smart: bool,
    literate: bool,
    extensions: Extensions,
    columns: usize,
    tab_stop: usize,
    ids: UsedIdentifiers,
    /// Header identifiers that no explicit target has replaced.
    generated_ids: HashSet<String>,
    /// Underline characters (and whether overlined) in order of appearance.
    header_styles: Vec<(char, bool)>,
    targets: HashMap<String, Destination>,
    anonymous_targets: Vec<Destination>,
    notes: Vec<(String, String)>,
    /// Citation definitions: label and contents, in alphabetical order.
    citations: BTreeMap<String, Vec<Block>>,
    /// Labels by normalized name.
    citation_keys: HashMap<String, String>,
    substitutions: HashMap<String, Substitution>,
    roles: HashMap<String, Role>,
    default_role: String,
    highlight_language: Option<String>,
    /// Names, as given, and contents of the files being included.
    includes: Vec<(String, std::rc::Rc<str>)>,
    quotes: inline::Quotes,
    in_list: bool,
    /// Whether a literal without an end was read.
    open_literal: bool,
    depth: usize,
    /// Warnings about references, which are only shown without an error.
    warnings: Vec<String>,
    error: Option<Error>,
}

impl<'e> Reader<'e> {
    fn new(source: &'e str, opts: &ReaderOptions, env: &'e mut Env) -> Self {
        Reader {
            env,
            source,
            smart: opts.has(ext::SMART),
            literate: opts.has(ext::LITERATE_HASKELL),
            extensions: opts.extensions,
            columns: opts.columns,
            tab_stop: opts.tab_stop,
            ids: UsedIdentifiers::new(),
            generated_ids: HashSet::new(),
            header_styles: Vec::new(),
            targets: HashMap::new(),
            anonymous_targets: Vec::new(),
            notes: Vec::new(),
            citations: BTreeMap::new(),
            citation_keys: HashMap::new(),
            substitutions: HashMap::new(),
            roles: HashMap::new(),
            default_role: DEFAULT_ROLE.into(),
            highlight_language: None,
            includes: Vec::new(),
            quotes: inline::Quotes::default(),
            in_list: false,
            open_literal: false,
            depth: 0,
            warnings: Vec::new(),
            error: None,
        }
    }

    /// Records the first error; parsing goes on but the result is discarded.
    fn fail(&mut self, e: Error) {
        self.error.get_or_insert(e);
    }

    /// Name of the file being read, empty for standard input.
    fn source_name(&self) -> &str {
        match self.includes.last() {
            Some((name, _)) => name,
            None => self.env.sources.first().map_or("", |s| &s.0),
        }
    }

    /// Describes the position of the first line with text after the one with
    /// byte offset `at`.
    fn position(&self, at: usize) -> String {
        let text = self.includes.last().map_or(self.source, |(_, text)| text);
        let mut line = text[..at].matches('\n').count() + 2;
        let mut rest = text[at..].lines().skip(1);
        loop {
            match rest.next() {
                Some(l) if !l.trim().is_empty() => break,
                Some(_) => line += 1,
                None => {
                    line = text.matches('\n').count() + 2;
                    break;
                }
            }
        }
        let name = self.source_name();
        format!("{name}{}line {line} column 1", if name.is_empty() { "" } else { " " })
    }

    /// Byte offset of `line` in the text being read, if it is a part of it.
    fn offset_of(&self, line: &str) -> usize {
        let text = self.includes.last().map_or(self.source, |(_, text)| text);
        let at = (line.as_ptr() as usize).wrapping_sub(text.as_ptr() as usize);
        if at <= text.len() {
            at
        } else {
            0
        }
    }

    /// Identifier for a heading, unique within the document.
    fn heading_id(&mut self, content: &[Inline]) -> String {
        let Some(base) = util::heading_identifier(content, self.extensions) else { return String::new() };
        let id = self.ids.unique(&base);
        self.generated_ids.insert(id.clone());
        id
    }
}

const DEFAULT_ROLE: &str = "title-reference";

/// Case-insensitive reference name with normalized whitespace.
fn normalize_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for word in name.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().flat_map(char::to_lowercase));
    }
    out
}

/// Turns a lone top-level heading into the title, the next one into the
/// subtitle and a field list after them into metadata.
fn take_metadata(blocks: &mut Vec<Block>, meta: &mut Meta) {
    let mut titles = Vec::new();
    for _ in 0..2 {
        let Some(Block::Header(level, ..)) = blocks.first() else { break };
        let level = *level;
        let count = |l| blocks.iter().filter(|b| matches!(b, Block::Header(n, ..) if *n == l)).count();
        if level != 1 || count(1) != 1 {
            break;
        }
        if let Block::Header(_, _, content) = blocks.remove(0) {
            titles.push(content);
        }
        for b in blocks.iter_mut() {
            if let Block::Header(n, ..) = b {
                *n -= 1;
            }
        }
    }
    if let Some(Block::DefinitionList(_)) = blocks.first() {
        if let Block::DefinitionList(fields) = blocks.remove(0) {
            for (name, values) in fields {
                let key = util::stringify(&name).to_lowercase();
                let mut value: Vec<Block> = values.into_iter().flatten().collect();
                let value = match value.as_mut_slice() {
                    [Block::Plain(i)] => MetaValue::MetaInlines(std::mem::take(i)),
                    _ => MetaValue::MetaBlocks(value),
                };
                meta.entry(key).or_insert(value);
            }
        }
    }
    if let Some(authors) = meta.remove("authors") {
        meta.insert("author".into(), authors);
    }
    if let Some(MetaValue::MetaInlines(i)) = meta.get_mut("author") {
        let names = split_authors(std::mem::take(i));
        meta.insert("author".into(), MetaValue::MetaList(names));
    }
    for (key, content) in ["title", "subtitle"].into_iter().zip(titles) {
        meta.entry(key.into()).or_insert(MetaValue::MetaInlines(content));
    }
}

/// Splits a list of names at semicolons.
fn split_authors(content: Vec<Inline>) -> Vec<MetaValue> {
    let mut out = Vec::new();
    let mut current = Vec::new();
    let mut finish = |mut name: Vec<Inline>| {
        panoxide_core::builder::trim_inlines(&mut name);
        out.push(MetaValue::MetaInlines(name));
    };
    for i in content {
        match i {
            Inline::Str(s) if s.contains(';') => {
                let mut rest = s.as_str();
                while let Some((before, after)) = rest.split_once(';') {
                    current.push(Inline::Str(before.into()));
                    finish(std::mem::take(&mut current));
                    rest = after;
                }
                if !rest.is_empty() {
                    current.push(Inline::Str(rest.into()));
                }
            }
            i => current.push(i),
        }
    }
    finish(current);
    out
}
