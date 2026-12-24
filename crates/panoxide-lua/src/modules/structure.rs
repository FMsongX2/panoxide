//! `pandoc.structure`

use crate::func::{Args, Func};
use crate::lua::*;
use crate::options::{default_writer_options, extensions_from_names, peek_writer_options};
use crate::peek::*;
use crate::show::{record, Show};
use crate::types::*;
use crate::userdata::*;
use panoxide_core::ast::*;
use panoxide_core::ext;
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::util::{auto_identifier, gfm_identifier};
use panoxide_writer::chunks::{split_into_chunks, Chunk, ChunkedDoc};
use panoxide_writer::toc::{toc_to_list, toc_tree, TocEntry};
use panoxide_writer::SectionOptions;
use std::ffi::c_int;
use std::rc::Rc;
use std::sync::LazyLock;

/// Blocks, or the blocks of a document.
fn peek_body(l: Lua, i: c_int) -> Peek<Vec<Block>> {
    or_else(peek_ud::<Pandoc>(l, i).map(|d| d.blocks), || peek_blocks_fuzzy(l, i))
}

/// Reads an optional field of an options table or object; mismatches count as unset.
fn field<T>(l: Lua, i: c_int, name: &str, f: impl Fn(Lua, c_int) -> Peek<T>) -> LuaResult<Option<T>> {
    if l.is_none_or_nil(i) {
        return Ok(None);
    }
    l.get_field(i, name)?;
    let r = force(optional(f(l, l.top())));
    l.pop(1);
    r
}

#[derive(Default)]
struct ChunkOptions {
    path_template: Option<String>,
    number_sections: bool,
    base_level: Option<i64>,
    chunk_level: Option<i64>,
}

fn peek_chunk_options(l: Lua, i: c_int) -> Peek<ChunkOptions> {
    if l.ty(i) != LUA_TTABLE {
        return raise_mismatch(l, "table", i);
    }
    Ok(ChunkOptions {
        path_template: peek_optional_field(l, i, "path_template", peek_text)?,
        number_sections: peek_optional_field(l, i, "number_sections", peek_bool)?.unwrap_or(false),
        base_level: peek_optional_field(l, i, "base_heading_level", peek_int)?,
        chunk_level: peek_optional_field(l, i, "chunk_level", peek_int)?,
    })
}

fn peek_optional_field<T>(l: Lua, i: c_int, name: &str, f: impl Fn(Lua, c_int) -> Peek<T>) -> Peek<Option<T>> {
    peek_field(l, i, name, |l, i| if l.is_none_or_nil(i) { Ok(None) } else { f(l, i).map(Some) })
}

#[derive(Clone)]
struct LuaChunkedDoc(Rc<ChunkedDoc>);

impl UserData for LuaChunkedDoc {
    fn ty() -> &'static UdType<LuaChunkedDoc> {
        static T: LazyLock<UdType<LuaChunkedDoc>> = LazyLock::new(|| {
            UdType::<LuaChunkedDoc>::new(c"ChunkedDoc")
                .readonly("chunks", |l, d| {
                    let all: Vec<usize> = (0..d.0.chunks.len()).collect();
                    let contents: Vec<_> = d.0.chunks.iter().map(|c| Rc::new(c.contents.clone())).collect();
                    crate::push::push_seq(l, &all, |l, i| push_ud(l, LuaChunk::new(&d.0, &contents, *i, Links::All)))
                        .map(|_| 1)
                })
                .readonly("meta", |l, d| push_meta(l, &d.0.meta).map(|_| 1))
                .readonly("toc", |l, d| {
                    let root = TocEntry {
                        title: vec![],
                        number: None,
                        id: String::new(),
                        path: "#".into(),
                        level: 0,
                        children: vec![],
                    };
                    push_toc(l, &root, &d.0.toc).map(|_| 1)
                })
        });
        &T
    }
}

/// Pushes a table with the entry's fields at index 0 and its children in the list part.
fn push_toc(l: Lua, entry: &TocEntry, children: &[TocEntry]) -> LuaResult<()> {
    crate::push::push_seq(l, children, |l, c| push_toc(l, c, &c.children))?;
    l.need(4)?;
    l.new_table(0, 5);
    push_inlines(l, &entry.title)?;
    l.raw_set_field(-2, "title");
    if let Some(n) = &entry.number {
        l.push_str(n);
        l.raw_set_field(-2, "number");
    }
    for (k, v) in [("id", &entry.id), ("path", &entry.path)] {
        l.push_str(v);
        l.raw_set_field(-2, k);
    }
    l.push_int(entry.level);
    l.raw_set_field(-2, "level");
    l.raw_seti(-2, 0);
    Ok(())
}

