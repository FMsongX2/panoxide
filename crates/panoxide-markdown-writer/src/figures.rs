//! Figures.

use crate::writer::{Variant, Writer};
use panoxide_core::ast::{Attr, Block, Caption, Inline};
use panoxide_core::ext::*;
use panoxide_core::util::{blocks_to_inlines, stringify};
use panoxide_core::Result;
use panoxide_layout::{blankline, Doc};

impl Writer<'_> {
    pub fn figure(&mut self, attr: &Attr, caption: &Caption, bs: &[Block]) -> Result<Doc> {
        if let Some(d) = self.implicit_figure(attr, caption, bs)? {
            return Ok(d + blankline());
        }
        if self.plain() {
            return Ok(self.blocks(bs)? + blankline());
        }
        if self.raw_html() {
            return self.html_block(vec![Block::Figure(attr.clone(), caption.clone(), bs.to_vec())]);
        }
        let mut contents = bs.to_vec();
        if !caption.1.is_empty() {
            contents.push(Block::Div(Attr(String::new(), vec!["caption".into()], Vec::new()), caption.1.clone()));
        }
        let mut attr = attr.clone();
        attr.1.insert(0, "figure".into());
        self.div(&attr, &contents)
    }

    /// An image alone in a paragraph, which readers turn into a figure again.
    fn implicit_figure(&mut self, attr: &Attr, caption: &Caption, bs: &[Block]) -> Result<Option<Doc>> {
        let [Block::Plain(v)] = bs else { return Ok(None) };
        let [Inline::Image(image_attr, alt, target)] = v.as_slice() else { return Ok(None) };
        let Attr(id, classes, kvs) = attr;
        let expressible = classes.is_empty()
            && kvs.is_empty()
            && (id.is_empty() || image_attr.0.is_empty())
            && (self.has(LINK_ATTRIBUTES) || (id.is_empty() && image_attr.is_empty()));
        if self.variant == Variant::Markua || !self.has(IMPLICIT_FIGURES) || !expressible {
            return Ok(None);
        }
        let caption = blocks_to_inlines(&caption.1, &[Inline::LineBreak]);
        let mut image_attr = image_attr.clone();
        if !id.is_empty() {
            image_attr.0 = id.clone();
        }
        let alt = stringify(alt);
        if !alt.is_empty() && alt != stringify(&caption) {
            image_attr.2.insert(0, ("alt".into(), alt));
        }
        self.image(&image_attr, &caption, target).map(Some)
    }
}
