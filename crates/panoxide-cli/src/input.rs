//! Reading of input files.

use panoxide_core::*;
use std::io::Read;

/// The error of a failed file operation, worded like GHC's I/O errors.
pub fn io_error(path: &str, e: &std::io::Error) -> Error {
    use std::io::ErrorKind::*;
    let reason = match e.kind() {
        NotFound => "does not exist (No such file or directory)".into(),
        PermissionDenied => "permission denied (Permission denied)".into(),
        IsADirectory => "inappropriate type (Is a directory)".into(),
        _ => e.to_string(),
    };
    Error::Io(format!("{path}: withBinaryFile: {reason}"))
}

pub fn read_file(path: &str) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| io_error(path, &e))
}

/// Reads a UTF-8 file.
pub fn read_text(path: &str) -> Result<String> {
    decode(path, read_file(path)?)
}

/// Text of a file that must be UTF-8, without a byte order mark and carriage returns.
pub fn decode(name: &str, bytes: Vec<u8>) -> Result<String> {
    Ok(clean(resource::decode_utf8(name, bytes)?))
}

/// Text of an input. If it is not UTF-8, it is taken for Latin-1, in HTML for Windows-1252.
fn decode_input(name: &str, bytes: Vec<u8>, html: bool, env: &mut Env) -> String {
    let text = String::from_utf8(bytes).unwrap_or_else(|e| {
        let name = if name == "-" { "input" } else { name };
        env.warn(format!("{name} is not UTF-8 encoded: falling back to latin1."));
        e.as_bytes().iter().map(|&b| if html { windows_1252(b) } else { char::from(b) }).collect()
    });
    clean(text)
}

fn windows_1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9f => HIGH[usize::from(b - 0x80)],
        b => char::from(b),
    }
}

/// Drops a byte order mark and carriage returns.
fn clean(mut text: String) -> String {
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    if text.contains('\r') {
        text.retain(|c| c != '\r');
    }
    text
}

/// Reads an input named on the command line: `-`, a URL or a file.
pub fn read_source(name: &str, env: &mut Env) -> Result<Vec<u8>> {
    if name == "-" {
        let mut b = Vec::new();
        std::io::stdin().read_to_end(&mut b)?;
        return Ok(b);
    }
    if let Some(path) = name.strip_prefix("file://") {
        return read_file(path);
    }
    if name.starts_with("http://") || name.starts_with("https://") {
        return Ok(resource::fetch(name, env)?.0);
    }
    read_file(name)
}

/// The name of an input as it appears in messages: empty for standard input.
fn source_name(f: &str) -> String {
    if f == "-" {
        String::new()
    } else {
        f.to_string()
    }
}

/// Reads all inputs for a text reader; returns the text and the name and start offset of each.
pub fn read_texts(files: &[String], html: bool, env: &mut Env) -> Result<(String, Vec<(String, usize)>)> {
    let parts = files
        .iter()
        .map(|f| {
            let bytes = read_source(f, env)?;
            Ok((source_name(f), decode_input(f, bytes, html, env)))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(join(parts))
}

/// Concatenates inputs, separating them with a blank line like pandoc.
fn join(parts: Vec<(String, String)>) -> (String, Vec<(String, usize)>) {
    let single = parts.len() == 1;
    let mut text = String::new();
    let mut sources = Vec::with_capacity(parts.len());
    for (name, part) in parts {
        sources.push((name, text.len()));
        if single {
            return (part, sources);
        }
        text.push_str(&part);
        if !part.is_empty() && !part.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
    }
    (text, sources)
}

/// Inputs for a custom reader: each ends with a blank line.
pub fn read_sources(files: &[String], binary: bool, env: &mut Env) -> Result<Vec<(String, Vec<u8>)>> {
    files
        .iter()
        .map(|f| {
            let bytes = read_source(f, env)?;
            if binary {
                return Ok((source_name(f), bytes));
            }
            let (mut text, _) = join(vec![(String::new(), decode_input(f, bytes, false, env)), Default::default()]);
            text.pop();
            Ok((source_name(f), text.into_bytes()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inputs_are_separated_by_blank_lines() {
        let part = |s: &str| (String::new(), s.to_string());
        assert_eq!(join(vec![part("a"), part(""), part("b\n")]).0, "a\n\n\nb\n\n");
        assert_eq!(join(vec![part("a")]).0, "a");
        assert_eq!(decode("x", b"\xEF\xBB\xBFa\r\nb".to_vec()).unwrap(), "a\nb");
    }
}
