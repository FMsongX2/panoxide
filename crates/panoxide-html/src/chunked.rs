//! `chunkedhtml`: a zip container with a page for every section, linked to
//! each other.

use crate::document::{write_sections, Page};
use crate::Flavor;
use panoxide_ast::{Block, Inline, Meta, MetaValue, Pandoc, Target};
use panoxide_core::resource::fetch;
use panoxide_core::util::stringify;
use panoxide_core::walk::Visitor;
use panoxide_core::{Env, Output, Result, WriterOptions};
use panoxide_writer::{split_into_chunks, Archive, Chunk, TocEntry};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};
use std::path::{Component, Path};

const INDEX: &str = "index.html";

pub fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let with_template;
    let opts = if opts.standalone() {
        opts
    } else {
        let template = panoxide_template::default_template("chunkedhtml").map(Into::into);
        with_template = WriterOptions { template, ..opts.clone() };
        &with_template
    };
    let mut images = Images::default();
    images.blocks(&mut doc.blocks.clone());

    let chunked = split_into_chunks(&opts.chunk_template, true, Some(1), opts.split_level, doc.clone());
    let title = match doc.meta.get("title") {
        Some(MetaValue::MetaInlines(v)) => v.clone(),
        Some(v) => vec![Inline::Str(panoxide_core::util::stringify_meta(v))],
        None => Vec::new(),
    };
    let chunks = &chunked.chunks;
    let index = (INDEX, title.as_slice());
    let link = |c: &'_ Chunk| (c.path.clone(), c.heading.clone());
    let index_link = || (INDEX.to_string(), title.clone());

    let mut entries = vec![("sitemap.json".to_string(), sitemap(index, &chunked.toc).into_bytes())];
    let page = |title: &[Inline], contents: &[Block], page: Page, env: &mut Env| {
        let mut meta: Meta = chunked.meta.clone();
        meta.insert("pagetitle".into(), MetaValue::MetaString(stringify(title)));
        write_sections(&meta, contents, Some(&page), opts, Flavor::Html5, None, env).map(|out| match out {
            Output::Text(s) => s.into_bytes(),
            Output::Bytes(b) => b,
        })
    };
    let links = chunks.first().map(|c| ("next", link(c))).into_iter().collect();
    let toc = opts.table_of_contents.then_some(chunked.toc.as_slice());
    entries.push((INDEX.into(), page(&title, &[], Page { toc, links }, env)?));
    let mut paths = HashSet::from([INDEX]);
    for c in chunks {
        let related = |i: Option<usize>| i.map(|i| link(&chunks[i]));
        let mut links = vec![
            ("up", related(c.up).unwrap_or_else(index_link)),
            ("top", index_link()),
            ("previous", related(c.prev).unwrap_or_else(index_link)),
        ];
        links.extend(related(c.next).map(|l| ("next", l)));
        let contents = page(&c.heading, &c.contents, Page { toc: None, links }, env)?;
        // With a path template that does not tell chunks apart, the first one wins.
        if paths.insert(&c.path) {
            entries.push((c.path.clone(), contents));
        }
    }
    for path in images.0 {
        let (contents, _) = fetch(&path, env)?;
        entries.push((path, contents));
    }
    Ok(Output::Bytes(Archive { entries }.to_zip()?))
}

/// Relative paths of images inside of the current directory. These are
/// copied; other images are linked to where they are.
#[derive(Default)]
struct Images(BTreeSet<String>);

impl Visitor for Images {
    fn inline(&mut self, i: &mut Inline) {
        if let Inline::Image(_, _, Target(url, _)) = i {
            if !panoxide_core::media::is_uri(url) {
                let path = panoxide_core::resource::percent_decode(url);
                let mut parts = Vec::new();
                for part in Path::new(&path).components() {
                    match part {
                        Component::Normal(p) => parts.push(p.to_string_lossy()),
                        Component::CurDir => {}
                        _ => return,
                    }
                }
                self.0.insert(parts.join("/"));
            }
        }
    }
}

/// The table of contents as JSON. Levels are strings.
fn sitemap((path, title): (&str, &[Inline]), toc: &[TocEntry]) -> String {
    fn node(id: &str, level: i64, number: Option<&str>, path: &str, title: &[Inline], children: &[TocEntry]) -> Value {
        let child = |t: &TocEntry| node(&t.id, t.level, t.number.as_deref(), &t.path, &t.title, &t.children);
        json!({
            "section": {
                "id": id,
                "level": level.to_string(),
                "number": number,
                "path": path,
                "title": stringify(title),
            },
            "subsections": children.iter().map(child).collect::<Vec<_>>(),
        })
    }
    node("", 0, None, path, title, toc).to_string()
}
