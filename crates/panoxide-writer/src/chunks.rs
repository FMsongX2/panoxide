//! Splitting of a document into chunks with files of their own, as in chunked
//! HTML and EPUB.

use crate::sections::{make_sections, SectionOptions};
use crate::toc::{as_section, toc_tree, TocEntry};
use panoxide_core::ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc};
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::util::{auto_identifier, stringify};
use panoxide_core::walk::Visitor;
use std::collections::{HashMap, VecDeque};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chunk {
    pub heading: Vec<Inline>,
    pub id: String,
    /// Level of the heading; 0 for content outside of any chunk's section,
    /// which gets the title of the document as its heading.
    pub level: i64,
    /// Position among all chunks, starting at 1.
    pub number: usize,
    pub section_number: Option<String>,
    pub path: String,
    /// Indices of the related chunks.
    pub up: Option<usize>,
    pub prev: Option<usize>,
    pub next: Option<usize>,
    pub unlisted: bool,
    pub contents: Vec<Block>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChunkedDoc {
    pub meta: Meta,
    pub chunks: Vec<Chunk>,
    /// Table of contents with links to `path#id`.
    pub toc: Vec<TocEntry>,
}

/// Splits a document at the headings up to `level`, like
/// `pandoc.structure.split_into_chunks`. Internal links are adjusted.
///
/// In the path template, `%n` stands for the number of the chunk in three
/// digits, `%s` for its section number, `%h` for the text of the heading and
/// `%i` for the identifier.
pub fn split_into_chunks(
    path_template: &str,
    number_sections: bool,
    base_level: Option<i64>,
    level: i64,
    doc: Pandoc,
) -> ChunkedDoc {
    let opts = SectionOptions { number_sections, base_level, ..Default::default() };
    let mut sections = make_sections(&opts, doc.blocks);
    Identifiers(UsedIdentifiers::new()).blocks(&mut sections);
    let mut toc = toc_tree(&sections);
    let title = match doc.meta.get("title") {
        Some(MetaValue::MetaInlines(v)) => v.clone(),
        Some(MetaValue::MetaString(s)) => vec![Inline::Str(s.clone())],
        Some(MetaValue::MetaBlocks(b)) => panoxide_core::util::blocks_to_inlines(b, &[Inline::Space]),
        _ => Vec::new(),
    };
    let mut s = Splitter { template: path_template, level, title, chunks: Vec::new() };
    s.split(sections);
    let mut chunks = s.chunks;
    for i in 0..chunks.len() {
        chunks[i].prev = i.checked_sub(1);
        chunks[i].next = (i + 1 < chunks.len()).then_some(i + 1);
        chunks[i].up = chunks[i].prev.and_then(|p| match chunks[p].level.cmp(&chunks[i].level) {
            std::cmp::Ordering::Less => Some(p),
            std::cmp::Ordering::Equal => chunks[p].up,
            std::cmp::Ordering::Greater => None,
        });
    }

    let mut ids = Ids::default();
    for c in &mut chunks {
        ids.path.clone_from(&c.path);
        ids.blocks(&mut c.contents);
    }
    let mut links = Links(ids.targets);
    for c in &mut chunks {
        links.blocks(&mut c.contents);
    }
    Links(ids.sections).fix_toc(&mut toc);
    ChunkedDoc { meta: doc.meta, chunks, toc }
}

/// Gives sections without an identifier one made from their heading.
struct Identifiers(UsedIdentifiers);

impl Visitor for Identifiers {
    fn block(&mut self, b: &mut Block) {
        let Some((Attr(id, ..), heading)) = as_section(b) else { return };
        let id = match id.as_str() {
            "" => self.0.unique(&auto_identifier(heading.title, false)),
            id => {
                self.0.insert(id.to_string());
                return;
            }
        };
        if let Block::Div(attr, _) = b {
            attr.0 = id;
        }
    }
}

struct Splitter<'a> {
    template: &'a str,
    level: i64,
    title: Vec<Inline>,
    chunks: Vec<Chunk>,
}

