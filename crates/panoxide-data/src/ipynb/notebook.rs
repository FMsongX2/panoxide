// Ported from ipynb 0.2, module Data.Ipynb.
// Copyright (C) 2019 John MacFarlane. License: BSD-3-Clause, see
// licenses/ipynb.txt.
//! The structure of Jupyter notebooks, format versions 3 and 4.

use super::json::{field, optional, parse, Decoded, Failure, Json, Object};
use panoxide_core::resource::base64_decode;
use std::collections::BTreeMap;

pub struct Notebook {
    pub metadata: Object,
    pub format: (i64, i64),
    pub cells: Vec<Cell>,
}

pub struct Cell {
    pub kind: CellKind,
    pub id: Option<String>,
    pub source: String,
    pub metadata: Object,
    pub attachments: BTreeMap<String, MimeBundle>,
}

pub enum CellKind {
    Markdown,
    Heading(i64),
    Raw,
    Code { execution_count: Option<i64>, outputs: Vec<Output> },
}

pub enum Output {
    Stream { name: String, text: String },
    Display { data: MimeBundle, metadata: Object },
    Result { count: i64, data: MimeBundle, metadata: Object },
    Error { name: String, value: String, traceback: Vec<String> },
}

pub type MimeBundle = BTreeMap<String, MimeData>;

pub enum MimeData {
    Binary(Vec<u8>),
    Text(String),
    Json(Json),
}

impl Notebook {
    /// Reads version 4 and, if that fails, version 3. The error is that of version 3.
    pub fn parse(src: &str) -> Result<Notebook, String> {
        let (value, complete) = parse(src)?;
        if complete {
            if let Ok(n) = notebook(&value, 4) {
                return Ok(n);
            }
        }
        let n = notebook(&value, 3).map_err(|e| e.describe())?;
        if complete {
            Ok(n)
        } else {
            Err("Trailing garbage".into())
        }
    }
}

fn notebook(v: &Json, version: i64) -> Decoded<Notebook> {
    let o = v.to_object("Notebook")?;
    let major = optional(o, "nbformat", Json::to_int)?.unwrap_or(0);
    if version == 4 && major != 4 {
        return Failure::new("expected nbformat == 4");
    }
    if version == 3 && major > 3 {
        return Failure::new("expected nbformat <= 3");
    }
    let minor = optional(o, "nbformat_minor", Json::to_int)?.unwrap_or(0);
    let metadata = optional(o, "metadata", metadata)?.unwrap_or_default();
    let cells = |v: &Json| v.to_list(|c| if version == 4 { cell_v4(c) } else { cell_v3(c) });
    let cells = if version == 4 {
        field(o, "cells", cells)?
    } else {
        let sheets = field(o, "worksheets", |v| v.to_list(|s| s.to_object("KeyMap").cloned()))?;
        let mut all = Vec::new();
        for s in &sheets {
            all.extend(field(s, "cells", cells)?);
        }
        all
    };
    Ok(Notebook { metadata, format: (major, minor), cells })
}

fn metadata(v: &Json) -> Decoded<Object> {
    v.to_object("Map ~Text").cloned()
}

/// Text given as a string or as a list of strings.
fn source(v: &Json) -> Decoded<String> {
    match v.to_list(Json::to_text) {
        Ok(parts) => Ok(parts.concat()),
        Err(_) => v.to_text(),
    }
}

fn cell_v4(v: &Json) -> Decoded<Cell> {
    let o = v.to_object("Cell")?;
    let kind = match field(o, "cell_type", Json::to_tag)? {
        "markdown" => CellKind::Markdown,
        "raw" => CellKind::Raw,
        "code" => CellKind::Code {
            execution_count: optional(o, "execution_count", Json::to_int)?,
            outputs: field(o, "outputs", |v| v.to_list(output_v4))?,
        },
        t => return Failure::new(format!("Unknown cell_type {t}")),
    };
    let attachments = |v: &Json| {
        let files = v.to_object("Map ~Text")?;
        files.iter().map(|(name, b)| Ok((name.clone(), mime_bundle(b)?))).collect::<Decoded<_>>()
    };
    Ok(Cell {
        kind,
        id: optional(o, "id", Json::to_text)?,
        metadata: field(o, "metadata", metadata)?,
        attachments: optional(o, "attachments", attachments)?.unwrap_or_default(),
        source: field(o, "source", source)?,
    })
}

