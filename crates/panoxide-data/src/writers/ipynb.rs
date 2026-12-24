//! Writer for Jupyter notebooks, see <https://nbformat.readthedocs.io>.

use super::json::Json;
use panoxide_core::ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc, Target};
use panoxide_core::resource::{base64_encode, fetch};
use panoxide_core::uri::is_absolute_uri;
use panoxide_core::walk::{walk_doc, Visitor};
use panoxide_core::{Env, Output, Result, WriterOptions};
use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};

/// Writes `ipynb`.
pub fn write_ipynb(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut metadata = match doc.meta.get("jupyter") {
        Some(MetaValue::MetaMap(m)) => m.clone(),
        _ => BTreeMap::new(),
    };
    let mut version = |key| match metadata.remove(key) {
        Some(MetaValue::MetaInlines(x)) => panoxide_core::util::stringify(&x).trim().parse::<i64>().ok(),
        Some(MetaValue::MetaString(s)) => s.trim().parse().ok(),
        _ => None,
    };
    let minor = match (version("nbformat"), version("nbformat_minor")) {
        (Some(4), Some(n)) if n > 0 => n,
        _ => 5,
    };
    let mut w = Notebook { opts, env, ids: minor >= 5, cells: Vec::new() };
    let metadata = w.metadata(&MetaValue::MetaMap(metadata))?;
    w.cells(&doc.blocks)?;
    let notebook = Json::object(vec![
        ("cells".into(), Json::Array(w.cells)),
        ("nbformat".into(), 4.into()),
        ("nbformat_minor".into(), minor.into()),
        ("metadata".into(), metadata),
    ]);
    Ok(Output::Text(notebook.print() + "\n"))
}

struct Notebook<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
    /// Cells have identifiers since version 4.5 of the format.
    ids: bool,
    cells: Vec<Json>,
}

