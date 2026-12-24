//! Conversion of HTML attribute lists to pandoc attributes.

use panoxide_core::ast::Attr;
use panoxide_core::util::css_declarations;
use std::collections::HashSet;

/// HTML attribute names; `data-NAME` keeps its prefix for these so that it
/// cannot be mistaken for the real attribute. Sorted.
#[rustfmt::skip]
pub const HTML_ATTRIBUTES: &[&str] = &[
    "abbr", "about", "accept", "accept-charset", "accesskey", "action", "align", "alink", "allow",
    "allowfullscreen", "allowpaymentrequest", "allowusermedia", "alt", "archive", "as", "async", "autocapitalize",
    "autocomplete", "autofocus", "autoplay", "axis", "background", "bgcolor", "border", "cellpadding",
    "cellspacing", "char", "charoff", "charset", "checked", "cite", "class", "classid", "clear", "code", "codebase",
    "codetype", "color", "cols", "colspan", "compact", "content", "contenteditable", "controls", "coords",
    "crossorigin", "data", "datatype", "datetime", "declare", "decoding", "default", "defer", "dir", "dirname",
    "disabled", "download", "draggable", "enctype", "enterkeyhint", "face", "fetchpriority", "for", "form",
    "formaction", "formenctype", "formmethod", "formnovalidate", "formtarget", "frame", "frameborder", "headers",
    "height", "hidden", "high", "href", "hreflang", "hspace", "http-equiv", "id", "imagesizes", "imagesrcset",
    "inputmode", "integrity", "is", "ismap", "itemid", "itemprop", "itemref", "itemscope", "itemtype", "kind",
    "label", "lang", "language", "link", "list", "loading", "longdesc", "loop", "low", "manifest", "marginheight",
    "marginwidth", "max", "maxlength", "media", "method", "min", "minlength", "multiple", "muted", "name", "nohref",
    "nomodule", "nonce", "noresize", "noshade", "novalidate", "nowrap", "object", "onabort", "onafterprint",
    "onauxclick", "onbeforeprint", "onbeforeunload", "onblur", "oncancel", "oncanplay", "oncanplaythrough",
    "onchange", "onclick", "onclose", "oncontextmenu", "oncopy", "oncuechange", "oncut", "ondblclick", "ondrag",
    "ondragend", "ondragenter", "ondragexit", "ondragleave", "ondragover", "ondragstart", "ondrop",
    "ondurationchange", "onemptied", "onended", "onerror", "onfocus", "onhashchange", "oninput", "oninvalid",
    "onkeydown", "onkeypress", "onkeyup", "onlanguagechange", "onload", "onloadeddata", "onloadedmetadata",
    "onloadend", "onloadstart", "onmessage", "onmessageerror", "onmousedown", "onmouseenter", "onmouseleave",
    "onmousemove", "onmouseout", "onmouseover", "onmouseup", "onoffline", "ononline", "onpagehide", "onpageshow",
    "onpaste", "onpause", "onplay", "onplaying", "onpopstate", "onprogress", "onratechange", "onrejectionhandled",
    "onreset", "onresize", "onscroll", "onsecuritypolicyviolation", "onseeked", "onseeking", "onselect",
    "onstalled", "onstorage", "onsubmit", "onsuspend", "ontimeupdate", "ontoggle", "onunhandledrejection",
    "onunload", "onvolumechange", "onwaiting", "onwheel", "open", "optimum", "pattern", "ping", "placeholder",
    "playsinline", "poster", "prefix", "preload", "profile", "prompt", "property", "readonly", "referrerpolicy",
    "rel", "required", "resource", "rev", "reversed", "role", "rows", "rowspan", "rules", "sandbox", "scheme",
    "scope", "scrolling", "selected", "shape", "size", "sizes", "slot", "span", "spellcheck", "src", "srcdoc",
    "srclang", "srcset", "standby", "start", "step", "style", "summary", "tabindex", "target", "text", "title",
    "translate", "type", "typemustmatch", "typeof", "usemap", "valign", "value", "valuetype", "version", "vlink",
    "vocab", "vspace", "width", "wrap",
];

pub type Attrs = [(String, String)];

/// Value of the first attribute called `name`.
pub fn get<'a>(attrs: &'a Attrs, name: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// Attributes under their pandoc names, without repeated ones.
fn normalized(attrs: &Attrs) -> impl Iterator<Item = (&str, &str)> {
    let mut seen = HashSet::new();
    attrs.iter().filter_map(move |(k, v)| {
        let key = match k.strip_prefix("data-") {
            Some(rest) if HTML_ATTRIBUTES.binary_search(&rest).is_err() => rest,
            _ if k == "xml:lang" => "lang",
            _ => k.as_str(),
        };
        seen.insert(key).then_some((key, v.as_str()))
    })
}

/// All attributes as key-value pairs.
pub fn distinct(attrs: &Attrs) -> Vec<(String, String)> {
    normalized(attrs).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// Identifier, classes and remaining attributes, leaving out those in `skip`.
/// Without an `id`, `name` is the identifier. `epub:type` also adds classes.
pub fn to_attr(attrs: &Attrs, skip: &[&str]) -> Attr {
    let mut out = Attr::empty();
    let words = |v: &str| v.split_whitespace().map(String::from).collect::<Vec<_>>();
    let (mut id, mut name) = (None, None);
    for (key, v) in normalized(attrs) {
        match key {
            "id" => id = Some(v),
            "name" => name = Some(v),
            "class" => {
                out.1.splice(0..0, words(v));
            }
            _ if skip.contains(&key) => {}
            _ => {
                if key == "epub:type" {
                    out.1.extend(words(v));
                }
                out.2.push((key.to_string(), v.to_string()));
            }
        }
    }
    out.0 = id.or(name).unwrap_or("").to_string();
    out
}

/// Attributes of a heading: `name` stays an ordinary attribute and
/// `epub:type` adds no classes.
pub fn heading_attr(attrs: &Attrs) -> Attr {
    let mut out = Attr::empty();
    for (key, v) in normalized(attrs) {
        match key {
            "id" => out.0 = v.to_string(),
            "class" => out.1 = v.split_whitespace().map(String::from).collect(),
            _ => out.2.push((key.to_string(), v.to_string())),
        }
    }
    out
}

/// Value of the first declaration of `property`.
pub fn css_get<'a>(style: &'a str, property: &str) -> Option<&'a str> {
    css_declarations(style).into_iter().find(|(k, _)| *k == property).map(|(_, v)| v)
}
