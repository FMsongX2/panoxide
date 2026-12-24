//! Typst parameters given as `typst:` attributes.

use super::text::string;
use panoxide_core::ast::Attr;
use panoxide_core::lang::Lang;
use panoxide_layout::{literal, space, Doc};

/// Parameters of an element, by where they go.
#[derive(Default)]
pub struct Properties {
    /// `typst:NAME`: parameters of the element itself.
    pub element: Vec<(String, String)>,
    /// `typst:text:NAME`: parameters of the text in it.
    pub text: Vec<(String, String)>,
    /// `typst:figure:kind`.
    pub figure_kind: Option<String>,
}

impl Properties {
    pub fn new(attr: &Attr) -> Properties {
        let mut p = Properties::default();
        for (k, v) in &attr.2 {
            let Some(name) = k.strip_prefix("typst:") else { continue };
            if let Some(name) = name.strip_prefix("text:") {
                p.text.push((name.into(), v.clone()));
            } else if let Some(name) = name.strip_prefix("figure:") {
                if name == "kind" {
                    p.figure_kind = Some(v.clone());
                }
            } else {
                p.element.push((name.into(), v.clone()));
            }
        }
        p
    }

    /// Sets the text language from the `lang` attribute, before other parameters.
    pub fn add_lang_first(&mut self, attr: &Attr) {
        if let Some(l) = lang(attr) {
            self.text.insert(0, l);
        }
    }

    pub fn add_lang_last(&mut self, attr: &Attr) {
        self.text.extend(lang(attr));
    }
}

fn lang(attr: &Attr) -> Option<(String, String)> {
    let tag = &attr.2.iter().find(|(k, _)| k == "lang")?.1;
    Some(("lang".into(), string(&Lang::parse(tag)?.language)))
}

/// `name: value , name: value`, breakable at the commas.
pub fn list(properties: &[(String, String)]) -> Doc {
    let mut out = Doc::Empty;
    for (i, (k, v)) in properties.iter().enumerate() {
        if i > 0 {
            out += space() + literal(",") + space();
        }
        out += literal(&format!("{k}: {v}"));
    }
    out
}