impl Notebook<'_> {
    /// Splits blocks into cells; what is not in a cell becomes a Markdown cell.
    fn cells(&mut self, blocks: &[Block]) -> Result<()> {
        let mut loose = 0;
        for (i, b) in blocks.iter().enumerate() {
            let Some((attr, kind)) = cell_kind(b) else { continue };
            self.loose_cell(&blocks[loose..i])?;
            loose = i + 1;
            match (kind, b) {
                (CellKind::Markdown, Block::Div(_, x)) => self.markdown_cell(attr, x)?,
                (CellKind::Raw, Block::Div(_, x)) => self.raw_cell(attr, x),
                (CellKind::Code, Block::Div(_, x)) => self.code_cell(attr, x)?,
                _ => self.code_cell(attr, std::slice::from_ref(b))?,
            }
        }
        self.loose_cell(&blocks[loose..])
    }

    fn loose_cell(&mut self, blocks: &[Block]) -> Result<()> {
        if blocks.is_empty() {
            return Ok(());
        }
        self.markdown_cell(&Attr::empty(), blocks)
    }

    fn cell(&mut self, attr: &Attr, kind: &str, fields: Vec<(&str, Json)>) {
        let mut cell = vec![("cell_type".to_string(), kind.into())];
        cell.extend(fields.into_iter().map(|(k, v)| (k.to_string(), v)));
        if self.ids {
            cell.push(("id".into(), Json::String(if valid_id(&attr.0) { attr.0.clone() } else { random_id() })));
        }
        self.cells.push(Json::object(cell));
    }

    fn markdown_cell(&mut self, attr: &Attr, blocks: &[Block]) -> Result<()> {
        let mut doc = Pandoc::new(Meta::new(), blocks.to_vec());
        let mut images = Attachments { env: self.env, found: BTreeMap::new(), error: None };
        walk_doc(&mut images, &mut doc);
        let Attachments { found, error, .. } = images;
        if let Some(e) = error {
            return Err(e);
        }
        let opts = WriterOptions { template: None, ..self.opts.clone() };
        let Output::Text(source) = panoxide_markdown_writer::write_markdown(&doc, &opts, self.env)? else {
            unreachable!("Markdown is text")
        };
        let mut fields = vec![("metadata", attributes(attr)), ("source", lines(source.trim_end()))];
        if !found.is_empty() {
            fields.push(("attachments", Json::object(found)));
        }
        self.cell(attr, "markdown", fields);
        Ok(())
    }

    /// A raw cell has a single format; anything else is left out.
    fn raw_cell(&mut self, attr: &Attr, blocks: &[Block]) {
        let Some(Block::RawBlock(format, _)) = blocks.first() else { return };
        let mut parts = Vec::with_capacity(blocks.len());
        for b in blocks {
            match b {
                Block::RawBlock(f, s) if f == format => parts.push(s.as_str()),
                _ => return,
            }
        }
        let mime = match format.as_str() {
            "ipynb" => None,
            f if is_html(f) => Some("text/html"),
            "latex" => Some("text/latex"),
            "markdown" => Some("text/markdown"),
            "rst" => Some("text/restructuredtext"),
            "asciidoc" => Some("text/asciidoc"),
            f => Some(f),
        };
        let metadata = mime.map(|m| ("raw_mimetype".to_string(), m.into()));
        self.cell(attr, "raw", vec![("metadata", Json::object(metadata)), ("source", lines(&parts.join("\n")))]);
    }

    fn code_cell(&mut self, attr: &Attr, blocks: &[Block]) -> Result<()> {
        let source = first_code(blocks).unwrap_or("");
        let mut outputs = Vec::new();
        for b in blocks {
            if let Block::Div(attr, x) = b {
                outputs.extend(self.output(attr, x)?);
            }
        }
        let fields = vec![
            ("execution_count", execution_count(attr).map_or(Json::Null, Json::from)),
            ("metadata", attributes(attr)),
            ("outputs", Json::Array(outputs)),
            ("source", lines(source)),
        ];
        self.cell(attr, "code", fields);
        Ok(())
    }

    fn output(&mut self, attr: &Attr, blocks: &[Block]) -> Result<Option<Json>> {
        let classes: Vec<&str> = attr.1.iter().map(String::as_str).collect();
        let value = |key: &str| Json::from(attr.2.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v));
        let mut fields = vec![("output_type".to_string(), Json::Null)];
        let mut field = |k: &str, v: Json| fields.push((k.to_string(), v));
        let kind = match classes[..] {
            ["output", "stream", name] => {
                let Some(text) = first_code(blocks) else { return Ok(None) };
                field("name", name.into());
                field("text", lines(text));
                "stream"
            }
            ["output", "error"] => {
                let Some(text) = first_code(blocks) else { return Ok(None) };
                field("ename", value("ename"));
                field("evalue", value("evalue"));
                field("traceback", lines(text));
                "error"
            }
            ["output", kind @ ("execute_result" | "display_data")] => {
                let mut bundle = MimeBundle { metadata: Vec::new(), data: BTreeMap::new() };
                self.data(&mut bundle, blocks)?;
                if kind == "execute_result" {
                    field("execution_count", execution_count(attr).unwrap_or(0).into());
                }
                field("metadata", metadata_fields(attr.2.iter().chain(&bundle.metadata)));
                field("data", Json::object(bundle.data.into_iter().map(|(mime, d)| (mime, d.into_json()))));
                kind
            }
            _ => return Ok(None),
        };
        fields[0].1 = kind.into();
        Ok(Some(Json::object(fields)))
    }

    /// Collects the representations of a result by MIME type.
    fn data(&mut self, out: &mut MimeBundle, blocks: &[Block]) -> Result<()> {
        for b in blocks {
            match b {
                Block::Div(_, x) => self.data(out, x)?,
                Block::CodeBlock(attr, s) if attr.is_empty() => {
                    out.data.insert("text/plain".into(), Data::Text(s.clone()));
                }
                Block::CodeBlock(Attr(id, classes, kvs), s)
                    if id.is_empty() && kvs.is_empty() && classes == &["json"] =>
                {
                    if let Some(v) = Json::parse(s) {
                        out.data.insert("application/json".into(), Data::Json(v));
                    }
                }
                Block::RawBlock(f, s) => {
                    let mime = match f.as_str() {
                        "html" => "text/html",
                        "latex" => "text/latex",
                        "markdown" => "text/markdown",
                        _ => continue,
                    };
                    match out.data.entry(mime.into()).or_insert_with(|| Data::Raw(Vec::new())) {
                        Data::Raw(parts) => parts.push(s.clone()),
                        _ => unreachable!("only raw blocks have this type"),
                    }
                }
                Block::Para(x) => {
                    let [Inline::Image(attr, _, Target(url, _))] = &x[..] else { continue };
                    let (contents, mime) = fetch(url, self.env)?;
                    out.metadata.extend(attr.2.iter().cloned());
                    if let Some(mime) = mime {
                        out.data.insert(mime, Data::Json(Json::String(base64_lines(&contents))));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn metadata(&mut self, v: &MetaValue) -> Result<Json> {
        Ok(match v {
            MetaValue::MetaMap(m) => {
                Json::object(m.iter().map(|(k, v)| Ok((k.clone(), self.metadata(v)?))).collect::<Result<Vec<_>>>()?)
            }
            MetaValue::MetaList(l) => Json::Array(l.iter().map(|v| self.metadata(v)).collect::<Result<_>>()?),
            MetaValue::MetaBool(b) => Json::Bool(*b),
            MetaValue::MetaString(s) => Json::String(s.clone()),
            MetaValue::MetaInlines(x) => {
                Json::String(self.plain(vec![Block::Plain(x.clone())])?.trim_end_matches('\n').to_string())
            }
            MetaValue::MetaBlocks(b) => Json::String(self.plain(b.clone())?),
        })
    }

    fn plain(&mut self, blocks: Vec<Block>) -> Result<String> {
        let opts = WriterOptions { format: "plain".into(), ..Default::default() };
        match panoxide_markdown_writer::write_plain(&Pandoc::new(Meta::new(), blocks), &opts, self.env)? {
            Output::Text(s) => Ok(s),
            Output::Bytes(_) => unreachable!("plain output is text"),
        }
    }
}

#[derive(Clone, Copy)]
enum CellKind {
    Markdown,
    Code,
    Raw,
}

fn cell_kind(b: &Block) -> Option<(&Attr, CellKind)> {
    let has = |attr: &Attr, class: &str| attr.1.iter().any(|c| c == class);
    match b {
        Block::Div(attr, _) if has(attr, "cell") => {
            let kinds = [("markdown", CellKind::Markdown), ("code", CellKind::Code), ("raw", CellKind::Raw)];
            kinds.into_iter().find(|(class, _)| has(attr, class)).map(|(_, kind)| (attr, kind))
        }
        Block::CodeBlock(attr, _) if has(attr, "code") => Some((attr, CellKind::Code)),
        _ => None,
    }
}

/// Contents of the code block that `blocks` start with.
fn first_code(blocks: &[Block]) -> Option<&str> {
    match blocks.first() {
        Some(Block::CodeBlock(_, s)) => Some(s),
        _ => None,
    }
}

fn is_html(format: &str) -> bool {
    matches!(format, "html" | "html4" | "html5" | "s5" | "slidy" | "slideous" | "dzslides" | "revealjs")
}

struct MimeBundle {
    metadata: Vec<(String, String)>,
    data: BTreeMap<String, Data>,
}

enum Data {
    Text(String),
    Raw(Vec<String>),
    Json(Json),
}

impl Data {
    fn into_json(self) -> Json {
        match self {
            Data::Text(s) => lines(&s),
            Data::Raw(parts) => lines(&parts.join("\n")),
            Data::Json(v) => v,
        }
    }
}

fn execution_count(attr: &Attr) -> Option<i64> {
    attr.2.iter().find(|(k, _)| k == "execution_count")?.1.trim().parse().ok()
}

fn attributes(attr: &Attr) -> Json {
    metadata_fields(attr.2.iter())
}

/// Attributes as metadata; values that are JSON are taken as such.
fn metadata_fields<'a>(attributes: impl Iterator<Item = &'a (String, String)>) -> Json {
    let fields = attributes.filter(|(k, _)| k != "execution_count");
    Json::object(fields.map(|(k, v)| (k.clone(), Json::parse(v).unwrap_or_else(|| v.as_str().into()))))
}

/// Text as a list of lines with their line ends.
fn lines(s: &str) -> Json {
    Json::Array(s.split_inclusive('\n').map(Json::from).collect())
}

/// Base64 as in MIME messages.
fn base64_lines(bytes: &[u8]) -> String {
    let encoded = base64_encode(bytes);
    let mut out = String::with_capacity(encoded.len() + encoded.len() / 76 + 1);
    let mut rest = encoded.as_str();
    while !rest.is_empty() {
        let (line, tail) = rest.split_at(rest.len().min(76));
        out.push_str(line);
        out.push('\n');
        rest = tail;
    }
    out
}

/// Loads images of a Markdown cell and makes them refer to the attachments.
struct Attachments<'a> {
    env: &'a mut Env,
    found: BTreeMap<String, Json>,
    error: Option<panoxide_core::Error>,
}

impl Visitor for Attachments<'_> {
    fn inline(&mut self, i: &mut Inline) {
        let Inline::Image(_, _, Target(url, _)) = i else { return };
        if self.error.is_some() || is_absolute_uri(url) {
            return;
        }
        if !self.found.contains_key(url) {
            match fetch(url, self.env) {
                Ok((contents, mime)) => {
                    let mime = mime.unwrap_or_else(|| "application/octet-stream".into());
                    let bundle = Json::object(vec![(mime, Json::String(base64_lines(&contents)))]);
                    self.found.insert(url.clone(), bundle);
                }
                Err(e) => {
                    self.error = Some(e.into());
                    return;
                }
            }
        }
        *url = format!("attachment:{url}");
    }
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A random UUID (version 4).
fn random_id() -> String {
    let n = u128::from(RandomState::new().hash_one(0)) << 64 | u128::from(RandomState::new().hash_one(1));
    let n = n & !(0xf << 76) & !(0x3 << 62) | 0x4 << 76 | 0x2 << 62;
    let s = format!("{n:032x}");
    format!("{}-{}-{}-{}-{}", &s[..8], &s[8..12], &s[12..16], &s[16..20], &s[20..])
}