/// A chunk of a document with the chunks it is related to.
#[derive(Clone)]
struct LuaChunk {
    heading: Vec<Inline>,
    id: String,
    level: i64,
    number: i64,
    section_number: Option<String>,
    path: String,
    up: Option<Rc<LuaChunk>>,
    prev: Option<Rc<LuaChunk>>,
    next: Option<Rc<LuaChunk>>,
    unlisted: bool,
    contents: Rc<Vec<Block>>,
}

/// Which relations of a chunk are known. Those of a related chunk are only partly.
#[derive(Clone, Copy, PartialEq)]
enum Links {
    Up,
    UpAndPrev,
    All,
}

impl LuaChunk {
    fn new(doc: &ChunkedDoc, contents: &[Rc<Vec<Block>>], index: usize, links: Links) -> LuaChunk {
        let c: &Chunk = &doc.chunks[index];
        let related = |i: Option<usize>, links| i.map(|i| Rc::new(LuaChunk::new(doc, contents, i, links)));
        LuaChunk {
            heading: c.heading.clone(),
            id: c.id.clone(),
            level: c.level,
            number: c.number as i64,
            section_number: c.section_number.clone(),
            path: c.path.clone(),
            up: related(c.up, Links::Up),
            prev: related(c.prev.filter(|_| links != Links::Up), Links::Up),
            next: related(c.next.filter(|_| links == Links::All), Links::UpAndPrev),
            unlisted: c.unlisted,
            contents: contents[index].clone(),
        }
    }
}

impl Show for LuaChunk {
    fn show(&self, out: &mut String, atomic: bool) {
        record(
            out,
            atomic,
            "Chunk",
            &[
                ("chunkHeading", &self.heading),
                ("chunkId", &self.id),
                ("chunkLevel", &self.level),
                ("chunkNumber", &self.number),
                ("chunkSectionNumber", &self.section_number),
                ("chunkPath", &self.path),
                ("chunkUp", &self.up.as_deref().cloned()),
                ("chunkPrev", &self.prev.as_deref().cloned()),
                ("chunkNext", &self.next.as_deref().cloned()),
                ("chunkUnlisted", &self.unlisted),
                ("chunkContents", &*self.contents),
            ],
        )
    }
}

fn push_related(l: Lua, c: &Option<Rc<LuaChunk>>) -> LuaResult<c_int> {
    match c {
        Some(c) => push_ud(l, (**c).clone())?,
        None => l.push_nil(),
    }
    Ok(1)
}

fn peek_related(l: Lua, i: c_int) -> LuaResult<Option<Rc<LuaChunk>>> {
    if l.is_none_or_nil(i) {
        return Ok(None);
    }
    force(peek_ud::<LuaChunk>(l, i)).map(|c| Some(Rc::new(c)))
}

macro_rules! assign {
    ($field:ident, $peek:expr) => {
        |l, i, mut c| {
            c.$field = force($peek(l, i))?;
            Ok(c)
        }
    };
}

impl UserData for LuaChunk {
    fn ty() -> &'static UdType<LuaChunk> {
        static T: LazyLock<UdType<LuaChunk>> = LazyLock::new(|| {
            fn text(l: Lua, s: &str) -> LuaResult<c_int> {
                l.push_str(s);
                Ok(1)
            }
            fn int(l: Lua, n: i64) -> LuaResult<c_int> {
                l.push_int(n);
                Ok(1)
            }
            fn optional_text(l: Lua, i: c_int) -> Peek<Option<String>> {
                if l.is_none_or_nil(i) {
                    Ok(None)
                } else {
                    peek_text(l, i).map(Some)
                }
            }
            UdType::<LuaChunk>::new(c"Chunk")
                .op("__tostring", |l| {
                    l.push_str(&Args::new(l, "").req(1, "chunk", peek_ud::<LuaChunk>)?.show_string());
                    Ok(1)
                })
                .prop("heading", |l, c| push_inlines(l, &c.heading).map(|_| 1), assign!(heading, peek_inlines_fuzzy))
                .prop("id", |l, c| text(l, &c.id), assign!(id, peek_text))
                .prop("level", |l, c| int(l, c.level), assign!(level, peek_int))
                .prop("number", |l, c| int(l, c.number), assign!(number, peek_int))
                .prop(
                    "section_number",
                    |l, c| match &c.section_number {
                        Some(n) => text(l, n),
                        None => {
                            l.push_nil();
                            Ok(1)
                        }
                    },
                    assign!(section_number, optional_text),
                )
                .prop("path", |l, c| text(l, &c.path), assign!(path, peek_text))
                .prop(
                    "up",
                    |l, c| push_related(l, &c.up),
                    |l, i, mut c| {
                        c.up = peek_related(l, i)?;
                        Ok(c)
                    },
                )
                .prop(
                    "prev",
                    |l, c| push_related(l, &c.prev),
                    |l, i, mut c| {
                        c.prev = peek_related(l, i)?;
                        Ok(c)
                    },
                )
                .prop(
                    "next",
                    |l, c| push_related(l, &c.next),
                    |l, i, mut c| {
                        c.next = peek_related(l, i)?;
                        Ok(c)
                    },
                )
                .prop(
                    "unlisted",
                    |l, c| {
                        l.push_bool(c.unlisted);
                        Ok(1)
                    },
                    assign!(unlisted, peek_bool),
                )
                .prop(
                    "contents",
                    |l, c| push_blocks(l, &c.contents).map(|_| 1),
                    |l, i, mut c| {
                        c.contents = Rc::new(force(peek_blocks_fuzzy(l, i))?);
                        Ok(c)
                    },
                )
        });
        &T
    }
}

