//! Paragraph, text and list styles.

use super::{is, FO, OFFICE, STYLE, TEXT};
use panoxide_core::ast::{ListNumberDelim, ListNumberStyle};
use panoxide_core::xml::Element;
use panoxide_core::{Error, Result};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Position {
    #[default]
    Normal,
    Super,
    Sub,
}

/// The text properties that have a counterpart in the document model.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct TextProps {
    pub italic: bool,
    pub underline: bool,
    pub bold: bool,
    pub strike: bool,
    pub position: Position,
}

impl TextProps {
    fn read(e: &Element) -> Self {
        let active = |name| e.attr_ns(STYLE, name).is_some_and(|v| v != "none");
        TextProps {
            italic: matches!(e.attr_ns(FO, "font-style"), Some("italic" | "oblique")),
            underline: active("text-underline-style"),
            bold: match e.attr_ns(FO, "font-weight") {
                Some("bold") => true,
                Some(w) => matches!(w, "700" | "800" | "900"),
                None => false,
            },
            strike: active("text-line-through-style"),
            position: e.attr_ns(STYLE, "text-position").map(position).unwrap_or_default(),
        }
    }
}

/// Reads the position at the start of a `text-position` value: `super`, `sub`
/// or a whole percentage with an optional minus sign. White space may separate
/// these tokens.
fn position(value: &str) -> Position {
    let value = value.trim_start();
    let word = value.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '\'')).unwrap_or(value.len());
    match &value[..word] {
        "super" => return Position::Super,
        "sub" => return Position::Sub,
        _ => {}
    }
    let (sign, number) = match value.strip_prefix('-') {
        Some(rest) => (Position::Sub, rest.trim_start()),
        None => (Position::Super, value),
    };
    let end = number.find(|c: char| !c.is_ascii_digit()).unwrap_or(number.len());
    let symbol = |c: char| "!@#$%&*+./<=>?\\^|:-~".contains(c);
    let percent = number[end..].trim_start().strip_prefix('%').is_some_and(|r| !r.starts_with(symbol));
    if percent && number[..end].bytes().any(|b| b != b'0') {
        sign
    } else {
        Position::Normal
    }
}

pub struct Style {
    parent: Option<String>,
    pub text: Option<TextProps>,
    /// Whether the style's own left margin marks a quotation.
    indented: bool,
}

/// How the lists of one level look; `marker` is empty for bullet lists.
#[derive(Clone)]
pub struct ListLevel {
    pub start: i64,
    pub marker: Option<(ListNumberStyle, ListNumberDelim)>,
}

pub type ListStyle = BTreeMap<usize, ListLevel>;

#[derive(Default)]
pub struct Styles {
    styles: HashMap<String, Style>,
    lists: HashMap<String, Rc<ListStyle>>,
}

impl Styles {
    /// Collects the styles below the given document roots. Later definitions
    /// replace earlier ones of the same name.
    pub fn read(roots: &[&Element]) -> Result<Self> {
        let mut out = Styles::default();
        let mut found = false;
        for root in roots {
            for group in ["styles", "automatic-styles"] {
                for g in root.elements().filter(|e| is(e, OFFICE, group)) {
                    found = true;
                    for e in g.elements() {
                        out.add(e);
                    }
                }
            }
        }
        if !found {
            return Err(Error::Parse("Could not read styles".into()));
        }
        Ok(out)
    }

    fn add(&mut self, e: &Element) {
        let Some(name) = e.attr_ns(STYLE, "name") else { return };
        if is(e, STYLE, "style") {
            let child = |name: &str| e.elements().find(|c| is(c, STYLE, name));
            let margin = child("paragraph-properties").and_then(|p| p.attr_ns(FO, "margin-left"));
            let style = Style {
                parent: e.attr_ns(STYLE, "parent-style-name").map(str::to_string),
                text: child("text-properties").map(TextProps::read),
                indented: margin.is_some_and(is_quote_margin),
            };
            self.styles.insert(name.to_string(), style);
        } else if is(e, TEXT, "list-style") {
            let mut levels = ListStyle::new();
            for l in e.elements().filter(|l| l.ns.as_deref() == Some(TEXT)) {
                let level = l.attr_ns(TEXT, "level").and_then(|v| v.trim().parse().ok());
                if let (Some(level), Some(look)) = (level, list_level(l)) {
                    levels.insert(level, look);
                }
            }
            self.lists.insert(name.to_string(), Rc::new(levels));
        }
    }

