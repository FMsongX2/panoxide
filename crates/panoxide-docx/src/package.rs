//! Reading reference documents and writing the finished package.

use panoxide_core::xml::{self, Element};
use panoxide_core::{time, Error, Result};
use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;

const MAIN_NAMESPACE: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// Files of a zip archive in their original order.
#[derive(Debug, Clone, Default)]
pub struct Archive {
    pub entries: Vec<(String, Vec<u8>)>,
}

impl Archive {
    pub fn read(bytes: &[u8]) -> Result<Archive> {
        let bad = |e: zip::result::ZipError| Error::Other(97, format!("couldn't unpack reference document: {e}"));
        let mut z = zip::ZipArchive::new(Cursor::new(bytes)).map_err(bad)?;
        let mut entries = Vec::with_capacity(z.len());
        for i in 0..z.len() {
            let mut f = z.by_index(i).map_err(bad)?;
            let mut data = Vec::with_capacity(f.size().min(1 << 24) as usize);
            f.read_to_end(&mut data)?;
            entries.push((f.name().to_string(), data));
        }
        Ok(Archive { entries })
    }

    pub fn get(&self, path: &str) -> Option<&[u8]> {
        self.entries.iter().find(|e| e.0 == path).map(|e| e.1.as_slice())
    }

    /// The root element of an XML part; `None` if the part does not exist.
    pub fn xml(&self, path: &str) -> Result<Option<Element>> {
        let Some(data) = self.get(path) else { return Ok(None) };
        xml::parse(&String::from_utf8_lossy(data))
            .map(|mut e| {
                canonical_prefixes(&mut e);
                Some(e)
            })
            .map_err(|e| Error::Other(97, format!("{path} corrupt in reference docx: {e}")))
    }

    pub fn add(&mut self, path: impl Into<String>, data: impl Into<Vec<u8>>) {
        self.entries.push((path.into(), data.into()));
    }

    pub fn write(self) -> Result<Vec<u8>> {
        let (year, month, day, hour, minute, second) = time::civil(time::timestamp());
        let stamp = u16::try_from(year)
            .ok()
            .and_then(|y| {
                zip::DateTime::from_date_and_time(y, month as u8, day as u8, hour as u8, minute as u8, second as u8)
                    .ok()
            })
            .unwrap_or_default();
        let options = SimpleFileOptions::default().last_modified_time(stamp);
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let fail = |e: zip::result::ZipError| Error::Io(e.to_string());
        for (path, data) in &self.entries {
            z.start_file(path.as_str(), options).map_err(fail)?;
            z.write_all(data)?;
        }
        Ok(z.finish().map_err(fail)?.into_inner())
    }
}

/// Path of `target` relative to the directory of the part containing the link.
pub fn resolve(dir: &str, target: &str) -> String {
    if let Some(absolute) = target.strip_prefix('/') {
        return absolute.to_string();
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for p in target.split('/') {
        match p {
            "." | "" => {}
            ".." => drop(parts.pop()),
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// Names of the main vocabulary always start with `w:` in what is written.
fn canonical_prefixes(e: &mut Element) {
    fn rename(prefix: &mut Option<String>, ns: &Option<std::rc::Rc<str>>) {
        if ns.as_deref() == Some(MAIN_NAMESPACE) && prefix.as_deref() != Some("w") {
            *prefix = Some("w".into());
        }
    }
    rename(&mut e.prefix, &e.ns);
    e.attrs.iter_mut().for_each(|a| rename(&mut a.prefix, &a.ns));
    e.nodes.iter_mut().for_each(|n| {
        if let xml::Node::Elem(e) = n {
            canonical_prefixes(e);
        }
    });
}
