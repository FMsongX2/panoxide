//! Paragraph content.

use super::styles::{Position, TextProps};
use super::{is, Reader, DRAW, TEXT, XLINK};
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, text};
use panoxide_core::util::stringify;
use panoxide_core::xml::{Element, Node};
use panoxide_core::{Error, Result};

/// Most spaces a single `text:s` may stand for.
const MAX_SPACES: usize = 1_000_000;

/// Fields shown as the text they contain, in addition to all `sender-*` ones.
const FIELDS: &[&str] = &[
    "author-initials",
    "author-name",
    "bookmark-ref",
    "chapter",
    "character-count",
    "creation-date",
    "creation-time",
    "creator",
    "database-display",
    "database-name",
    "database-row-number",
    "date",
    "description",
    "editing-cycles",
    "editing-duration",
    "expression",
    "file-name",
    "image-count",
    "initial-creator",
    "keywords",
    "modification-date",
    "modification-time",
    "note-ref",
    "object-count",
    "page-continuation",
    "page-count",
    "page-number",
    "page-variable-get",
    "paragraph-count",
    "placeholder",
    "print-date",
    "print-time",
    "printed-by",
    "reference-ref",
    "sequence",
    "sequence-ref",
    "sheet-name",
    "subject",
    "table-count",
    "template-name",
    "text-input",
    "time",
    "title",
    "user-defined",
    "user-field-get",
    "user-field-input",
    "variable-get",
    "variable-input",
    "variable-set",
    "word-count",
];

/// Elements that may occur directly inside a link.
const LINK_CONTENT: &[&str] = &[
    "span",
    "note",
    "bibliography-mark",
    "bookmark",
    "bookmark-start",
    "reference-mark-start",
    "bookmark-ref",
    "reference-ref",
];

