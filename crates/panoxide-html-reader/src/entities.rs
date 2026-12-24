// The names come from tagsoup 0.14.8, module Text.HTML.TagSoup.Entity.
// Copyright Neil Mitchell 2006-2019. License: BSD-3-Clause, see licenses/tagsoup.txt.
//! Named character references as HTML tokenizers accept them.

/// Text for a named character reference. `semicolon` tells whether the name
/// was terminated by one; only names from HTML 4 work without it.
pub fn lookup(name: &str, semicolon: bool) -> Option<&'static str> {
    if !semicolon && WITHOUT_SEMICOLON.binary_search(&name).is_err() {
        return None;
    }
    panoxide_core::uri::named_entity(name)
}

/// Sorted.
#[rustfmt::skip]
static WITHOUT_SEMICOLON: &[&str] = &[
    "AElig", "AMP", "Aacute", "Acirc", "Agrave", "Aring", "Atilde", "Auml", "COPY", "Ccedil", "ETH", "Eacute",
    "Ecirc", "Egrave", "Euml", "GT", "Iacute", "Icirc", "Igrave", "Iuml", "LT", "Ntilde", "Oacute", "Ocirc", "Ograve",
    "Oslash", "Otilde", "Ouml", "QUOT", "REG", "THORN", "Uacute", "Ucirc", "Ugrave", "Uuml", "Yacute", "aacute",
    "acirc", "acute", "aelig", "agrave", "amp", "aring", "atilde", "auml", "brvbar", "ccedil", "cedil", "cent",
    "copy", "curren", "deg", "divide", "eacute", "ecirc", "egrave", "eth", "euml", "frac12", "frac14", "frac34", "gt",
    "iacute", "icirc", "iexcl", "igrave", "iquest", "iuml", "laquo", "lt", "macr", "micro", "middot", "nbsp", "not",
    "ntilde", "oacute", "ocirc", "ograve", "ordf", "ordm", "oslash", "otilde", "ouml", "para", "plusmn", "pound",
    "quot", "raquo", "reg", "sect", "shy", "sup1", "sup2", "sup3", "szlig", "thorn", "times", "uacute", "ucirc",
    "ugrave", "uml", "uuml", "yacute", "yen", "yuml",
];