pub static FUNCTIONS: &[Func] = &[
    Func::new("make_sections", |l| {
        let blocks = Args::new(l, "make_sections").req(1, "blocks", peek_body)?;
        let options = l.ty(2) == LUA_TUSERDATA;
        let slide_level = field(l, 2, "slide_level", peek_int)?.map(|n| {
            // Zero asks for the level to be determined from the content.
            if n == 0 {
                panoxide_writer::slide_level(&blocks)
            } else {
                n
            }
        });
        let opts = SectionOptions {
            number_sections: field(l, 2, "number_sections", peek_bool)?.unwrap_or(false),
            base_level: if options { None } else { field(l, 2, "base_level", peek_int)? },
            slide_level,
            ..Default::default()
        };
        push_blocks(l, &panoxide_writer::make_sections(&opts, blocks)).map(|_| 1)
    }),
    Func::new("slide_level", |l| {
        let blocks = Args::new(l, "slide_level").req(1, "blocks", peek_body)?;
        l.push_int(panoxide_writer::slide_level(&blocks));
        Ok(1)
    }),
    Func::new("split_into_chunks", |l| {
        let a = Args::new(l, "split_into_chunks");
        let doc = a.req(1, "doc", peek_pandoc)?;
        let o = a.opt(2, "opts", peek_chunk_options)?.unwrap_or_default();
        let template = o.path_template.as_deref().unwrap_or("chunk-%n");
        let chunked = split_into_chunks(template, o.number_sections, o.base_level, o.chunk_level.unwrap_or(1), doc);
        push_ud(l, LuaChunkedDoc(Rc::new(chunked))).map(|_| 1)
    }),
    Func::new("table_of_contents", |l| {
        let a = Args::new(l, "table_of_contents");
        let source = a.req(1, "toc_source", |l, i| {
            let toc = peek_ud::<LuaChunkedDoc>(l, i).map(Err);
            or_else(or_else(toc, || peek_body(l, i).map(Ok)), || mismatch(l, "ChunkedDoc", i))
        })?;
        let opts = a.opt(2, "opts", peek_writer_options)?.unwrap_or_else(default_writer_options).opts;
        let list = match source {
            Err(chunked) => toc_to_list(&chunked.0.toc, opts.toc_depth, opts.number_sections),
            Ok(blocks) => {
                let o = SectionOptions { number_sections: opts.number_sections, ..Default::default() };
                let sections = panoxide_writer::make_sections(&o, blocks);
                toc_to_list(&toc_tree(&sections), opts.toc_depth, opts.number_sections)
            }
        };
        push_ud(l, list).map(|_| 1)
    }),
    Func::new("unique_identifier", |l| {
        let a = Args::new(l, "unique_identifier");
        let inlines = a.req(1, "inlines", peek_inlines_fuzzy)?;
        let used = a.opt(2, "used", |l, i| peek_pairs(l, i, peek_text, peek_bool))?.unwrap_or_default();
        let exts = a.opt(3, "exts", |l, i| peek_list(l, i, peek_text))?;
        let exts = exts.map(|e| extensions_from_names(&e)).unwrap_or_default();
        let ascii = exts.has(ext::ASCII_IDENTIFIERS);
        let base = if exts.has(ext::GFM_AUTO_IDENTIFIERS) {
            gfm_identifier(&inlines, ascii)
        } else {
            auto_identifier(&inlines, ascii)
        };
        let mut used: UsedIdentifiers = used.into_iter().filter(|kv| kv.1).map(|kv| kv.0).collect();
        l.push_str(&used.unique(&base));
        Ok(1)
    }),
];

pub fn push(l: Lua) -> LuaResult<()> {
    super::push_functions(l, FUNCTIONS);
    Ok(())
}
