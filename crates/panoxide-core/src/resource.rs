//! Loading of images and other resources named in documents.

use crate::media::{is_uri, mime_type_for};
use crate::{Env, Error};
use std::path::Path;

/// Why a resource is unavailable. Converts to the error pandoc exits with.
#[derive(Debug, Clone, PartialEq)]
pub enum FetchError {
    /// Relative path that is in no directory of the resource path.
    NotFound(String),
    /// Path and reason.
    Io(String, String),
    /// URL and reason.
    Http(String, String),
}

impl FetchError {
    /// The warning of writers that show an image's description instead.
    pub fn image_warning(&self, env: &Env) -> String {
        match self {
            FetchError::NotFound(p) if env.sandbox.is_some() => {
                format!("Could not fetch resource {p}: PandocResourceNotFound {p:?}")
            }
            FetchError::NotFound(p) => format!("Could not fetch resource {p}: replacing image with description"),
            FetchError::Io(p, m) | FetchError::Http(p, m) => {
                format!("Could not fetch resource {p}: {m}\n  Replacing image with description.")
            }
        }
    }
}

impl From<FetchError> for Error {
    fn from(e: FetchError) -> Error {
        match e {
            FetchError::NotFound(p) => Error::Other(99, format!("File '{p}' not found in resource path")),
            FetchError::Io(_, m) => Error::Io(m),
            FetchError::Http(url, m) => Error::Other(61, format!("Could not fetch {url}\n{m}")),
        }
    }
}

/// Contents and MIME type of a resource: from the media bag, a `data:` URI,
/// the web, or a file. Relative paths are looked up in the resource path and
/// then as given. The MIME type of a file is `None` if its extension is unknown.
pub fn fetch(src: &str, env: &mut Env) -> Result<(Vec<u8>, Option<String>), FetchError> {
    if let Some(item) = env.media.get(src) {
        return Ok((item.contents.clone(), Some(item.mime_type.clone())));
    }
    if let Some(rest) = src.strip_prefix("data:") {
        let (mime, contents) = data_uri(rest);
        return Ok((contents, Some(mime)));
    }
    if env.sandbox.is_some() && (src.starts_with("//") || is_remote(src)) && !src.starts_with("file:") {
        let scheme = if src.starts_with("//") { "http:" } else { "" };
        return Err(FetchError::NotFound(format!("{scheme}{src}")));
    }
    let file = if src.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("file:")) {
        // The path of a file URI is used without resolving escapes.
        let rest = &src[5..];
        match rest.strip_prefix("//") {
            Some(r) => r.find('/').map_or(r, |i| &r[i..]).to_string(),
            None => rest.to_string(),
        }
    } else if src.starts_with("//") {
        return http(&format!("http:{src}"), env);
    } else if is_remote(src) {
        return http(src, env);
    } else {
        percent_decode(src)
    };
    if Path::new(&file).is_absolute() {
        let sandboxed = env.sandbox.is_some();
        return load(&file, &file, env).map_err(|e| {
            if sandboxed {
                return FetchError::NotFound(file.clone());
            }
            let reason = match e.kind() {
                std::io::ErrorKind::NotFound => "does not exist (No such file or directory)".to_string(),
                std::io::ErrorKind::PermissionDenied => "permission denied (Permission denied)".to_string(),
                _ => e.to_string(),
            };
            FetchError::Io(file.clone(), format!("{file}: withBinaryFile: {reason}"))
        });
    }
    let mut dirs: Vec<String> = env.resource_path.iter().map(|d| d.to_string_lossy().into_owned()).collect();
    dirs.push(String::new());
    for dir in dirs {
        let path = match dir.trim_end_matches('/') {
            "" | "." => file.clone(),
            d => format!("{d}/{file}"),
        };
        if let Ok(r) = load(&file, &path, env) {
            return Ok(r);
        }
    }
    Err(FetchError::NotFound(file))
}

