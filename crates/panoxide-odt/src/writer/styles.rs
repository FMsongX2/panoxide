//! Automatic styles collected while the content is written.

use super::xml::{block, empty, inline};
use panoxide_core::ast::{ListNumberDelim, ListNumberStyle};
use panoxide_core::lang::Lang;
use panoxide_layout::{hcat, literal, vcat, Doc};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Character formatting. The order decides which value of a property set by
/// several styles wins: the last one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TextStyle {
    Italic,
    Bold,
    Underline,
    Strikeout,
    Subscript,
    Superscript,
    SmallCaps,
    Lang(Lang),
}

impl TextStyle {
    /// Name of the predefined style with just this formatting.
    fn predefined(&self) -> Option<&'static str> {
        Some(match self {
            TextStyle::Italic => "Emphasis",
            TextStyle::Bold => "Strong_20_Emphasis",
            TextStyle::Strikeout => "Strikeout",
            TextStyle::Subscript => "Subscript",
            TextStyle::Superscript => "Superscript",
            _ => return None,
        })
    }

    fn properties(&self, props: &mut BTreeMap<&'static str, String>) {
        let mut set = |k, v: &str| {
            props.insert(k, v.to_string());
        };
        match self {
            TextStyle::Italic => {
                set("fo:font-style", "italic");
                set("style:font-style-asian", "italic");
                set("style:font-style-complex", "italic");
            }
            TextStyle::Bold => {
                set("fo:font-weight", "bold");
                set("style:font-weight-asian", "bold");
                set("style:font-weight-complex", "bold");
            }
            TextStyle::Underline => {
                set("style:text-underline-style", "solid");
                set("style:text-underline-width", "auto");
                set("style:text-underline-color", "font-color");
            }
            TextStyle::Strikeout => set("style:text-line-through-style", "solid"),
            TextStyle::Subscript => set("style:text-position", "sub 58%"),
            TextStyle::Superscript => set("style:text-position", "super 58%"),
            TextStyle::SmallCaps => set("fo:font-variant", "small-caps"),
            TextStyle::Lang(l) => {
                let (lang, country) = if l.is_rtl() {
                    ("style:language-complex", "style:country-complex")
                } else {
                    ("fo:language", "fo:country")
                };
                set(lang, &l.language);
                if let Some(r) = &l.region {
                    set(country, r);
                }
            }
        }
    }
}

/// A paragraph property and its value.
pub type Props = Vec<(&'static str, String)>;

#[derive(Default)]
pub struct AutoStyles {
    text: Vec<BTreeSet<TextStyle>>,
    text_index: HashMap<BTreeSet<TextStyle>, usize>,
    paragraphs: Vec<(String, Props)>,
    paragraph_index: HashMap<(String, Props), usize>,
    lists: BTreeMap<(u8, u8), (usize, ListNumberStyle, ListNumberDelim)>,
    tables: Vec<Doc>,
}

impl AutoStyles {
    /// Style name for a combination of character formats.
    pub fn text(&mut self, set: &BTreeSet<TextStyle>) -> String {
        if set.len() == 1 {
            if let Some(name) = set.first().and_then(TextStyle::predefined) {
                return name.to_string();
            }
        }
        let n = match self.text_index.get(set) {
            Some(n) => *n,
            None => {
                self.text.push(set.clone());
                self.text_index.insert(set.clone(), self.text.len());
                self.text.len()
            }
        };
        format!("T{n}")
    }

    /// A new paragraph style, even if an equal one exists.
    pub fn new_paragraph(&mut self, parent: &str, props: Props) -> String {
        self.paragraphs.push((parent.to_string(), props));
        format!("P{}", self.paragraphs.len())
    }

    /// The paragraph style with these properties; the parent if there are none.
    pub fn paragraph(&mut self, parent: &str, props: Props) -> String {
        if props.is_empty() {
            return parent.to_string();
        }
        let key = (parent.to_string(), props);
        if let Some(n) = self.paragraph_index.get(&key) {
            return format!("P{n}");
        }
        self.paragraphs.push(key.clone());
        let n = self.paragraphs.len();
        self.paragraph_index.insert(key, n);
        format!("P{n}")
    }

    /// Style name of an ordered list; `1.` numbering is predefined.
    pub fn list(&mut self, style: ListNumberStyle, delim: ListNumberDelim) -> String {
        use {ListNumberDelim::*, ListNumberStyle::*};
        if matches!(style, DefaultStyle | Decimal) && matches!(delim, DefaultDelim | Period) {
            return "Numbering_20_1".into();
        }
        let next = self.lists.len() + 1;
        let n = self.lists.entry((style as u8, delim as u8)).or_insert((next, style, delim)).0;
        format!("Pandoc_5f_Numbering_5f_{n}")
    }

    /// Declares a table and its columns, given their relative widths.
    pub fn table(&mut self, name: &str, widths: &[f64]) {
        if self.tables.is_empty() {
            for cell in ["TableHeaderRowCell", "TableRowCell"] {
                self.tables.push(block(
                    "style:style",
                    &[("style:name", cell), ("style:family", "table-cell")],
                    empty("style:table-cell-properties", &[("fo:border", "none")]),
                ));
            }
        }
        let total: f64 = widths.iter().sum();
        let percent = format!("{}%", (total * 100.0).round_ties_even() as i64);
        let mut props = vec![("table:align", "center")];
        if total > 0.0 && total <= 1.0 {
            props.push(("style:rel-width", &percent));
        }
        self.tables.push(block(
            "style:style",
            &[("style:name", name), ("style:family", "table")],
            empty("style:table-properties", &props),
        ));
        for (i, w) in widths.iter().enumerate() {
            let column = format!("{name}.{}", column_name(i));
            let attrs = [("style:name", column.as_str()), ("style:family", "table-column")];
            self.tables.push(if *w > 0.0 {
                let width = format!("{}*", (w * 65535.0).floor() as i64);
                block(
                    "style:style",
                    &attrs,
                    empty("style:table-column-properties", &[("style:rel-column-width", &width)]),
                )
            } else {
                empty("style:style", &attrs)
            });
        }
    }

    pub fn declarations(&self) -> Doc {
        let text = self.text.iter().enumerate().map(|(i, set)| {
            let mut props = BTreeMap::new();
            set.iter().for_each(|s| s.properties(&mut props));
            let props: Vec<(&str, &str)> = props.iter().map(|(k, v)| (*k, v.as_str())).collect();
            inline(
                "style:style",
                &[("style:name", &format!("T{}", i + 1)), ("style:family", "text")],
                empty("style:text-properties", &props),
            )
        });
        let formulas = [
            (
                "fr2",
                &[
                    ("style:horizontal-pos", "center"),
                    ("style:horizontal-rel", "paragraph-content"),
                    ("style:wrap", "none"),
                ][..],
            ),
            ("fr1", &[]),
        ]
        .into_iter()
        .map(|(name, extra)| {
            let mut props = vec![("style:vertical-pos", "middle"), ("style:vertical-rel", "text")];
            props.extend(extra);
            inline(
                "style:style",
                &[("style:name", name), ("style:family", "graphic"), ("style:parent-style-name", "Formula")],
                empty("style:graphic-properties", &props),
            )
        });
        let paragraphs = self.paragraphs.iter().enumerate().map(|(i, (parent, props))| {
            let props: Vec<(&str, &str)> = props.iter().map(|(k, v)| (*k, v.as_str())).collect();
            block(
                "style:style",
                &[
                    ("style:name", &format!("P{}", i + 1)),
                    ("style:family", "paragraph"),
                    ("style:parent-style-name", parent),
                ],
                empty("style:paragraph-properties", &props),
            )
        });
        let lists = self.lists.values().map(|&(n, style, delim)| list_style(n, style, delim));
        vcat(text.chain(formulas).chain(paragraphs).chain(self.tables.iter().cloned()).chain(lists))
    }
}

/// `A` to `Z`, then `AA`, `AB`, ...
pub fn column_name(mut i: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (i % 26) as u8);
        i /= 26;
        if i == 0 {
            break;
        }
        i -= 1;
    }
    s.reverse();
    s.into_iter().map(char::from).collect()
}

