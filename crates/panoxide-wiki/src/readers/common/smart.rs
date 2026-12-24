//! Typographic punctuation and math between dollar signs.

use panoxide_core::ast::{Inline, MathType};

/// The innermost quotation marks around some text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quote {
    None,
    Single,
    Double,
}

/// Dashes and ellipses at the start of `s`, with their length. With
/// `old_dashes` two hyphens are an em dash.
pub fn punctuation(s: &str, old_dashes: bool) -> Option<(&'static str, usize)> {
    if s.starts_with("...") {
        Some(("…", 3))
    } else if old_dashes {
        s.starts_with("--").then_some(("—", 2))
    } else if s.starts_with("---") {
        Some(("—", 3))
    } else {
        s.starts_with("--").then_some(("–", 2))
    }
}

/// `$math$` or `$$math$$` at the start of `s`, with its length.
pub fn dollar_math(s: &str) -> Option<(Inline, usize)> {
    let end = |s: &str| s.find("\n\n").unwrap_or(s.len());
    if let Some(r) = s.strip_prefix("$$") {
        let r = &r[..end(r)];
        if let Some(n) = r.find("$$").filter(|n| *n > 0) {
            return Some((Inline::Math(MathType::DisplayMath, r[..n].trim().to_string()), n + 4));
        }
    }
    let r = s.strip_prefix('$')?;
    let r = &r[..end(r)];
    if r.starts_with(char::is_whitespace) || r.starts_with('$') {
        return None;
    }
    let mut chars = r.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '$' => {
                let ok =
                    !r[..i].ends_with(char::is_whitespace) && !r[i + 1..].starts_with(|c: char| c.is_ascii_digit());
                return ok.then(|| (Inline::Math(MathType::InlineMath, r[..i].to_string()), i + 2));
            }
            _ => {}
        }
    }
    None
}
