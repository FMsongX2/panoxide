//! Replaces placeholders once all targets and footnotes are known.

use super::Reader;
use panoxide_core::ast::*;
use panoxide_core::builder::push_inline;

/// Format of the raw inlines that stand for footnote references.
const NOTE: &str = "\0note";

/// Stands for the footnote `label`, or for the text `shown` if there is none.
pub(super) fn note_placeholder(label: &str, shown: &str) -> Inline {
    Inline::RawInline(NOTE.into(), format!("{label}\0{shown}"))
}

impl Reader<'_> {
    pub(super) fn resolve(&mut self, blocks: &mut [Block]) {
        let mut meta = std::mem::take(&mut self.meta);
        meta.values_mut().for_each(|m| self.resolve_meta(m));
        self.meta = meta;
        self.resolve_blocks(blocks, false);
    }

    fn resolve_meta(&mut self, m: &mut MetaValue) {
        match m {
            MetaValue::MetaInlines(i) => self.resolve_inlines(i, false),
            MetaValue::MetaBlocks(b) => self.resolve_blocks(b, false),
            MetaValue::MetaList(l) => l.iter_mut().for_each(|m| self.resolve_meta(m)),
            _ => {}
        }
    }

    fn resolve_blocks(&mut self, blocks: &mut [Block], in_note: bool) {
        for b in blocks {
            match b {
                Block::Plain(i) | Block::Para(i) | Block::Header(_, _, i) => {
                    self.resolve_inlines(i, in_note)
                }
                Block::LineBlock(lines) => lines
                    .iter_mut()
                    .for_each(|l| self.resolve_inlines(l, in_note)),
                Block::BlockQuote(x) | Block::Div(_, x) => self.resolve_blocks(x, in_note),
                Block::Figure(_, caption, x) => {
                    self.resolve_blocks(&mut caption.1, in_note);
                    self.resolve_blocks(x, in_note);
                }
                Block::OrderedList(_, items) | Block::BulletList(items) => {
                    items
                        .iter_mut()
                        .for_each(|i| self.resolve_blocks(i, in_note));
                }
                Block::DefinitionList(items) => {
                    for (term, defs) in items {
                        self.resolve_inlines(term, in_note);
                        defs.iter_mut()
                            .for_each(|d| self.resolve_blocks(d, in_note));
                    }
                }
                Block::Table(_, caption, _, head, bodies, foot) => {
                    self.resolve_blocks(&mut caption.1, in_note);
                    let body_rows = bodies.iter_mut().flat_map(|b| &mut b.3);
                    for row in head.1.iter_mut().chain(body_rows).chain(&mut foot.1) {
                        row.1
                            .iter_mut()
                            .for_each(|c| self.resolve_blocks(&mut c.4, in_note));
                    }
                }
                Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
            }
        }
    }

    fn resolve_inlines(&mut self, inlines: &mut Vec<Inline>, in_note: bool) {
        for i in inlines.iter_mut() {
            match i {
                Inline::Span(attr, content) => {
                    self.resolve_inlines(content, in_note);
                    let target = match attr.2.as_slice() {
                        [(k, target)] if k == "target" && attr.1 == ["spurious-link"] => target,
                        _ => continue,
                    };
                    if let (Some(id), [Inline::Emph(text)]) =
                        (self.anchors.get(target), content.as_mut_slice())
                    {
                        let target = Target(format!("#{id}"), String::new());
                        *i = Inline::Link(Attr::empty(), std::mem::take(text), target);
                    }
                }
                Inline::Emph(x)
                | Inline::Underline(x)
                | Inline::Strong(x)
                | Inline::Strikeout(x)
                | Inline::Superscript(x)
                | Inline::Subscript(x)
                | Inline::SmallCaps(x)
                | Inline::Quoted(_, x)
                | Inline::Link(_, x, _)
                | Inline::Image(_, x, _) => self.resolve_inlines(x, in_note),
                Inline::Cite(citations, _) => {
                    for c in citations {
                        self.resolve_inlines(&mut c.prefix, in_note);
                        self.resolve_inlines(&mut c.suffix, in_note);
                    }
                }
                Inline::Note(blocks) => self.resolve_blocks(blocks, true),
                _ => {}
            }
        }
        if !inlines
            .iter()
            .any(|i| matches!(i, Inline::RawInline(f, _) if f == NOTE))
        {
            return;
        }
        for i in std::mem::take(inlines) {
            let i = match i {
                Inline::RawInline(f, text) if f == NOTE => {
                    let (label, shown) = text.split_once('\0').unwrap_or_default();
                    match self.notes.get(label).filter(|_| !in_note).cloned() {
                        Some(mut content) => {
                            self.resolve_blocks(&mut content, true);
                            Inline::Note(content)
                        }
                        None => Inline::Str(shown.into()),
                    }
                }
                i => i,
            };
            push_inline(inlines, i);
        }
    }
}
