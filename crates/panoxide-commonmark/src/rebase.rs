//! Relative link targets made relative to the working directory, ported from
//! commonmark-extensions 0.2.7.3, `Commonmark.Extensions.RebaseRelativePaths`.
//! Copyright John MacFarlane (c) 2018. BSD-3-Clause, see
//! `licenses/commonmark-hs.txt`.

use panoxide_core::uri::is_absolute_uri;

/// Prepends the directory of `source` to `path` if it is a relative path.
pub fn rebase_path(source: &str, path: String) -> String {
    let dir = match source.rfind('/') {
        Some(0) => "/",
        Some(i) => source[..i].trim_end_matches('/'),
        None => return path,
    };
    if dir == "."
        || path.is_empty()
        || path.starts_with(['#', '/'])
        || is_windows_absolute(&path)
        || is_absolute_uri(&path)
    {
        return path;
    }
    format!("{dir}/{path}")
}

/// An absolute Windows path such as `c:\x` or `\\server\x`.
fn is_windows_absolute(path: &str) -> bool {
    match path.as_bytes() {
        [drive, b':', b'/' | b'\\', ..] => drive.is_ascii_alphabetic(),
        [b'\\', b'/' | b'\\', ..] => true,
        _ => false,
    }
}
