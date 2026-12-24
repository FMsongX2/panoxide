//! Language tags (BCP 47), as given in the `lang` metadata field and attribute.

use crate::ast::Meta;
use crate::util::stringify_meta;
use crate::{Env, WriterOptions};

/// A language tag, with subtags in their conventional case. Extensions and
/// private-use subtags are dropped.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Lang {
    /// Primary language, including extended language subtags (`zh-yue`).
    pub language: String,
    pub script: Option<String>,
    pub region: Option<String>,
    pub variants: Vec<String>,
}

impl Lang {
    /// Parses a tag. Only the primary subtag is required to be well-formed;
    /// what follows is read as far as it makes sense.
    pub fn parse(tag: &str) -> Option<Lang> {
        // Anything after white space is ignored.
        let mut parts = tag.split(char::is_whitespace).next()?.split(['-', '_']).peekable();
        let first = parts.next()?;
        let alpha = |s: &str| s.bytes().all(|b| b.is_ascii_alphabetic());
        if !alpha(first) || !(2..=8).contains(&first.len()) {
            return None;
        }
        let mut language = first.to_ascii_lowercase();
        if first.len() < 4 {
            while let Some(p) = parts.next_if(|p| p.len() == 3 && alpha(p)) {
                language.push('-');
                language.push_str(&p.to_ascii_lowercase());
            }
        }
        let script = parts.next_if(|p| p.len() == 4 && alpha(p)).map(|p| {
            let mut s = p.to_ascii_lowercase();
            s[..1].make_ascii_uppercase();
            s
        });
        let region = parts
            .next_if(|p| (p.len() == 2 && alpha(p)) || (p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit())))
            .map(str::to_ascii_uppercase);
        let is_variant = |p: &&str| (5..=8).contains(&p.len()) || (p.len() == 4 && p.as_bytes()[0].is_ascii_digit());
        let variants = std::iter::from_fn(|| parts.next_if(is_variant)).map(str::to_ascii_lowercase).collect();
        Some(Lang { language, script, region, variants })
    }

    /// Like [`Lang::parse`], warning about invalid values.
    pub fn parse_or_warn(tag: &str, env: &mut Env) -> Option<Lang> {
        let lang = Lang::parse(tag);
        if lang.is_none() {
            env.warn(format!("Invalid 'lang' value '{tag}'.\n  Use an IETF language tag like 'en-US'."));
        }
        lang
    }

    /// Whether text in this language is written from right to left.
    pub fn is_rtl(&self) -> bool {
        const RTL: &[&str] = &["ar", "ckb", "dv", "fa", "he", "sd", "ur", "yi"];
        RTL.contains(&self.language.as_str())
    }
}

/// The document's `lang`: the variable if set, else the metadata field.
pub fn document_lang(opts: &WriterOptions, meta: &Meta) -> Option<String> {
    match opts.variables.get("lang") {
        Some(v) => v.as_str().map(str::to_string),
        None => meta.get("lang").map(stringify_meta),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tags() {
        let l = Lang::parse("zh-cmn-hans_cn").unwrap();
        assert_eq!(
            (l.language.as_str(), l.script.as_deref(), l.region.as_deref()),
            ("zh-cmn", Some("Hans"), Some("CN"))
        );
        assert_eq!(Lang::parse("de-1996-DE").unwrap().region, None);
        assert_eq!(Lang::parse("de-AT%").unwrap().region, None);
        assert_eq!(Lang::parse("de AT").unwrap().region, None);
        for bad in ["", "C", "x-foo", "zz1", "dé", "abcdefghi", "de%", "de.AT", " de"] {
            assert!(Lang::parse(bad).is_none(), "{bad}");
        }
    }
}
