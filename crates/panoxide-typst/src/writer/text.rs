//! Escaping of text, strings and labels.

use panoxide_core::resource::percent_decode;
use panoxide_layout::{after_break, literal, Doc};

/// Text in markup mode. `after_space` tells whether it follows white space
/// rather than other content or the start of a content block; `term` is set
/// in the terms of definition lists.
pub fn text(s: &str, smart: bool, term: bool, after_space: bool) -> Doc {
    let mut out = String::with_capacity(s.len());
    // Characters that are markup only at the start of a line.
    let line_start = s.starts_with(['+', '-', '=', '/'])
        || s.strip_suffix('.').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    // Characters that would continue the expression before the text.
    if s.starts_with(';') || (s.starts_with('.') && s.len() > 1) || (s.starts_with('(') && !after_space) {
        out.push('\\');
    }
    let mut prev = '\0';
    for c in s.chars() {
        match c {
            '\u{a0}' => out.push('~'),
            '\u{2019}' if smart => out.push('\''),
            '\u{2013}' if smart => out.push_str("--"),
            '\u{2014}' if smart => out.push_str("---"),
            _ => {
                let escaped = match c {
                    '#' | '$' | '*' | '<' | '>' | '@' | '[' | '\\' | ']' | '_' | '`' | '~' => true,
                    '"' | '\'' => smart,
                    '-' => smart && prev == '-',
                    '/' => prev == '/',
                    ':' => term,
                    _ => false,
                };
                if escaped {
                    out.push('\\');
                }
                out.push(c);
            }
        }
        prev = c;
    }
    if line_start {
        after_break("\\") + literal(&out)
    } else {
        literal(&out)
    }
}

/// A string literal.
pub fn string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Whether `<name>` is a valid label.
fn is_label(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| unicode_ident::is_xid_continue(c) || matches!(c, '-' | '.' | ':'))
}

/// A reference to a label in code mode: `<name>` or `label("any name")`.
pub fn label_expr(id: &str) -> String {
    let id = percent_decode(id);
    if id.is_empty() {
        String::new()
    } else if is_label(&id) {
        format!("<{id}>")
    } else {
        format!("label({})", string(&id))
    }
}

/// A label attached to the element before it in markup mode.
pub fn label(id: &str) -> Doc {
    let expr = label_expr(id);
    if expr.starts_with("label") {
        literal(&format!("#{expr}"))
    } else {
        literal(&expr)
    }
}

/// `@id`, if the citation key can be written this way.
pub fn reference(id: &str) -> Option<String> {
    let id = percent_decode(id);
    (id.is_empty() || is_label(&id)).then(|| format!("@{id}"))
}
