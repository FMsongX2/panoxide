//! Zip packages, as used by ODT, EPUB and other formats.

use panoxide_core::{time, Error, Result};
use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;

/// Files of a package, in order. Names ending in `/` are directories.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Archive {
    pub entries: Vec<(String, Vec<u8>)>,
}

impl Archive {
    pub fn from_zip(bytes: &[u8]) -> Result<Archive> {
        let failed = |e: zip::result::ZipError| Error::Io(format!("Could not read zip archive: {e}"));
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(failed)?;
        let mut entries = Vec::with_capacity(zip.len());
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).map_err(failed)?;
            let mut contents = Vec::new();
            file.read_to_end(&mut contents)?;
            entries.push((file.name().to_string(), contents));
        }
        Ok(Archive { entries })
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.entries.iter().find(|(n, _)| n == name).map(|(_, c)| c.as_slice())
    }

    /// A file as text; empty if it does not exist.
    pub fn text(&self, name: &str) -> String {
        self.get(name).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
    }

    /// Entries are dated by [`time::timestamp`].
    pub fn to_zip(&self) -> Result<Vec<u8>> {
        let failed = |e: zip::result::ZipError| Error::Io(e.to_string());
        let (y, mo, d, h, mi, s) = time::civil(time::timestamp());
        let date = u16::try_from(y)
            .ok()
            .and_then(|y| zip::DateTime::from_date_and_time(y, mo as u8, d as u8, h as u8, mi as u8, s as u8).ok())
            .unwrap_or_default();
        let options = SimpleFileOptions::default().last_modified_time(date);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, contents) in &self.entries {
            if name.ends_with('/') {
                zip.add_directory(name.as_str(), options).map_err(failed)?;
                continue;
            }
            // File type detection relies on an uncompressed `mimetype` at the start.
            let method =
                if name == "mimetype" { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
            zip.start_file(name.as_str(), options.compression_method(method)).map_err(failed)?;
            zip.write_all(contents)?;
        }
        Ok(zip.finish().map_err(failed)?.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_entries_in_order() {
        let a = Archive {
            entries: vec![("mimetype".into(), b"x".to_vec()), ("d/".into(), vec![]), ("a".into(), vec![0; 99])],
        };
        assert_eq!(Archive::from_zip(&a.to_zip().unwrap()).unwrap(), a);
    }
}
