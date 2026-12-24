//! Reader for DocBook 4 and 5.

mod blocks;
mod inlines;
mod table;

use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, trim_inlines};
use panoxide_core::walk::map_blocks;
use panoxide_core::xml::{expand_tabs, parse_nodes, Element, Node};
use panoxide_core::{Env, Input, ReaderOptions, Result};
use std::borrow::Cow;
use std::collections::HashMap;

/// Reads `docbook`.
pub fn read_docbook(input: &Input, opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let nodes = parse_nodes(&instructions_to_elements(&expand_tabs(&input.text(), opts)), opts, true)?;
    let mut reader = Reader {
        ids: HashMap::new(),
        level: 0,
        in_book: false,
        metadata_allowed: false,
        single_quotes: false,
        literal_layout: false,
        meta: Meta::new(),
    };
    nodes.iter().filter_map(Node::elem).for_each(|e| reader.index_ids(e));
    let mut doc = Pandoc::new(Meta::new(), reader.document_blocks(&nodes));
    // Parts are above chapters, which are otherwise at level 1.
    let mut top = 1;
    map_blocks(&mut doc, |b| {
        if let Block::Header(level, ..) = b {
            top = top.min(*level);
        }
    });
    if top < 1 {
        map_blocks(&mut doc, |b| {
            if let Block::Header(level, ..) = b {
                *level += 1 - top;
            }
        });
    }
    doc.meta = reader.meta;
    Ok(doc)
}

