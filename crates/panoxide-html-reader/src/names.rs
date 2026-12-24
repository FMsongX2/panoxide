//! Element categories and the rules for omitted closing tags.

/// Elements that end inline content even without closing tags around them. Sorted.
#[rustfmt::skip]
const BLOCK: &[&str] = &[
    "address", "article", "aside", "blockquote", "body", "canvas", "caption", "case", "center", "col", "colgroup",
    "dd", "default", "details", "dir", "div", "dl", "dt", "fieldset", "figcaption", "figure", "footer", "form",
    "frameset", "h1", "h2", "h3", "h4", "h5", "h6", "head", "header", "hgroup", "hr", "html", "isindex", "li",
    "main", "menu", "meta", "nav", "noframes", "ol", "output", "p", "pre", "script", "section", "summary", "switch",
    "table", "tbody", "td", "textarea", "tfoot", "th", "thead", "title", "tr", "ul",
];

/// Elements that are inline inside a paragraph or heading and block-level elsewhere. Sorted.
const EITHER: &[&str] = &[
    "applet", "area", "audio", "button", "del", "embed", "iframe", "ins", "map", "noscript", "object", "progress",
    "source", "style", "svg", "track", "video",
];

/// Elements whose start ends an open paragraph. Sorted.
const ENDS_PARAGRAPH: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "dir",
    "div",
    "dl",
    "fieldset",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "ul",
];

/// Elements whose start ends an open heading. Sorted.
const ENDS_HEADING: &[&str] = &["div", "dl", "h1", "h2", "h3", "h4", "h5", "h6", "ol", "p", "table", "ul"];

/// Elements that are left out when they hold a title page. Sorted.
const GROUPING: &[&str] = &[
    "blockquote",
    "dd",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "hr",
    "li",
    "main",
    "ol",
    "p",
    "pre",
    "section",
    "ul",
];

fn is_in(set: &[&str], name: &str) -> bool {
    set.binary_search(&name).is_ok()
}

pub fn is_block(name: &str) -> bool {
    is_in(BLOCK, name)
}

pub fn is_grouping(name: &str) -> bool {
    is_in(GROUPING, name)
}

/// Whether an unknown or unsupported tag may appear in inline content.
pub fn is_inline_tag(name: &str, in_paragraph: bool) -> bool {
    if name.starts_with(['!', '?']) {
        return in_paragraph && !name.starts_with("!DOCTYPE");
    }
    !is_block(name) && (in_paragraph || !is_in(EITHER, name))
}

pub fn heading_level(name: &str) -> Option<i64> {
    match name.as_bytes() {
        [b'h', d @ b'1'..=b'6'] => Some((d - b'0') as i64),
        _ => None,
    }
}

/// Whether the start of `next` implies the end of the open element `open`.
pub fn start_closes(open: &str, next: &str) -> bool {
    match open {
        "p" => is_in(ENDS_PARAGRAPH, next),
        "li" => next == "li",
        "dt" | "dd" => matches!(next, "dt" | "dd"),
        "td" | "th" => matches!(next, "td" | "th" | "tr"),
        "tr" => matches!(next, "tr" | "tbody" | "tfoot"),
        "thead" => matches!(next, "tbody" | "tfoot"),
        "tbody" => matches!(next, "tbody" | "tfoot"),
        "colgroup" => matches!(next, "thead" | "tbody" | "tfoot" | "tr"),
        "del" | "ins" => false,
        "a" if next == "a" => true,
        _ if heading_level(open).is_some() => is_in(ENDS_HEADING, next),
        _ if is_block(open) => false,
        _ => is_block(next) || next == "style",
    }
}

/// Whether the end of `next` implies the end of the open element `open`.
pub fn end_closes(open: &str, next: &str) -> bool {
    match (open, next) {
        ("table" | "caption", _) => false,
        ("p", "case" | "default" | "switch" | "title") => false,
        ("p", "script" | "style" | "textarea") => true,
        ("p", _) => is_block(next),
        ("td" | "th", "td" | "th") => false,
        ("li", "ul" | "ol") | ("dt" | "dd", "dl") => true,
        ("td" | "th" | "tr" | "thead" | "tbody" | "tfoot" | "colgroup", "table") => true,
        ("tr", "thead" | "tbody" | "tfoot") => true,
        (_, "td" | "th") => is_block(open),
        _ => false,
    }
}
