//! Element attributes.

/// Attributes of HTML5 (and RDFa) that are written as they are; others get a `data-` prefix. Sorted.
const HTML5_ATTRIBUTES: &[&str] = &[
    "abbr", "about", "accept", "accept-charset", "accesskey", "action", "allow", "allowfullscreen",
    "allowpaymentrequest", "alt", "as", "async", "autocapitalize", "autocomplete", "autofocus", "autoplay",
    "charset", "checked", "cite", "class", "color", "cols", "colspan", "content", "contenteditable",
    "controls", "coords", "crossorigin", "data", "datatype", "datetime", "decoding", "default", "defer",
    "dir", "dirname", "disabled", "download", "draggable", "enctype", "enterkeyhint", "fetchpriority", "for",
    "form", "formaction", "formenctype", "formmethod", "formnovalidate", "formtarget", "headers", "height",
    "hidden", "high", "href", "hreflang", "http-equiv", "id", "imagesizes", "imagesrcset", "inputmode",
    "integrity", "is", "ismap", "itemid", "itemprop", "itemref", "itemscope", "itemtype", "kind", "lang",
    "list", "loading", "loop", "low", "manifest", "max", "maxlength", "media", "method", "min", "minlength",
    "multiple", "muted", "name", "nomodule", "nonce", "novalidate", "onabort", "onafterprint", "onauxclick",
    "onbeforeprint", "onbeforeunload", "onblur", "oncancel", "oncanplay", "oncanplaythrough", "onchange",
    "onclick", "onclose", "oncontextmenu", "oncopy", "oncuechange", "oncut", "ondblclick", "ondrag",
    "ondragend", "ondragenter", "ondragexit", "ondragleave", "ondragover", "ondragstart", "ondrop",
    "ondurationchange", "onemptied", "onended", "onerror", "onfocus", "onhashchange", "oninput", "oninvalid",
    "onkeydown", "onkeypress", "onkeyup", "onlanguagechange", "onload", "onloadeddata", "onloadedmetadata",
    "onloadend", "onloadstart", "onmessage", "onmessageerror", "onmousedown", "onmouseenter", "onmouseleave",
    "onmousemove", "onmouseout", "onmouseover", "onmouseup", "onoffline", "ononline", "onpagehide",
    "onpageshow", "onpaste", "onpause", "onplay", "onplaying", "onpopstate", "onprogress", "onratechange",
    "onrejectionhandled", "onreset", "onresize", "onscroll", "onsecuritypolicyviolation", "onseeked",
    "onseeking", "onselect", "onstalled", "onstorage", "onsubmit", "onsuspend", "ontimeupdate", "ontoggle",
    "onunhandledrejection", "onunload", "onvolumechange", "onwaiting", "onwheel", "open", "optimum",
    "pattern", "ping", "placeholder", "playsinline", "poster", "prefix", "preload", "property", "readonly",
    "referrerpolicy", "rel", "required", "resource", "rev", "reversed", "role", "rows", "rowspan", "sandbox",
    "scope", "selected", "shape", "size", "sizes", "slot", "span", "spellcheck", "src", "srcdoc", "srclang",
    "srcset", "start", "step", "style", "tabindex", "target", "title", "translate", "type", "typemustmatch",
    "typeof", "usemap", "value", "vocab", "width", "wrap",
];

/// Attributes that are kept in EPUB 2, those of HTML4.
const HTML4_ATTRIBUTES: &[&str] = &[
    "abbr", "accept", "accept-charset", "accesskey", "action", "align", "alink", "alt", "archive", "axis",
    "background", "bgcolor", "border", "cellpadding", "cellspacing", "char", "charoff", "charset", "checked",
    "cite", "classid", "clear", "code", "codebase", "codetype", "color", "cols", "colspan", "compact",
    "content", "coords", "data", "datetime", "declare", "defer", "dir", "disabled", "enctype", "face", "for",
    "frame", "frameborder", "headers", "height", "href", "hreflang", "hspace", "http-equiv", "ismap", "label",
    "lang", "language", "link", "longdesc", "marginheight", "marginwidth", "maxlength", "media", "method",
    "multiple", "name", "nohref", "noresize", "noshade", "nowrap", "object", "onblur", "onchange", "onclick",
    "ondblclick", "onfocus", "onkeydown", "onkeypress", "onkeyup", "onload", "onmousedown", "onmousemove",
    "onmouseout", "onmouseover", "onmouseup", "onreset", "onselect", "onsubmit", "onunload", "profile",
    "prompt", "readonly", "rel", "rev", "rows", "rowspan", "rules", "scheme", "scope", "scrolling", "selected",
    "shape", "size", "span", "src", "standby", "start", "style", "summary", "tabindex", "target", "text",
    "title", "usemap", "valign", "value", "valuetype", "version", "vlink", "vspace", "width", "xml:lang",
];

/// Attributes besides `class` that HTML4 allows on headings.
const HTML4_HEADING_ATTRIBUTES: &[&str] = &[
    "align", "dir", "lang", "onclick", "ondblclick", "onkeydown", "onkeypress", "onkeyup", "onmousedown",
    "onmousemove", "onmouseout", "onmouseover", "onmouseup", "style", "title",
];

/// Whether an attribute is valid HTML5 without a `data-` prefix.
pub fn is_html5_attribute(name: &str) -> bool {
    name.contains(':')
        || name.starts_with("data-")
        || name.starts_with("aria-")
        || HTML5_ATTRIBUTES.binary_search(&name).is_ok()
}

pub fn is_html4_attribute(name: &str) -> bool {
    HTML4_ATTRIBUTES.binary_search(&name).is_ok()
}

pub fn is_html4_heading_attribute(name: &str) -> bool {
    HTML4_HEADING_ATTRIBUTES.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_is_sorted() {
        assert!(HTML5_ATTRIBUTES.windows(2).all(|w| w[0] < w[1]));
        assert!(HTML4_ATTRIBUTES.windows(2).all(|w| w[0] < w[1]));
        assert!(is_html5_attribute("width") && !is_html5_attribute("align"));
    }
}