impl Splitter<'_> {
    fn starts_chunk(&self, b: &Block) -> bool {
        as_section(b).is_some_and(|(_, heading)| heading.level <= self.level)
    }

    fn split(&mut self, blocks: Vec<Block>) {
        let mut queue = VecDeque::from(blocks);
        while let Some(first) = queue.front() {
            let number = self.chunks.len() + 1;
            if !self.starts_chunk(first) {
                let mut contents = Vec::new();
                while queue.front().is_some_and(|b| !self.starts_chunk(b)) {
                    contents.extend(queue.pop_front());
                }
                let base = if self.title.is_empty() { String::new() } else { auto_identifier(&self.title, false) };
                let heading = self.title.clone();
                self.push(Chunk { heading, id: format!("{base}-{number}"), number, contents, ..Default::default() });
                continue;
            }
            let Some(Block::Div(attr, mut contents)) = queue.pop_front() else { return };
            let own = contents.iter().position(|b| self.starts_chunk(b)).unwrap_or(contents.len());
            let rest = contents.split_off(own);
            let Some(Block::Header(level, _, heading)) = contents.first() else { return };
            let chunk = Chunk {
                heading: heading.clone(),
                id: attr.0.clone(),
                level: *level,
                number,
                section_number: attr.2.iter().find(|(k, _)| k == "number").map(|(_, v)| v.clone()),
                unlisted: attr.1.iter().any(|c| c == "unlisted"),
                contents: Vec::new(),
                ..Default::default()
            };
            self.push(Chunk { contents: vec![Block::Div(attr, contents)], ..chunk });
            for b in rest.into_iter().rev() {
                queue.push_front(b);
            }
        }
    }

    fn push(&mut self, mut c: Chunk) {
        c.path = chunk_path(self.template, &c);
        self.chunks.push(c);
    }
}

fn chunk_path(template: &str, c: &Chunk) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        match rest.chars().next() {
            Some('n') => out.push_str(&format!("{:03}", c.number)),
            Some('s') if c.level == 0 && c.section_number.is_none() => out.push('0'),
            Some('s') => out.push_str(c.section_number.as_deref().unwrap_or_default()),
            Some('h') => out.push_str(&stringify(&c.heading)),
            Some('i') => out.push_str(&c.id),
            _ => {
                out.push('%');
                continue;
            }
        }
        rest = &rest[1..];
    }
    out.push_str(rest);
    out.retain(|c| c != '/' && c != '\\');
    out
}

/// Paths of the chunks by the identifiers in them; the first one wins.
#[derive(Default)]
struct Ids {
    path: String,
    sections: HashMap<String, String>,
    targets: HashMap<String, String>,
}

impl Ids {
    fn add(&mut self, attr: &Attr) {
        if !attr.0.is_empty() {
            self.targets.entry(attr.0.clone()).or_insert_with(|| self.path.clone());
        }
    }
}

impl Ids {
    fn add_raw(&mut self, format: &str, html: &str) {
        if !matches!(format, "html" | "html4" | "html5") {
            return;
        }
        for id in raw_ids(html) {
            self.targets.entry(id.to_string()).or_insert_with(|| self.path.clone());
        }
    }
}

/// Values of the `id` attributes in raw HTML.
fn raw_ids(html: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            rest = comment.find("-->").map_or("", |i| &comment[i + 3..]);
            continue;
        }
        if !rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        rest = rest.trim_start_matches(|c: char| !c.is_whitespace() && c != '>' && c != '/');
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
            if rest.is_empty() || rest.starts_with('>') {
                break;
            }
            let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '=' | '>' | '/')).unwrap_or(rest.len());
            let (name, after) = rest.split_at(end);
            let Some(value) = after.trim_start().strip_prefix('=') else {
                rest = after;
                continue;
            };
            let value = value.trim_start();
            let (value, after) = match value.chars().next() {
                Some(q @ ('"' | '\'')) => value[1..].split_once(q).unwrap_or((&value[1..], "")),
                _ => value.split_at(value.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(value.len())),
            };
            if name.eq_ignore_ascii_case("id") && !value.is_empty() {
                out.push(value);
            }
            rest = if after.len() < rest.len() { after } else { "" };
        }
    }
    out
}

impl Visitor for Ids {
    fn inline(&mut self, i: &mut Inline) {
        if let Inline::RawInline(format, html) = i {
            self.add_raw(format, html);
        }
        if let Inline::Span(a, _) | Inline::Link(a, ..) | Inline::Image(a, ..) = i {
            self.add(a);
        }
    }
    fn block(&mut self, b: &mut Block) {
        if let Block::Header(_, a, _) | Block::Div(a, _) | Block::Table(a, ..) = b {
            self.add(a);
        }
        if let Block::RawBlock(format, html) = b {
            self.add_raw(format, html);
        }
        if let Block::Div(Attr(id, classes, _), _) = b {
            if classes.iter().any(|c| c == "section") {
                self.sections.entry(id.clone()).or_insert_with(|| self.path.clone());
            }
        }
    }
}

/// Paths by identifier.
struct Links(HashMap<String, String>);

impl Links {
    fn fix(&self, url: &mut String) {
        if let Some(path) = url.strip_prefix('#').and_then(|id| self.0.get(id)) {
            url.insert_str(0, path);
        }
    }

    fn fix_toc(&self, entries: &mut [TocEntry]) {
        for e in entries {
            self.fix(&mut e.path);
            self.fix_toc(&mut e.children);
        }
    }
}

impl Visitor for Links {
    fn inline(&mut self, i: &mut Inline) {
        if let Inline::Link(_, _, target) = i {
            self.fix(&mut target.0);
        }
    }
}
