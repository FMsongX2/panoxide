//! Attributes such as `(class#id){style}[lang]`.

use panoxide_core::ast::Attr;

/// Parses an alignment followed by attributes; also gives their length.
pub fn parse(s: &str) -> (Attr, usize) {
    let mut a = Attr::empty();
    let mut rest = s;
    for (mark, align) in [("<>", "justify"), ("=", "center"), ("<", "left"), (">", "right")] {
        if let Some(r) = s.strip_prefix(mark) {
            add_style(&mut a, &format!("text-align:{align}"));
            rest = r;
            break;
        }
    }
    while let Some(n) = attribute(rest, &mut a) {
        rest = &rest[n..];
    }
    (a, s.len() - rest.len())
}

/// The alignment alone, for table cells.
pub fn alignment_length(s: &str) -> usize {
    ["<>", "=", "<", ">"].iter().find(|m| s.starts_with(**m)).map_or(0, |m| m.len())
}

fn attribute(s: &str, a: &mut Attr) -> Option<usize> {
    let close = match s.as_bytes().first()? {
        b'(' => ')',
        b'{' => '}',
        b'[' => ']',
        _ => return None,
    };
    let n = s.find([close, '\n']).filter(|n| s[*n..].starts_with(close))?;
    let text = &s[1..n];
    match close {
        ')' => {
            let mut words: Vec<&str> = text.split_whitespace().rev().collect();
            a.0.clear();
            if words.first().is_some_and(|w| w.starts_with('#')) {
                a.0 = words.remove(0)[1..].to_string();
            }
            a.1 = words.into_iter().map(str::to_string).collect();
        }
        _ if text.is_empty() || text.starts_with(' ') || (close == ']' && text.contains(' ')) => return None,
        '}' => add_style(a, text),
        _ => {
            a.2.retain(|(k, _)| k != "lang");
            a.2.insert(0, ("lang".into(), text.to_string()));
        }
    }
    Some(n + 1)
}

/// Puts a declaration before the ones that are there.
fn add_style(a: &mut Attr, declarations: &str) {
    let old = a.2.iter().position(|(k, _)| k == "style").map(|i| a.2.remove(i).1);
    a.2.insert(0, ("style".into(), format!("{declarations};{}", old.unwrap_or_default())));
}

/// Replaces the style of an image by its width and height.
pub fn image_size(mut a: Attr) -> Attr {
    let style = a.2.iter().position(|(k, _)| k == "style").map(|i| a.2.remove(i).1).unwrap_or_default();
    let size = style.split(';').filter_map(|d| d.split_once(':')).map(|(k, v)| (k.trim(), v.trim()));
    let size = size.filter(|(k, _)| matches!(*k, "width" | "height"));
    a.2.extend(size.map(|(k, v)| (k.to_string(), v.to_string())));
    a
}