/// Turns the processing instructions with a meaning for the reader into
/// elements named `pi-...`, even inside comments and CDATA sections.
fn instructions_to_elements(text: &str) -> Cow<'_, str> {
    if !text.contains("<?asciidoc-br") && !text.contains("<?dbfo") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 64);
    let mut rest = text;
    while let Some(i) = rest.find("<?") {
        let (before, tail) = rest.split_at(i);
        out.push_str(before);
        let body = &tail[2..];
        let name = &body[..body.find(|c: char| !c.is_alphanumeric() && c != '-').unwrap_or(body.len())];
        if name == "asciidoc-br" || name == "dbfo" {
            let end = body.find("?>").unwrap_or(body.len());
            out.push_str("<pi-");
            out.push_str(&body[..end]);
            out.push_str("/>");
            rest = body.get(end + 2..).unwrap_or_default();
        } else {
            out.push_str("<?");
            rest = body;
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

struct Reader<'a> {
    /// First element with each identifier, for cross references.
    ids: HashMap<&'a str, &'a Element>,
    /// Nesting depth of the current section, not counting the enclosing chapter.
    level: i64,
    in_book: bool,
    /// Whether articles, books and info elements add to the metadata here.
    metadata_allowed: bool,
    /// Whether the next level of quotation uses single quotes.
    single_quotes: bool,
    /// Whether spaces and line breaks are significant.
    literal_layout: bool,
    meta: Meta,
}

/// Elements that interrupt a paragraph.
fn is_block_element(name: &str) -> bool {
    matches!(
        name,
        "abstract"
            | "ackno"
            | "answer"
            | "appendix"
            | "area"
            | "areaset"
            | "areaspec"
            | "article"
            | "attribution"
            | "authorinitials"
            | "bibliodiv"
            | "biblioentry"
            | "bibliography"
            | "bibliomisc"
            | "bibliomixed"
            | "blockquote"
            | "book"
            | "bridgehead"
            | "calloutlist"
            | "caption"
            | "caution"
            | "chapter"
            | "danger"
            | "epigraph"
            | "example"
            | "figure"
            | "formalpara"
            | "glossary"
            | "glossdiv"
            | "glosslist"
            | "glosssee"
            | "glossseealso"
            | "important"
            | "index"
            | "informalexample"
            | "informalfigure"
            | "informaltable"
            | "itemizedlist"
            | "literallayout"
            | "mediaobject"
            | "note"
            | "orderedlist"
            | "para"
            | "part"
            | "preface"
            | "procedure"
            | "programlisting"
            | "qandadiv"
            | "question"
            | "refsect1"
            | "refsect2"
            | "refsect3"
            | "refsection"
            | "screen"
            | "sect1"
            | "sect2"
            | "sect3"
            | "sect4"
            | "sect5"
            | "section"
            | "simpara"
            | "simplesect"
            | "substeps"
            | "subtitle"
            | "table"
            | "tip"
            | "title"
            | "titleabbrev"
            | "toc"
            | "variablelist"
            | "warning"
    ) || is_info(name)
}

/// Containers of metadata, which produce no output.
fn is_info(name: &str) -> bool {
    matches!(
        name,
        "info"
            | "appendixinfo"
            | "articleinfo"
            | "bookinfo"
            | "chapterinfo"
            | "glossaryinfo"
            | "partinfo"
            | "refsect1info"
            | "refsect2info"
            | "refsect3info"
            | "refsectioninfo"
            | "sect1info"
            | "sect2info"
            | "sect3info"
            | "sect4info"
            | "sect5info"
            | "sectioninfo"
    )
}

/// Elements that produce no output wherever they occur.
fn is_ignored(name: &str) -> bool {
    matches!(
        name,
        "toc"
            | "index"
            | "title"
            | "titleabbrev"
            | "subtitle"
            | "authorinitials"
            | "area"
            | "areaset"
            | "areaspec"
            | "caption"
            | "attribution"
    ) || is_info(name)
}

fn id_attr(e: &Element) -> Attr {
    Attr(e.attr_or_empty("id").to_string(), Vec::new(), Vec::new())
}

/// The `role` attribute, unless it is empty.
fn role(e: &Element) -> Option<&str> {
    e.attr("role").filter(|r| !r.is_empty())
}

fn words(s: &str) -> Vec<String> {
    s.split_whitespace().map(String::from).collect()
}

fn wrapper(role: &str) -> Attr {
    Attr(
        String::new(),
        Vec::new(),
        vec![("wrapper".to_string(), "1".to_string()), ("role".to_string(), role.to_string())],
    )
}

/// Records the role in an attribute unless a nested element already did.
fn add_role(attr: &mut Attr, role: &str) {
    if !attr.2.iter().any(|(k, _)| k == "role") {
        attr.2.insert(0, ("role".to_string(), role.to_string()));
    }
}

impl<'a> Reader<'a> {
    fn index_ids(&mut self, e: &'a Element) {
        self.ids.entry(e.attr_or_empty("id")).or_insert(e);
        e.elements().for_each(|c| self.index_ids(c));
    }

    /// Metadata among the children of an article, book or their info element.
    fn document_metadata(&mut self, e: &Element) {
        match e.name.as_str() {
            _ if !self.metadata_allowed => return,
            "article" | "book" => self.in_book = e.is("book"),
            "info" | "articleinfo" | "bookinfo" => {}
            _ => return,
        }
        e.elements().for_each(|c| self.metadata(c));
    }

    fn metadata(&mut self, e: &Element) {
        let value = match e.name.as_str() {
            "title" | "subtitle" | "date" | "releaseinfo" | "address" | "copyright" | "abstract" => {
                if e.elements().any(|c| is_block_element(&c.name)) {
                    MetaValue::MetaBlocks(self.blocks(&e.nodes))
                } else {
                    MetaValue::MetaInlines(self.trimmed_inlines(&e.nodes))
                }
            }
            "author" => MetaValue::MetaInlines(self.author(e)),
            "authorgroup" => {
                let authors = e.children("author").map(|a| MetaValue::MetaInlines(self.author(a))).collect();
                self.meta.insert("author".to_string(), MetaValue::MetaList(authors));
                return;
            }
            _ => return,
        };
        self.meta.insert(e.name.clone(), value);
    }

    fn author(&mut self, e: &Element) -> Vec<Inline> {
        let mut out = Vec::new();
        for (i, part) in e.elements().enumerate() {
            if i > 0 {
                push_inline(&mut out, Inline::Space);
            }
            append_inlines(&mut out, self.trimmed_inlines(&part.nodes));
        }
        trim_inlines(&mut out);
        out
    }
}
