//! Jupyter notebook reader.

mod filter;
pub mod json;
mod notebook;

pub use filter::filter_output;

use json::{Json, Object};
use notebook::{Cell, CellKind, MimeBundle, MimeData, Notebook, Output};
use panoxide_core::ast::*;
use panoxide_core::media::extension_for_mime;
use panoxide_core::sha1::sha1_hex;
use panoxide_core::walk::map_inlines;
use panoxide_core::xml::expand_tabs;
use panoxide_core::{ext, Env, Error, Input, ReaderOptions, Result};

pub fn read(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = input.text();
    let mut src = expand_tabs(&text, opts).into_owned();
    src.push_str(if src.ends_with('\n') { "\n" } else { "\n\n" });
    let nb = Notebook::parse(&src).map_err(|e| Error::Other(93, format!("ipynb decoding error: {e}")))?;

    let mut jupyter = to_meta(&nb.metadata);
    jupyter.insert("nbformat".into(), MetaValue::MetaString(nb.format.0.to_string()));
    jupyter.insert("nbformat_minor".into(), MetaValue::MetaString(nb.format.1.to_string()));
    let language = match jupyter.get("kernelspec") {
        Some(MetaValue::MetaMap(k)) => match k.get("language") {
            Some(MetaValue::MetaString(l)) => l.clone(),
            _ => "python".into(),
        },
        _ => "python".into(),
    };
    // Positions in cells mean nothing to the user.
    let sources = std::mem::take(&mut env.sources);
    let blocks = nb.cells.into_iter().map(|c| cell(c, &language, opts, env)).collect::<Result<_>>();
    env.sources = sources;
    Ok(Pandoc::new(Meta::from([("jupyter".into(), MetaValue::MetaMap(jupyter))]), blocks?))
}

fn to_meta(o: &Object) -> Meta {
    fn value(v: &Json) -> MetaValue {
        match v {
            Json::Null => MetaValue::MetaString(String::new()),
            Json::Bool(b) => MetaValue::MetaBool(*b),
            Json::Number(n) => MetaValue::MetaString(n.show()),
            Json::String(s) => MetaValue::MetaString(s.clone()),
            Json::Array(a) => MetaValue::MetaList(a.iter().map(value).collect()),
            Json::Object(o) => MetaValue::MetaMap(to_meta(o)),
        }
    }
    o.iter().map(|(k, v)| (k.clone(), value(v))).collect()
}

/// Metadata as attributes. Strings that would read as another JSON type are quoted.
fn attributes(o: &Object) -> Vec<(String, String)> {
    let value = |v: &Json| match v {
        Json::String(s) if !matches!(&**s, "true" | "false") && s.contains(|c: char| !c.is_ascii_digit()) => s.clone(),
        v => v.encode(),
    };
    o.iter().map(|(k, v)| (k.clone(), value(v))).collect()
}

fn cell(cell: Cell, language: &str, opts: &ReaderOptions, env: &mut Env) -> Result<Block> {
    let prefix = cell.id.as_ref().map(|id| format!("{id}-")).unwrap_or_default();
    add_attachments(&prefix, cell.attachments, env);
    let mut pairs = attributes(&cell.metadata);
    let (class, blocks) = match cell.kind {
        CellKind::Markdown if opts.has(ext::RAW_MARKDOWN) => {
            ("markdown", vec![Block::RawBlock("markdown".into(), cell.source)])
        }
        CellKind::Markdown => ("markdown", markdown(cell.source, &prefix, opts, env)?),
        CellKind::Heading(level) => {
            let source = format!("{} {}", "#".repeat(level.clamp(0, 100) as usize), cell.source);
            ("markdown", markdown(source, &prefix, opts, env)?)
        }
        CellKind::Raw => {
            let get = |key: &str| pairs.iter().find(|p| p.0 == key).map(|p| p.1.as_str());
            let format = match get("raw_mimetype").or_else(|| get("format")).unwrap_or("ipynb") {
                "text/html" | "slides" => "html",
                "text/latex" | "application/pdf" | "pdf" => "latex",
                "text/restructuredtext" | "text/x-rst" => "rst",
                "text/asciidoc" => "asciidoc",
                "text/markdown" => "markdown",
                other => other,
            };
            ("raw", vec![Block::RawBlock(format.into(), cell.source)])
        }
        CellKind::Code { execution_count, outputs } => {
            if let Some(n) = execution_count {
                pairs.insert(0, ("execution_count".into(), n.to_string()));
            }
            let attr = Attr(String::new(), vec![language.into()], Vec::new());
            let mut blocks = vec![Block::CodeBlock(attr, cell.source)];
            blocks.extend(outputs.into_iter().map(|o| output(o, env)));
            ("code", blocks)
        }
    };
    let attr = Attr(cell.id.unwrap_or_default(), vec!["cell".into(), class.into()], pairs);
    Ok(Block::Div(attr, blocks))
}

