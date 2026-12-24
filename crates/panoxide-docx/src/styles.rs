//! Style lookup and `word/styles.xml`.

use crate::xml::{val, w_attr, DECLARATION};
use panoxide_core::lang::Lang;
use panoxide_core::xml::{Element, Node};
use panoxide_highlight::{Style, TokenType};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Paragraph,
    Character,
    Table,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Paragraph => "paragraph",
            Kind::Character => "character",
            Kind::Table => "table",
        }
    }
}

/// Styles defined in the reference document, plus custom styles used by the document.
#[derive(Debug, Default)]
pub struct Styles {
    /// Identifier by lowercase name.
    ids: HashMap<(Kind, String), String>,
    /// Names of undefined custom styles by lowercase name.
    custom: [BTreeMap<String, String>; 2],
}

impl Styles {
    pub fn new(root: &Element) -> Styles {
        let mut ids = HashMap::new();
        for s in root.children("style") {
            let kind = match w_attr(s, "type") {
                Some("paragraph") => Kind::Paragraph,
                Some("character") => Kind::Character,
                Some("table") => Kind::Table,
                _ => continue,
            };
            let name = s.child("name").and_then(|n| w_attr(n, "val"));
            if let (Some(name), Some(id)) = (name, w_attr(s, "styleId")) {
                ids.insert((kind, name.to_lowercase()), id.to_string());
            }
        }
        Styles { ids, custom: Default::default() }
    }

    fn defined(&self, kind: Kind, name: &str) -> Option<&String> {
        self.ids.get(&(kind, name.to_lowercase()))
    }

    /// Identifier of a style; undefined styles are named after themselves.
    pub fn id(&self, kind: Kind, name: &str) -> String {
        self.defined(kind, name).cloned().unwrap_or_else(|| name.replace(' ', ""))
    }

    /// Like [`Styles::id`]; the style will be defined if necessary.
    pub fn custom_id(&mut self, kind: Kind, name: &str) -> String {
        if self.defined(kind, name).is_none() {
            let set = match kind {
                Kind::Paragraph => &mut self.custom[0],
                Kind::Character => &mut self.custom[1],
                Kind::Table => return self.id(kind, name),
            };
            set.entry(name.to_lowercase()).or_insert_with(|| name.to_string());
        }
        self.id(kind, name)
    }

    /// The reference document's styles with custom and highlighting styles
    /// added and the default language set.
    pub fn styles_xml(&self, mut root: Element, highlighting: Option<&Style>, lang: Option<&Lang>) -> String {
        if let Some(lang) = lang {
            set_language(&mut root, lang);
        }
        let mut added = String::new();
        for (kind, set) in [Kind::Paragraph, Kind::Character].into_iter().zip(&self.custom) {
            for name in set.values() {
                let id = self.id(kind, name);
                let rest = match kind {
                    Kind::Paragraph => val("basedOn", "BodyText") + "<w:qFormat />",
                    _ => val("basedOn", "BodyTextChar"),
                };
                added += &definition(kind, &id, name, &rest);
            }
        }
        if let Some(style) = highlighting {
            self.add_highlighting(style, &mut added);
        }
        let xml = root.to_xml();
        let close = format!("</{}>", crate::xml::qname(&root));
        match xml.strip_suffix(&close) {
            Some(start) => format!("{DECLARATION}{start}{added}{close}"),
            None => format!("{DECLARATION}{}>{added}{close}", xml.trim_end_matches(" />")),
        }
    }

    fn add_highlighting(&self, style: &Style, out: &mut String) {
        if self.defined(Kind::Paragraph, "Source Code").is_none() {
            let shade = style.background.as_deref().map_or(String::new(), shading);
            let rest = format!(
                "{}{}<w:pPr><w:wordWrap w:val=\"off\" />{shade}</w:pPr>",
                val("basedOn", "Normal"),
                val("link", "VerbatimChar")
            );
            *out += &definition(Kind::Paragraph, "SourceCode", "Source Code", &rest);
        }
        for token in TOKENS {
            let name = token_style(token);
            if self.defined(Kind::Character, &name).is_some() {
                continue;
            }
            let look = style.tokens.iter().find(|t| t.0 == token).map(|t| t.1.clone()).unwrap_or_default();
            let mut props = String::new();
            if look.bold {
                props += "<w:b />";
            }
            if look.italic {
                props += "<w:i />";
            }
            if let Some(c) = look.color.as_ref().or(style.default_color.as_ref()) {
                props += &val("color", c.trim_start_matches('#'));
            }
            if look.underline {
                props += "<w:u />";
            }
            if let Some(c) = look.background.as_ref().or(style.background.as_ref()) {
                props += &shading(c);
            }
            let props = if props.is_empty() { "<w:rPr />".into() } else { format!("<w:rPr>{props}</w:rPr>") };
            *out += &definition(Kind::Character, &name, &name, &(val("basedOn", "VerbatimChar") + &props));
        }
    }
}

fn shading(color: &str) -> String {
    format!("<w:shd w:val=\"clear\" w:fill=\"{}\" />", color.trim_start_matches('#'))
}

fn definition(kind: Kind, id: &str, name: &str, rest: &str) -> String {
    format!(
        "<w:style w:type=\"{}\" w:customStyle=\"1\" w:styleId=\"{}\">{}{rest}</w:style>",
        kind.name(),
        crate::xml::escape(id),
        val("name", name),
    )
}

/// Name of the character style of a token class.
pub fn token_style(t: TokenType) -> String {
    format!("{t:?}Tok")
}

const TOKENS: [TokenType; 31] = [
    TokenType::Keyword,
    TokenType::DataType,
    TokenType::DecVal,
    TokenType::BaseN,
    TokenType::Float,
    TokenType::Constant,
    TokenType::Char,
    TokenType::SpecialChar,
    TokenType::String,
    TokenType::VerbatimString,
    TokenType::SpecialString,
    TokenType::Import,
    TokenType::Comment,
    TokenType::Documentation,
    TokenType::Annotation,
    TokenType::CommentVar,
    TokenType::Other,
    TokenType::Function,
    TokenType::Variable,
    TokenType::ControlFlow,
    TokenType::Operator,
    TokenType::BuiltIn,
    TokenType::Extension,
    TokenType::Preprocessor,
    TokenType::Attribute,
    TokenType::RegionMarker,
    TokenType::Information,
    TokenType::Warning,
    TokenType::Alert,
    TokenType::Error,
    TokenType::Normal,
];

/// Sets the document language in the attribute for its kind of script.
fn set_language(root: &mut Element, lang: &Lang) {
    let mut tag = lang.language.clone();
    for part in lang.script.iter().chain(&lang.region).chain(&lang.variants) {
        tag.push('-');
        tag.push_str(part);
    }
    let attr = match lang.language.as_str() {
        "zh" | "ja" | "ko" => "eastAsia",
        "ar" | "he" => "bidi",
        _ => "val",
    };
    let mut node = root;
    for name in ["docDefaults", "rPrDefault", "rPr", "lang"] {
        let Some(child) = node.nodes.iter_mut().find_map(|n| match n {
            Node::Elem(e) if e.name == name => Some(e),
            _ => None,
        }) else {
            return;
        };
        node = child;
    }
    if let Some(a) = node.attrs.iter_mut().find(|a| a.name == attr) {
        a.value = tag;
    }
}