    pub fn get(&self, name: &str) -> Option<&Style> {
        self.styles.get(name)
    }

    pub fn list(&self, name: &str) -> Option<Rc<ListStyle>> {
        self.lists.get(name).cloned()
    }

    /// Whether the style or one of its ancestors has a left margin that marks
    /// quotations.
    pub fn is_quote(&self, name: &str) -> bool {
        let mut seen = HashSet::new();
        let mut current = Some(name);
        while let Some(name) = current {
            let Some(style) = self.get(name) else { return false };
            if style.indented {
                return true;
            }
            if !seen.insert(name) {
                return false;
            }
            current = style.parent.as_deref();
        }
        false
    }

    /// Whether the style is the one for preformatted text or a child of it.
    pub fn is_preformatted(&self, name: &str) -> bool {
        const PREFORMATTED: &str = "Preformatted_20_Text";
        self.get(name).is_some_and(|s| name == PREFORMATTED || s.parent.as_deref() == Some(PREFORMATTED))
    }
}

fn list_level(e: &Element) -> Option<ListLevel> {
    match e.name.as_str() {
        "list-level-style-bullet" | "list-level-style-image" => {
            return Some(ListLevel { start: 1, marker: None })
        }
        "list-level-style-number" => {}
        _ => return None,
    }
    let start = e.attr_ns(TEXT, "start-value").and_then(|v| v.trim().parse().ok()).unwrap_or(1);
    let style = match e.attr_ns(STYLE, "num-format") {
        Some("1") => ListNumberStyle::Decimal,
        Some("a") => ListNumberStyle::LowerAlpha,
        Some("A") => ListNumberStyle::UpperAlpha,
        Some("i") => ListNumberStyle::LowerRoman,
        Some("I") => ListNumberStyle::UpperRoman,
        _ => return Some(ListLevel { start, marker: None }),
    };
    let affix = |name| e.attr_ns(STYLE, name).filter(|v| !v.is_empty());
    let delim = match (affix("num-prefix"), affix("num-suffix")) {
        (Some("("), Some(")")) => ListNumberDelim::TwoParens,
        (None, Some(")")) => ListNumberDelim::OneParen,
        (None, Some(".")) => ListNumberDelim::Period,
        _ => ListNumberDelim::DefaultDelim,
    };
    Some(ListLevel { start, marker: Some((style, delim)) })
}

/// Whether a left margin is wide enough to mark a quotation: more than 5 mm
/// after rounding, or more than 5 percent.
fn is_quote_margin(value: &str) -> bool {
    let value = value.trim_start();
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let whole = digits(value);
    if whole == 0 {
        return false;
    }
    let mut end = whole;
    if value[end..].starts_with('.') && digits(&value[end + 1..]) > 0 {
        end += 1 + digits(&value[end + 1..]);
    }
    if value[end..].starts_with(['e', 'E']) {
        let sign = usize::from(value[end + 1..].starts_with(['+', '-']));
        let exp = digits(&value[end + 1 + sign..]);
        if exp > 0 {
            end += 1 + sign + exp;
        }
    }
    let Ok(n) = value[..end].parse::<f64>() else { return false };
    const POINT: f64 = 25.4 / 72.0;
    let mm = match &value[end..] {
        "mm" => n,
        "cm" => n * 10.0,
        "in" => n * 25.4,
        "pt" | "px" => n * POINT,
        "pc" => n * 12.0 * POINT,
        "em" => n * 16.0 * POINT,
        "%" => return end == whole && n > 5.0,
        _ => return false,
    };
    mm.round_ties_even() > 5.0
}