impl Reader<'_> {
    /// Reads the content of a paragraph or span; directly inside a link only
    /// some elements count.
    pub fn inlines(&mut self, parent: &Element, in_link: bool) -> Result<Vec<Inline>> {
        self.nested(|r| {
            let mut out = Vec::new();
            for node in &parent.nodes {
                match node {
                    Node::Text(t) => append_inlines(&mut out, text(t)),
                    Node::Elem(e) if is(e, DRAW, "frame") && !in_link => {
                        let new = r.frame(e)?;
                        append_inlines(&mut out, new);
                    }
                    Node::Elem(e) if e.ns.as_deref() == Some(TEXT) => {
                        if !in_link || LINK_CONTENT.contains(&e.name.as_str()) {
                            r.text_element(e, &mut out)?;
                        }
                    }
                    Node::Elem(_) => {}
                }
            }
            Ok(out)
        })
    }

    fn text_element(&mut self, e: &Element, out: &mut Vec<Inline>) -> Result<()> {
        match e.name.as_str() {
            "span" => {
                let new = self.styled(e)?;
                append_inlines(out, new);
            }
            "meta" | "meta-field" => {
                let new = self.inlines(e, false)?;
                append_inlines(out, new);
            }
            "ruby" => {
                for base in e.elements().filter(|c| is(c, TEXT, "ruby-base")) {
                    let new = self.inlines(base, false)?;
                    append_inlines(out, new);
                }
            }
            "s" => {
                let n = e.attr_ns(TEXT, "c").and_then(|c| c.trim().parse::<i64>().ok()).unwrap_or(1);
                let n = usize::try_from(n).unwrap_or(0);
                if n > MAX_SPACES {
                    return Err(Error::not_implemented("ODT runs of this many spaces"));
                }
                append_inlines(out, vec![Inline::Space; n]);
            }
            "tab" => push_inline(out, Inline::Space),
            "line-break" => push_inline(out, Inline::LineBreak),
            "a" => {
                let href = e.attr_ns(XLINK, "href").unwrap_or("");
                let title = e.attr_ns(super::OFFICE, "title").unwrap_or("");
                let target = Target(relative_to_document(href).into(), title.into());
                let content = self.inlines(e, true)?;
                push_inline(out, Inline::Link(Attr::empty(), content, target));
            }
            "note" => {
                let mut blocks = Vec::new();
                for body in e.elements().filter(|c| is(c, TEXT, "note-body")) {
                    blocks.append(&mut self.blocks(body)?);
                }
                push_inline(out, Inline::Note(blocks));
            }
            "bookmark" | "bookmark-start" => {
                if let Some(name) = e.attr_ns(TEXT, "name") {
                    let id = self.anchor(name, "anchor");
                    push_inline(out, anchor_span(id));
                }
            }
            "reference-mark-start" => {
                if let Some(name) = e.attr_ns(TEXT, "name") {
                    let id = self.anchor(name, name);
                    push_inline(out, anchor_span(id));
                }
            }
            "bookmark-ref" | "reference-ref" if e.attr_ns(TEXT, "ref-name").is_some() => {
                let id = self.anchor(e.attr_ns(TEXT, "ref-name").unwrap_or(""), "anchor");
                let target = Target(format!("#{id}"), "".into());
                push_inline(out, Inline::Link(Attr::empty(), text(&e.own_text()), target));
            }
            "bibliography-mark" => {
                let citation = Citation {
                    id: e.attr_ns(TEXT, "identifier").unwrap_or("").into(),
                    prefix: Vec::new(),
                    suffix: Vec::new(),
                    mode: CitationMode::NormalCitation,
                    note_num: 0,
                    hash: 0,
                };
                push_inline(out, Inline::Cite(vec![citation], text(&e.own_text())));
            }
            name if FIELDS.contains(&name) || name.starts_with("sender-") => {
                append_inlines(out, text(&e.own_text()));
            }
            _ => {}
        }
        Ok(())
    }

    /// Reads a paragraph or span and applies the text properties of its style
    /// where they differ from those in effect.
    pub fn styled(&mut self, e: &Element) -> Result<Vec<Inline>> {
        let name = e.attr_ns(TEXT, "style-name");
        let style = name.and_then(|n| self.styles.get(n));
        if style.is_some() && matches!(name, Some("Source_20_Text" | "Source_Text")) {
            return Ok(vec![Inline::Code(Attr::empty(), stringify(&self.inlines(e, false)?))]);
        }
        let old = self.props;
        let new = style.and_then(|s| s.text).unwrap_or(old);
        self.props = new;
        let content = self.inlines(e, false);
        self.props = old;
        Ok(wrap_changes(old, new, content?))
    }

    /// The identifier standing for a bookmark or reference mark; a new one is
    /// derived from `base`.
    fn anchor(&mut self, name: &str, base: &str) -> String {
        if let Some(id) = self.anchors.get(name) {
            return id.clone();
        }
        let id = self.ids.unique(base);
        self.anchors.insert(name.to_string(), id.clone());
        id
    }
}

fn anchor_span(id: String) -> Inline {
    Inline::Span(Attr(id, Vec::new(), Vec::new()), Vec::new())
}

/// Links are relative to the document's own archive, so that `../x` is `x`
/// next to the document.
pub fn relative_to_document(href: &str) -> &str {
    href.strip_prefix("../").unwrap_or(href)
}

/// Marks up text whose properties change from `old` to `new`. As in pandoc,
/// switching a property off marks the text just like switching it on.
fn wrap_changes(old: TextProps, new: TextProps, mut content: Vec<Inline>) -> Vec<Inline> {
    if old.strike != new.strike {
        content = vec![Inline::Strikeout(content)];
    }
    if old.bold != new.bold {
        content = vec![Inline::Strong(content)];
    }
    if old.italic != new.italic || old.underline != new.underline {
        content = vec![Inline::Emph(content)];
    }
    if old.position != new.position {
        match new.position {
            Position::Super => content = vec![Inline::Superscript(content)],
            Position::Sub => content = vec![Inline::Subscript(content)],
            Position::Normal => {}
        }
    }
    content
}
