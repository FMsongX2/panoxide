//! The docx container: parts, relationships and media.

use crate::dom::{decode, parse, Elem, Ns};
use panoxide_core::{Error, Result};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Cursor, Read};
use zip::ZipArchive;

pub fn parse_error() -> Error {
    Error::Other(63, "couldn't parse docx file: DocxError".into())
}

pub struct Package<'a> {
    zip: RefCell<ZipArchive<Cursor<&'a [u8]>>>,
}

impl<'a> Package<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self> {
        let zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| {
            let msg = "couldn't unpack docx container: Did not find end of central directory signature";
            Error::Other(63, msg.into())
        })?;
        Ok(Package { zip: RefCell::new(zip) })
    }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        let mut zip = self.zip.borrow_mut();
        let mut file = zip.by_name(name).ok()?;
        let mut out = Vec::new();
        // Files with a wrong checksum are still used.
        let complete = file.read_to_end(&mut out).is_ok() || out.len() as u64 == file.size();
        complete.then_some(out)
    }

    pub fn text(&self, name: &str) -> Option<String> {
        self.read(name).map(decode)
    }

    /// Path of the main document part.
    pub fn document_path(&self) -> Option<String> {
        let src = self.text("_rels/.rels")?;
        let root = parse(&src)?;
        let target = root
            .children()
            .find(|r| r.attr(Ns::None, "Type").is_some_and(|t| t.ends_with("/officeDocument")))?
            .attr(Ns::None, "Target")?;
        Some(target.trim_start_matches('/').to_string())
    }

    /// Relationships of the part `word/<file>`, by id.
    pub fn relationships(&self, file: &str) -> HashMap<String, Target> {
        let mut out = HashMap::new();
        let Some(src) = self.text(&format!("word/_rels/{file}.rels")) else { return out };
        let Some(root) = parse(&src) else { return out };
        for r in root.children() {
            let get = |n| r.attr(Ns::None, n);
            if let (Some(id), Some(target)) = (get("Id"), get("Target")) {
                let external = get("TargetMode") == Some("External");
                out.insert(id.to_string(), Target { path: target.to_string(), external });
            }
        }
        out
    }
}

/// Destination of a relationship.
pub struct Target {
    pub path: String,
    pub external: bool,
}

impl Target {
    /// Name of an embedded picture, and its path in the package. Only the
    /// `media` directories at the top and in `word` are looked at.
    pub fn media(&self) -> Option<(&str, String)> {
        let p = self.path.as_str();
        let (name, path) = match p.strip_prefix('/') {
            Some(path) => (path.strip_prefix("word/").unwrap_or(path), path.to_string()),
            None => (p, format!("word/{p}")),
        };
        (!self.external && name.starts_with("media/")).then_some((name, path))
    }
}

/// Calls `f` with every child of the root element of a part, if it is well-formed.
pub fn for_each_child(src: Option<&str>, mut f: impl FnMut(&Elem)) {
    if let Some(root) = src.and_then(parse) {
        root.children().for_each(&mut f);
    }
}