/// Parses a Markdown cell and points its images to the attachments.
fn markdown(source: String, prefix: &str, opts: &ReaderOptions, env: &mut Env) -> Result<Vec<Block>> {
    let mut doc = panoxide_markdown_reader::read_markdown(&Input::Text(source), opts, env)?;
    map_inlines(&mut doc, |i| {
        if let Inline::Image(_, _, Target(url, _)) = i {
            if let Some(name) = url.strip_prefix("attachment:") {
                *url = format!("{prefix}{name}");
            }
        }
    });
    Ok(doc.blocks)
}

fn add_attachments(prefix: &str, files: std::collections::BTreeMap<String, MimeBundle>, env: &mut Env) {
    for (name, bundle) in files {
        let Some((mime, data)) = bundle.into_iter().next() else {
            env.warn(format!("Could not fetch resource {name}: no attachment"));
            continue;
        };
        env.media.insert(format!("{prefix}{name}"), mime, contents(data));
    }
}

fn contents(data: MimeData) -> Vec<u8> {
    match data {
        MimeData::Binary(b) => b,
        MimeData::Text(t) => t.into_bytes(),
        MimeData::Json(j) => j.encode().into_bytes(),
    }
}

fn output(o: Output, env: &mut Env) -> Block {
    let code = |text: String| Block::CodeBlock(Attr::empty(), text);
    let (class, pairs, blocks) = match o {
        Output::Stream { name, text } => {
            let classes = vec!["output".into(), "stream".into(), name];
            return Block::Div(Attr(String::new(), classes, Vec::new()), vec![code(text)]);
        }
        Output::Display { data, metadata } => ("display_data", Vec::new(), data_blocks(data, &metadata, env)),
        Output::Result { count, data, metadata } => {
            ("execute_result", vec![("execution_count".into(), count.to_string())], data_blocks(data, &metadata, env))
        }
        Output::Error { name, value, traceback } => {
            let text = traceback.iter().flat_map(|l| [l.as_str(), "\n"]).collect();
            ("error", vec![("ename".into(), name), ("evalue".into(), value)], vec![code(text)])
        }
    };
    Block::Div(Attr(String::new(), vec!["output".into(), class.into()], pairs), blocks)
}

/// One block for every representation pandoc understands, by MIME type.
fn data_blocks(data: MimeBundle, metadata: &Object, env: &mut Env) -> Vec<Block> {
    let mut out = Vec::new();
    for (mime, data) in data {
        match (mime.as_str(), data) {
            (_, MimeData::Json(j)) => {
                out.push(Block::CodeBlock(Attr(String::new(), vec!["json".into()], Vec::new()), j.encode()));
            }
            (m, data) if m == "application/pdf" || m.starts_with("image/") => {
                let pairs = match metadata.get(m) {
                    Some(Json::Object(o)) => attributes(o),
                    _ => Vec::new(),
                };
                let data = contents(data);
                let ext = extension_for_mime(m).map(|e| format!(".{e}")).unwrap_or_default();
                let name = sha1_hex(&data) + &ext;
                env.media.insert(name.clone(), m, data);
                let attr = Attr(String::new(), Vec::new(), pairs);
                out.push(Block::Para(vec![Inline::Image(attr, Vec::new(), Target(name, String::new()))]));
            }
            ("text/html", MimeData::Text(t)) => out.push(Block::RawBlock("html".into(), t)),
            ("text/latex", MimeData::Text(t)) => out.push(Block::RawBlock("latex".into(), t)),
            ("text/markdown", MimeData::Text(t)) => out.push(Block::RawBlock("markdown".into(), t)),
            ("text/plain", MimeData::Text(t)) => out.push(Block::CodeBlock(Attr::empty(), t)),
            _ => {}
        }
    }
    out
}