fn list_style(n: usize, style: ListNumberStyle, delim: ListNumberDelim) -> Doc {
    let format = match style {
        ListNumberStyle::DefaultStyle | ListNumberStyle::Example | ListNumberStyle::Decimal => "1",
        ListNumberStyle::LowerRoman => "i",
        ListNumberStyle::UpperRoman => "I",
        ListNumberStyle::LowerAlpha => "a",
        ListNumberStyle::UpperAlpha => "A",
    };
    let levels = (1..=10).map(|level| {
        let level_name = level.to_string();
        let mut attrs = vec![
            ("text:level", level_name.as_str()),
            ("text:style-name", "Numbering_20_Symbols"),
            ("style:num-format", format),
        ];
        match delim {
            ListNumberDelim::DefaultDelim | ListNumberDelim::Period => attrs.push(("style:num-suffix", ".")),
            ListNumberDelim::OneParen => attrs.push(("style:num-suffix", ")")),
            ListNumberDelim::TwoParens => attrs.extend([("style:num-prefix", "("), ("style:num-suffix", ")")]),
        }
        let before = (level - 1) * 1972;
        block(
            "text:list-level-style-number",
            &attrs,
            empty(
                "style:list-level-properties",
                &[
                    ("text:space-before", &format!("{}.{:04}in", before / 10000, before % 10000)),
                    ("text:min-label-width", "0.1965in"),
                    ("text:min-label-distance", "0.1in"),
                ],
            ),
        )
    });
    block("text:list-style", &[("style:name", &format!("Pandoc_5f_Numbering_5f_{n}"))], vcat(levels))
}

/// Text with the runs of spaces and tabs that XML would collapse made explicit.
pub fn spaced_text(s: &str) -> Doc {
    fn spaces(out: &mut Vec<String>, rest: &str) -> usize {
        let n = rest.bytes().take_while(|b| *b == b' ').count();
        if n > 0 {
            out.push(format!("<text:s text:c=\"{n}\" />"));
        }
        n
    }
    let mut out = Vec::new();
    let mut i = spaces(&mut out, s);
    let mut start = i;
    while let Some(p) = s[i..].find([' ', '\t']) {
        let at = i + p;
        let tab = s.as_bytes()[at] == b'\t';
        let end = if tab { at } else { at + 1 };
        out.push(super::xml::escape(&s[start..end]));
        i = at + 1;
        if tab {
            out.push("<text:tab />".into());
        }
        // A tab at the very beginning does not start a run.
        if !(tab && at == 0) {
            i += spaces(&mut out, &s[i..]);
        }
        start = i;
    }
    out.push(super::xml::escape(&s[start..]));
    hcat(out.iter().map(|t| literal(t)))
}
