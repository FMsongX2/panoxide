//! List markers and `word/numbering.xml`.

use crate::xml::{val, w_attr, DECLARATION};
use panoxide_core::ast::{ListNumberDelim, ListNumberStyle};
use panoxide_core::xml::Element;
use std::fmt::Write;

/// Number of the list used for paragraphs that continue an item.
pub const CONTINUATION: usize = 1000;
/// First number used for abstract definitions; reference documents use smaller ones.
const FIRST_ABSTRACT: i64 = 990;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Marker {
    None,
    Bullet,
    Task { checked: bool },
    Number(ListNumberStyle, ListNumberDelim, i64),
}

impl Marker {
    /// Identifier of the abstract numbering definition.
    fn id(self) -> String {
        match self {
            Marker::None => "990".into(),
            Marker::Bullet => "991".into(),
            Marker::Task { checked: false } => "992".into(),
            Marker::Task { checked: true } => "993".into(),
            Marker::Number(style, delim, start) => {
                let style = match style {
                    ListNumberStyle::DefaultStyle => 2,
                    ListNumberStyle::Example => 3,
                    ListNumberStyle::Decimal => 4,
                    ListNumberStyle::LowerRoman => 5,
                    ListNumberStyle::UpperRoman => 6,
                    ListNumberStyle::LowerAlpha => 7,
                    ListNumberStyle::UpperAlpha => 8,
                };
                let delim = match delim {
                    ListNumberDelim::DefaultDelim => 0,
                    ListNumberDelim::Period => 1,
                    ListNumberDelim::OneParen => 2,
                    ListNumberDelim::TwoParens => 3,
                };
                format!("99{style}{delim}{start}")
            }
        }
    }

    fn definition(self) -> String {
        let id = self.id();
        let mut s = format!(
            "<w:abstractNum w:abstractNumId=\"{id}\">{}<w:multiLevelType w:val=\"multilevel\" />",
            val("nsid", &format!("{:0>8}", format!("A{id}")))
        );
        for level in 0..9 {
            let (start, format, text, font) = self.level(level);
            let _ = write!(s, "<w:lvl w:ilvl=\"{level}\">");
            if let Some(n) = start {
                s += &val("start", &n.to_string());
            }
            let _ = write!(
                s,
                "{}{}<w:lvlJc w:val=\"left\" /><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\" /></w:pPr>",
                val("numFmt", format),
                val("lvlText", &text),
                720 * (level + 1),
            );
            if let Some(f) = font {
                let _ = write!(
                    s,
                    "<w:rPr><w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:cs=\"{f}\" w:hint=\"default\" /></w:rPr>"
                );
            }
            s += "</w:lvl>";
        }
        s + "</w:abstractNum>"
    }

    /// Start number, number format, text and font of a level.
    fn level(self, level: usize) -> (Option<i64>, &'static str, String, Option<&'static str>) {
        const LETTER: &str = "lowerLetter";
        match self {
            Marker::None => (None, "bullet", " ".into(), None),
            Marker::Task { checked } => (None, "bullet", if checked { "\u{2612}" } else { "\u{2610}" }.into(), None),
            Marker::Bullet => {
                let (text, font) =
                    [("\u{F0B7}", "Symbol"), ("o", "Courier New"), ("\u{F0A7}", "Wingdings")][level % 3];
                (None, "bullet", text.into(), Some(font))
            }
            Marker::Number(style, delim, start) => {
                let format = match style {
                    ListNumberStyle::DefaultStyle => ["decimal", LETTER, "lowerRoman"][level % 3],
                    ListNumberStyle::Example | ListNumberStyle::Decimal => "decimal",
                    ListNumberStyle::LowerRoman => "lowerRoman",
                    ListNumberStyle::UpperRoman => "upperRoman",
                    ListNumberStyle::LowerAlpha => LETTER,
                    ListNumberStyle::UpperAlpha => "upperLetter",
                };
                let n = level + 1;
                let text = match delim {
                    ListNumberDelim::DefaultDelim | ListNumberDelim::Period => format!("%{n}."),
                    ListNumberDelim::OneParen => format!("%{n})"),
                    ListNumberDelim::TwoParens => format!("(%{n})"),
                };
                (Some(start), format, text, None)
            }
        }
    }

    fn instance(self, number: usize) -> String {
        let mut s = format!("<w:num w:numId=\"{number}\">{}", val("abstractNumId", &self.id()));
        if let Marker::Number(_, _, start) = self {
            for level in 0..9 {
                let _ = write!(
                    s,
                    "<w:lvlOverride w:ilvl=\"{level}\"><w:startOverride w:val=\"{start}\" /></w:lvlOverride>"
                );
            }
        }
        s + "</w:num>"
    }
}

/// Adds the definitions for `lists` (numbered from 1000) to those of the
/// reference document.
pub fn numbering_xml(reference: &Element, lists: &[Marker]) -> String {
    let small = |e: &Element, attr: &str, limit: i64| {
        w_attr(e, attr).and_then(|v| v.parse::<i64>().ok()).is_some_and(|n| n < limit)
    };
    let mut body = String::new();
    for e in reference.children("abstractNum").filter(|e| small(e, "abstractNumId", FIRST_ABSTRACT)) {
        body += &e.to_xml();
    }
    let mut seen: Vec<Marker> = Vec::new();
    for &m in lists {
        if !seen.contains(&m) {
            seen.push(m);
            body += &m.definition();
        }
    }
    for e in reference.children("num").filter(|e| small(e, "numId", CONTINUATION as i64)) {
        body += &e.to_xml();
    }
    for (i, m) in lists.iter().enumerate() {
        body += &m.instance(CONTINUATION + i);
    }
    let (start, end) = crate::shell(reference);
    format!("{DECLARATION}{start}{body}{end}")
}