fn load(name: &str, path: &str, env: &mut Env) -> std::io::Result<(Vec<u8>, Option<String>)> {
    let contents = env.read_file(path)?;
    env.info(format!("Loaded {name} from {path}"));
    Ok((contents, mime_type_for(path).map(str::to_string)))
}

/// A URI with a scheme of at least two letters; `c:/x` is a Windows path.
fn is_remote(src: &str) -> bool {
    src.find(':').is_some_and(|i| i > 1) && is_uri(&crate::uri::escape_uri(src))
}

fn http(url: &str, env: &Env) -> Result<(Vec<u8>, Option<String>), FetchError> {
    let url = crate::uri::escape_uri(url).into_owned();
    let result = match env.http {
        Some(get) => get(&url, env),
        None => Err("pandoc was compiled without HTTP support".into()),
    };
    result.map_err(|m| FetchError::Http(url, m))
}

/// MIME type (with parameters) and contents of a `data:` URI without its scheme.
fn data_uri(s: &str) -> (String, Vec<u8>) {
    let (head, data) = s.split_once(',').unwrap_or((s, ""));
    let data = percent_decode_bytes(data);
    match head.strip_suffix(";base64") {
        Some(mime) => (mime.to_string(), base64_decode(&data)),
        None => (head.to_string(), data),
    }
}

/// Text of a file that must be UTF-8.
pub fn decode_utf8(name: &str, bytes: Vec<u8>) -> Result<String, Error> {
    String::from_utf8(bytes).map_err(|e| {
        let bytes = e.as_bytes();
        let mut at = e.utf8_error().valid_up_to();
        // The error is the first byte that does not continue a sequence.
        if matches!(bytes.get(at), Some(0xC2..=0xF4)) {
            at += e.utf8_error().error_len().unwrap_or(bytes.len() - at);
        }
        let byte = bytes.get(at).copied().unwrap_or(0);
        Error::Other(
            92,
            format!(
                "UTF-8 decoding error in '{name}' at byte offset {at} ({byte:x}).\n\
                 The input must be a UTF-8 encoded text."
            ),
        )
    })
}

/// Encodes bytes in the standard base64 alphabet with padding, without line breaks.
pub fn base64_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk.iter().fold(0, |n, &b| n << 8 | u32::from(b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            let c = if i <= chunk.len() { ALPHABET[(n >> (18 - 6 * i) & 63) as usize] } else { b'=' };
            out.push(c as char);
        }
    }
    out
}

/// Decodes base64 in the standard or URL-safe alphabet, skipping other characters.
pub fn base64_decode(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0);
    for &c in s {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => continue,
        };
        acc = acc << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// Resolves `%XX` escapes.
pub fn percent_decode_bytes(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let hex = |i: usize| b.get(i).and_then(|c| (*c as char).to_digit(16));
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Resolves `%XX` escapes; the result is read as UTF-8.
pub fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    String::from_utf8(percent_decode_bytes(s)).unwrap_or_else(|_| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_uris() {
        let env = &mut Env::default();
        assert_eq!(fetch("data:image/png;base64,aGk=", env), Ok((b"hi".to_vec(), Some("image/png".into()))));
        assert_eq!(
            fetch("data:text/plain;charset=x,a%20b", env),
            Ok((b"a b".to_vec(), Some("text/plain;charset=x".into())))
        );
    }

    #[test]
    fn base64_padding() {
        assert_eq!(
            ["", "f", "fo", "foo", "foob"].map(|s| base64_encode(s.as_bytes())),
            ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]
        );
    }

    #[test]
    fn missing_file() {
        let e = fetch("no/such.png", &mut Env::default()).unwrap_err();
        assert_eq!(
            e.image_warning(&Env::default()),
            "Could not fetch resource no/such.png: replacing image with description"
        );
        assert_eq!(Error::from(e).exit_code(), 99);
    }
}
