//! Attributes in markdown, markua and HTML syntax.

use panoxide_core::ast::Attr;
use panoxide_layout::{hsep, inside, literal, Doc};

/// `{#id .class key="value"}` on one line. `prefix` goes before the identifier.
pub fn markdown_attributes(prefix: &str, attr: &Attr) -> String {
    format!("{{{}}}", items(prefix, attr).collect::<Vec<_>>().join(" "))
}

/// `{#id .class key="value"}`; lines may break between the attributes.
pub fn breakable_attributes(prefix: &str, attr: &Attr) -> Doc {
    inside("{", "}", hsep(items(prefix, attr).map(|s| literal(&s))))
}

fn items<'a>(prefix: &str, Attr(id, classes, kvs): &'a Attr) -> impl Iterator<Item = String> + use<'a> {
    let id = (!id.is_empty()).then(|| format!("#{}", escaped(&format!("{prefix}{id}"))));
    let classes = classes.iter().filter(|c| !c.is_empty()).map(|c| format!(".{}", escaped(c)));
    id.into_iter().chain(classes).chain(kvs.iter().map(|(k, v)| {
        format!("{k}=\"{}\"", escaped(v))
    }))
}

fn escaped(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `{id: x, class: y, key: value}`, or nothing without attributes.
/// `extra` is written between the classes and the other attributes.
pub fn markua_attributes(prefix: &str, Attr(id, classes, kvs): &Attr, extra: Vec<(&str, Doc)>) -> Doc {
    let id = (!id.is_empty()).then(|| ("id", literal(&format!("{prefix}{id}"))));
    let classes = classes.iter().map(|c| ("class", literal(c)));
    let kvs = kvs.iter().map(|(k, v)| (k.as_str(), literal(v)));
    let mut out = Doc::Empty;
    for (k, v) in id.into_iter().chain(classes).chain(extra).chain(kvs) {
        out += literal(if out.is_empty() { "{" } else { ", " }) + literal(&format!("{k}: "));
        // Only text is quoted.
        out += if matches!(k, "alt" | "title") { inside("\"", "\"", v) } else { v };
    }
    if !out.is_empty() {
        out += "}";
    }
    out
}

/// Attributes in HTML syntax, each on one line.
pub fn html_attributes(Attr(id, classes, kvs): &Attr) -> impl Iterator<Item = Doc> {
    let id = Attr(id.clone(), Vec::new(), Vec::new());
    let classes = Attr(String::new(), classes.clone(), Vec::new());
    let kvs: Vec<_> = kvs.iter().map(|kv| Attr(String::new(), Vec::new(), vec![kv.clone()])).collect();
    [id, classes].into_iter().chain(kvs).map(|a| literal(panoxide_html::attributes(&a).trim_start()))
}

/// The start tag of an HTML `div`; lines may break between the attributes. With
/// `interpret_markdown`, `markdown="1"` marks contents to be parsed.
pub fn div_start_tag(attr: &Attr, interpret_markdown: bool) -> Doc {
    let mut attributes: Vec<_> = html_attributes(attr).collect();
    if interpret_markdown {
        // After the identifier and the classes.
        attributes.insert(2, literal("markdown=\"1\""));
    }
    attributes.retain(|a| !a.is_empty());
    literal(if attributes.is_empty() { "<div" } else { "<div " }) + hsep(attributes) + ">"
}
