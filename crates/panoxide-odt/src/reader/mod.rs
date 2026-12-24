//! ODT and FODT reader.

mod blocks;
mod frames;
mod inlines;
mod styles;

use panoxide_core::archive::Archive;
use panoxide_core::ast::*;
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::xml::{self, Element};
use panoxide_core::{Env, Error, Input, ReaderOptions, Result};
use std::collections::HashMap;
use std::rc::Rc;
use styles::{ListStyle, Styles, TextProps};

const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const STYLE: &str = "urn:oasis:names:tc:opendocument:xmlns:style:1.0";
const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const TABLE: &str = "urn:oasis:names:tc:opendocument:xmlns:table:1.0";
const DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
const FO: &str = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0";
const SVG: &str = "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const MATHML: &str = "http://www.w3.org/1998/Math/MathML";

/// Nesting depth of elements beyond which a document is refused.
const MAX_DEPTH: usize = 2000;

pub fn read_odt(input: &Input, _opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let archive =
        Archive::open(input.bytes()).map_err(|e| Error::Parse(format!("Could not unzip ODT: {e}")))?;
    let part = |name: &str| -> Result<Element> {
        let src = archive.text(name).ok_or_else(|| Error::Parse(format!("Could not find {name}")))?;
        xml::parse_document(&src, &keep_tabs(), name)
    };
    let content = part("content.xml")?;
    // Styles of styles.xml replace those of the same name in content.xml.
    let styles = Styles::read(&[&content, &part("styles.xml")?])?;
    Reader::new(styles, Some(&archive), env).document(&content)
}

pub fn read_fodt(input: &Input, _opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let root = xml::parse_document(&input.text(), &keep_tabs(), "")?;
    if !is(&root, OFFICE, "document") {
        let message = "Expected office:document at the root of the flat OpenDocument file";
        return Err(Error::Parse(message.into()));
    }
    Reader::new(Styles::read(&[&root])?, None, env).document(&root)
}

fn keep_tabs() -> ReaderOptions {
    ReaderOptions { preserve_tabs: true, ..Default::default() }
}

/// Whether an element has the given namespace and local name.
fn is(e: &Element, ns: &str, name: &str) -> bool {
    e.name == name && e.ns.as_deref() == Some(ns)
}

struct Reader<'a> {
    styles: Styles,
    archive: Option<&'a Archive<'a>>,
    env: &'a mut Env,
    /// Text properties in effect.
    props: TextProps,
    list_level: usize,
    list_style: Option<Rc<ListStyle>>,
    /// Number following the last item seen at each list level.
    list_counts: HashMap<usize, i64>,
    ids: UsedIdentifiers,
    /// Identifiers of bookmarks and reference marks by name; headings are
    /// listed under their own identifiers.
    anchors: HashMap<String, String>,
    images: usize,
    depth: usize,
}

impl<'a> Reader<'a> {
    fn new(
        styles: Styles,
        archive: Option<&'a Archive<'a>>,
        env: &'a mut Env,
    ) -> Self {
        Reader {
            styles,
            archive,
            env,
            props: TextProps::default(),
            list_level: 0,
            list_style: None,
            list_counts: HashMap::new(),
            ids: UsedIdentifiers::new(),
            anchors: HashMap::new(),
            images: 0,
            depth: 0,
        }
    }

    fn document(&mut self, root: &Element) -> Result<Pandoc> {
        let body = root.elements().find(|e| is(e, OFFICE, "body"));
        let text = body.and_then(|b| b.elements().find(|e| is(e, OFFICE, "text")));
        let text = text.ok_or_else(|| Error::Parse("Could not convert opendocument".into()))?;
        Ok(Pandoc::new(Meta::new(), self.blocks(text)?))
    }

    /// Runs `f` one level deeper.
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth >= MAX_DEPTH {
            return Err(Error::not_implemented("ODT elements nested this deeply"));
        }
        self.depth += 1;
        let out = f(self);
        self.depth -= 1;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(styles: &str, body: &str) -> Vec<Block> {
        let src = format!(
            "<o:document xmlns:o='{OFFICE}' xmlns:s='{STYLE}' xmlns:t='{TEXT}' xmlns:b='{TABLE}' xmlns:f='{FO}'>\
             <o:styles>{styles}</o:styles><o:body><o:text>{body}</o:text></o:body></o:document>"
        );
        let input = Input::Text(src);
        read_fodt(&input, &ReaderOptions::default(), &mut Env::default()).unwrap().blocks
    }

    fn string(s: &str) -> Inline {
        Inline::Str(s.into())
    }

    #[test]
    fn styles_mark_changes_of_properties() {
        let styles = "<s:style s:name='B'><s:text-properties f:font-weight='bold'/></s:style>\
                      <s:style s:name='I'><s:text-properties f:font-style='italic'/></s:style>";
        let blocks = read(styles, "<t:p><t:span t:style-name='B'>a<t:span t:style-name='I'>b</t:span></t:span></t:p>");
        let inner = Inline::Emph(vec![Inline::Strong(vec![string("b")])]);
        assert_eq!(blocks, [Block::Para(vec![Inline::Strong(vec![string("a"), inner])])]);
    }

    #[test]
    fn left_margins_mark_quotations() {
        let style = |n: &str, margin: &str| {
            format!("<s:style s:name='{n}'><s:paragraph-properties f:margin-left='{margin}'/></s:style>")
        };
        let blocks = read(
            &(style("Q", "0.5in") + &style("N", "5mm")),
            "<t:p t:style-name='Q'>a</t:p><t:p t:style-name='Q'>b</t:p><t:p t:style-name='N'>c</t:p>",
        );
        let para = |s: &str| Block::Para(vec![string(s)]);
        assert_eq!(blocks, [Block::BlockQuote(vec![para("a"), para("b")]), para("c")]);
    }

    #[test]
    fn lists_continue_the_numbering() {
        let item = "<t:list-item><t:p>x</t:p></t:list-item>";
        let blocks = read(
            "<t:list-style s:name='L'><t:list-level-style-number t:level='1' s:num-format='i' s:num-suffix=')'/></t:list-style>",
            &format!(
                "<t:list t:style-name='L'>{item}{item}</t:list><t:p/>\
                 <t:list t:style-name='L' t:continue-numbering='true'>{item}</t:list>"
            ),
        );
        let starts: Vec<_> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::OrderedList(ListAttributes(n, style, delim), _) => Some((*n, *style, *delim)),
                _ => None,
            })
            .collect();
        let look = |n| (n, ListNumberStyle::LowerRoman, ListNumberDelim::OneParen);
        assert_eq!(starts, [look(1), look(3)]);
    }

    #[test]
    fn repeated_rows_are_limited() {
        let row = "<b:table-row b:number-rows-repeated='1048576'><b:table-cell b:number-columns-repeated='4'/></b:table-row>";
        let blocks = read("", &format!("<b:table>{row}</b:table>"));
        let [Block::Table(_, _, specs, _, bodies, _)] = &blocks[..] else { panic!("{blocks:?}") };
        assert_eq!((specs.len(), bodies[0].3.len()), (4, 2500));
    }
}
