//! Resources (images, fonts, ...) referenced by a document.

use crate::mime_data::MIME_TYPES;
use crate::sha1::sha1_hex;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq)]
pub struct MediaItem {
    pub mime_type: String,
    pub contents: Vec<u8>,
}

/// Media keyed by the path or URL used in the document. Relative paths are
/// normalized, so `./x/../a.png` and `a.png` name the same item.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaBag {
    items: BTreeMap<String, MediaItem>,
    /// Keys that look like URIs although the original paths did not.
    not_uris: BTreeSet<String>,
}

impl MediaBag {
    pub fn insert(&mut self, path: impl Into<String>, mime_type: impl Into<String>, contents: Vec<u8>) {
        let path = path.into();
        let key = canonical(&path);
        if key != path && is_uri(&key) {
            self.not_uris.insert(key.clone());
        } else {
            self.not_uris.remove(&key);
        }
        self.items.insert(key, MediaItem { mime_type: mime_type.into(), contents });
    }
    pub fn get(&self, path: &str) -> Option<&MediaItem> {
        self.items.get(path).or_else(|| self.items.get(&canonical(path)))
    }
    pub fn remove(&mut self, path: &str) -> Option<MediaItem> {
        self.items.remove(&canonical(path))
    }
    pub fn clear(&mut self) {
        self.items.clear();
    }
    pub fn iter(&self) -> impl Iterator<Item = (&String, &MediaItem)> {
        self.items.iter()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    /// File name under which an item is extracted: its path if that is a plain
    /// relative path, otherwise the SHA-1 of the contents with an extension
    /// chosen by MIME type.
    pub fn output_path(&self, path: &str) -> Option<String> {
        let key = canonical(path);
        let item = self.items.get(&key)?;
        let drive = matches!(key.as_bytes(), [d, b':', b'/', ..] if d.is_ascii_alphabetic());
        let plain = (!is_uri(&key) || self.not_uris.contains(&key))
            && !drive
            && !key.starts_with('/')
            && !key.contains('%')
            && key.split('/').all(|c| c != "..");
        if plain {
            return Some(key);
        }
        let ext = extension_for_mime(&item.mime_type)
            .map(str::to_string)
            .or_else(|| key.rsplit('/').next()?.rsplit_once('.').map(|(_, e)| e.to_string()));
        let hash = sha1_hex(&item.contents);
        Some(match ext {
            Some(e) => format!("{hash}.{e}"),
            None => hash,
        })
    }
}

/// Whether `s` is a syntactically valid absolute URI.
pub fn is_uri(s: &str) -> bool {
    let Some((scheme, rest)) = s.split_once(':') else { return false };
    scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
        && rest.bytes().enumerate().all(|(i, b)| match b {
            b'%' => rest.as_bytes().get(i + 1..i + 3).is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)),
            _ => b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=".contains(&b),
        })
}

fn canonical(path: &str) -> String {
    if is_uri(path) {
        return path.to_string();
    }
    let path = path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for c in path.split('/') {
        match c {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => drop(parts.pop()),
            c => parts.push(c),
        }
    }
    let joined = parts.join("/");
    if path.starts_with('/') {
        format!("/{joined}")
    } else {
        joined
    }
}

/// MIME type guessed from a file extension (`.gz` is ignored), like pandoc.
pub fn mime_type_for(path: &str) -> Option<&'static str> {
    let path = path.strip_suffix(".gz").unwrap_or(path);
    let ext = path.rsplit('/').next()?.rsplit_once('.')?.1.to_lowercase();
    MIME_TYPES.binary_search_by_key(&ext.as_str(), |t| t.0).ok().map(|i| MIME_TYPES[i].1)
}

/// Extensions of MIME types for which pandoc does not take the last one of the table.
const PREFERRED_EXTENSIONS: &[(&str, &str)] = &[
    ("application/ogg", "ogg"),
    ("application/vnd.ms-excel", "xlb"),
    ("application/vnd.stardivision.math", "sdf"),
    ("application/x-bzip", "bz2"),
    ("application/x-cbr", "cbz"),
    ("application/x-lzh-compressed", "lzh"),
    ("application/x-msmediaview", "mvb"),
    ("application/x-msmetafile", "wmz"),
    ("application/x-pkcs7-certificates", "spc"),
    ("application/x-shockwave-flash", "swfl"),
    ("application/x-tar", "tar"),
    ("application/xml", "xml"),
    ("audio/mpeg", "mpega"),
    ("chemical/x-cache", "cache"),
    ("chemical/x-csml", "csm"),
    ("chemical/x-embl-dl-nucleotide", "embl"),
    ("chemical/x-gaussian-checkpoint", "fchk"),
    ("chemical/x-isostar", "istr"),
    ("chemical/x-macromodel-input", "mmod"),
    ("image/svg+xml", "svg"),
    ("text/calendar", "icz"),
    ("text/plain", "txt"),
    ("text/x-c", "hh"),
    ("video/mpeg", "mpeg"),
    ("video/quicktime", "mov"),
];

/// The extension (without dot) pandoc gives to files of this MIME type.
pub fn extension_for_mime(mime: &str) -> Option<&'static str> {
    let base = mime.split(';').next().unwrap_or(mime).trim();
    if base == "image/bmp" {
        return Some("bmp");
    }
    if let Ok(i) = PREFERRED_EXTENSIONS.binary_search_by_key(&base, |t| t.0) {
        return Some(PREFERRED_EXTENSIONS[i].1);
    }
    MIME_TYPES.iter().rev().find(|t| t.1 == base).map(|t| t.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_paths_match_pandoc() {
        let out = |p: &str, m: &str| {
            let mut b = MediaBag::default();
            b.insert(p, m, b"c".to_vec());
            b.output_path(p).unwrap()
        };
        let hash = "84a516841ba77a5b4648de2cd0dfcb30ea46dbb4";
        assert_eq!(out("x/../a.png", "image/png"), "a.png");
        assert_eq!(out("a b.png", "image/png"), "a b.png");
        assert_eq!(out("http://x.y/a.png?q=1", "application/octet-stream"), format!("{hash}.so"));
        assert_eq!(out("../a.JPG", "image/jpeg"), format!("{hash}.jpg"));
        assert_eq!(out("a%20b.png", "image/png"), format!("{hash}.png"));
        assert_eq!(out("/x.png", "foo/bar"), format!("{hash}.png"));
        assert_eq!(mime_type_for("x.svg.gz"), Some("image/svg+xml"));
        assert_eq!(mime_type_for("x"), None);
        assert_eq!(extension_for_mime("image/svg+xml"), Some("svg"));
        assert_eq!(extension_for_mime("text/plain;charset=UTF-8"), Some("txt"));
    }
}