fn cell_v3(v: &Json) -> Decoded<Cell> {
    let o = v.to_object("Cell")?;
    let mut text = "source";
    let kind = match field(o, "cell_type", Json::to_tag)? {
        "markdown" => CellKind::Markdown,
        "heading" => CellKind::Heading(field(o, "level", Json::to_int)?),
        "raw" => CellKind::Raw,
        "code" => {
            text = "input";
            CellKind::Code {
                execution_count: optional(o, "prompt_number", Json::to_int)?,
                outputs: field(o, "outputs", |v| v.to_list(output_v3))?,
            }
        }
        t => return Failure::new(format!("Unknown cell_type {t}")),
    };
    let mut meta = optional(o, "metadata", metadata)?.unwrap_or_default();
    // Some metadata sits in the cell itself.
    for key in ["collapsed", "language"] {
        if let Some(v) = o.get(key) {
            meta.entry(key.into()).or_insert_with(|| v.clone());
        }
    }
    let source = field(o, text, source)?;
    Ok(Cell { kind, id: None, source, metadata: meta, attachments: BTreeMap::new() })
}

fn error_output(o: &Object) -> Decoded<Output> {
    Ok(Output::Error {
        name: field(o, "ename", Json::to_text)?,
        value: field(o, "evalue", Json::to_text)?,
        traceback: field(o, "traceback", |v| v.to_list(Json::to_text))?,
    })
}

fn output_v4(v: &Json) -> Decoded<Output> {
    let o = v.to_object("Object")?;
    let meta = || Ok(optional(o, "metadata", metadata)?.unwrap_or_default());
    match field(o, "output_type", Json::to_tag)? {
        "stream" => Ok(Output::Stream { name: field(o, "name", Json::to_text)?, text: field(o, "text", source)? }),
        "display_data" => Ok(Output::Display { data: field(o, "data", mime_bundle)?, metadata: meta()? }),
        "execute_result" => Ok(Output::Result {
            count: field(o, "execution_count", Json::to_int)?,
            data: field(o, "data", mime_bundle)?,
            metadata: meta()?,
        }),
        "error" => error_output(o),
        t => Failure::new(format!("Unknown object_type {t}")),
    }
}

fn output_v3(v: &Json) -> Decoded<Output> {
    let o = v.to_object("Object")?;
    let meta = || Ok(optional(o, "metadata", metadata)?.unwrap_or_default());
    match field(o, "output_type", Json::to_tag)? {
        "stream" => Ok(Output::Stream { name: field(o, "stream", Json::to_text)?, text: field(o, "text", source)? }),
        "display_data" => Ok(Output::Display { data: mime_bundle_v3(o)?, metadata: meta()? }),
        "pyout" => Ok(Output::Result {
            count: field(o, "prompt_number", Json::to_int)?,
            data: mime_bundle_v3(o)?,
            metadata: meta()?,
        }),
        "pyerr" => error_output(o),
        t => Failure::new(format!("Unknown object_type {t}")),
    }
}

/// Version 3 keeps the data in the output itself, under short names.
fn mime_bundle_v3(o: &Object) -> Decoded<MimeBundle> {
    const TYPES: [(&str, &str); 6] = [
        ("javascript", "application/javascript"),
        ("jpeg", "image/jpeg"),
        ("png", "image/png"),
        ("html", "text/html"),
        ("latex", "text/latex"),
        ("text", "text/plain"),
    ];
    let present = TYPES.iter().filter_map(|(key, mime)| Some((*mime, o.get(*key)?)));
    present.map(|(mime, v)| Ok((mime.to_string(), mime_data(mime, v)?))).collect()
}

fn mime_bundle(v: &Json) -> Decoded<MimeBundle> {
    v.to_object("Map ~Text")?.iter().map(|(mime, v)| Ok((mime.clone(), mime_data(mime, v)?))).collect()
}

fn mime_data(mime: &str, v: &Json) -> Decoded<MimeData> {
    if mime == "application/json" || mime.ends_with("+json") {
        return Ok(MimeData::Json(v.clone()));
    }
    let text = match v {
        Json::String(s) => s.clone(),
        v => v.to_list(Json::to_text)?.concat(),
    };
    if mime.split('/').next() == Some("text") {
        return Ok(MimeData::Text(text));
    }
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    Ok(if is_base64(&compact) { MimeData::Binary(base64_decode(compact.as_bytes())) } else { MimeData::Text(text) })
}

/// Whether `s` is base64 with its padding and without stray trailing bits.
fn is_base64(s: &str) -> bool {
    let b = s.as_bytes();
    if !b.len().is_multiple_of(4) {
        return false;
    }
    let data = s.trim_end_matches('=');
    let alphabet = |c: u8| c.is_ascii_alphanumeric() || c == b'+' || c == b'/';
    let unused_bits_clear = match (b.len() - data.len(), data.as_bytes().last()) {
        (0, _) => true,
        (1, Some(c)) => b"AEIMQUYcgkosw048".contains(c),
        (2, Some(c)) => b"AQgw".contains(c),
        _ => false,
    };
    unused_bits_clear && data.bytes().all(alphabet)
}
