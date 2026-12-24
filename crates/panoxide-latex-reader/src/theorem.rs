//! Theorem environments and proofs.

use crate::inline::{str, Inlines};
use crate::parser::{P, R};
use crate::token::{untokenize, Tok};
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline};
use panoxide_core::walk::{walk_block, Visitor};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Style {
    Plain,
    Definition,
    Remark,
}

#[derive(Clone, Debug)]
pub(crate) struct Theorem {
    /// Read each time, as pandoc does: macros in it may be defined later.
    title: Vec<Tok>,
    style: Style,
    /// Theorem whose counter this one shares.
    series: Option<String>,
    number: i64,
    /// Chapter for which the counter was last used.
    chapter: i64,
}

impl P<'_> {
    pub fn new_theorem(&mut self) -> R<()> {
        if self.eat_sym('*')? {
            self.skip_ws()?;
        }
        let name = self.braced_text()?;
        let series = self.bracketed()?.map(|t| untokenize(&t));
        self.skip_ws()?;
        let title = self.unexpanded(|p| p.captured_arg())?;
        self.bracketed()?;
        let style = self.theorem_style;
        self.theorems.insert(name, Theorem { title, style, series, number: 0, chapter: 0 });
        Ok(())
    }

    /// Next number in the theorem's series, with the chapter if there are any.
    fn theorem_number(&mut self, name: &str) -> String {
        let chapter = if self.st.has_chapters { self.st.header_nums[0] } else { 0 };
        let series = self.theorems[name].series.clone();
        if series.as_ref().is_some_and(|s| !self.theorems.contains_key(s)) {
            // An unknown counter stays at its first value.
            return if self.st.has_chapters { format!("{chapter}.1") } else { "1".into() };
        }
        let t = self.theorems.get_mut(series.as_deref().unwrap_or(name)).unwrap();
        if t.chapter != chapter {
            t.chapter = chapter;
            t.number = 0;
        }
        t.number += 1;
        if self.st.has_chapters {
            format!("{chapter}.{}", t.number)
        } else {
            t.number.to_string()
        }
    }

    pub fn theorem(&mut self, name: &str, out: &mut Vec<Block>) -> R<()> {
        let note = self.inline_opt()?;
        let number = self.theorem_number(name);
        let theorem = self.theorems[name].clone();
        let mut body = self.environment_blocks(name)?;
        let label = take_label(&mut body);
        if let Some(l) = &label {
            self.set_label(l, vec![str(number.clone())]);
        }
        let mut title = self.inlines_of(theorem.title.clone())?;
        push_inline(&mut title, Inline::Space);
        push_inline(&mut title, str(number));
        let mut head = vec![if theorem.style == Style::Remark { Inline::Emph(title) } else { Inline::Strong(title) }];
        if let Some(n) = note {
            push_inline(&mut head, Inline::Space);
            push_inline(&mut head, str("("));
            append_inlines(&mut head, n);
            push_inline(&mut head, str(")"));
        }
        push_inline(&mut head, str("."));
        push_inline(&mut head, Inline::Space);
        if theorem.style == Style::Plain {
            body.iter_mut().for_each(emphasize);
        }
        prefix(&mut body, head);
        let attr = Attr(label.unwrap_or_default(), vec![name.to_string()], vec![]);
        out.push(Block::Div(attr, body));
        Ok(())
    }

    pub fn proof(&mut self, out: &mut Vec<Block>) -> R<()> {
        let title = self.inline_opt()?.unwrap_or_else(|| {
            let t = self.translate(panoxide_core::translations::Term::Proof);
            vec![str(t)]
        });
        let mut body = self.environment_blocks("proof")?;
        let mut title = title;
        push_inline(&mut title, str("."));
        let mut head = vec![Inline::Emph(title)];
        match body.first_mut() {
            Some(Block::Para(v)) => {
                head.push(Inline::Space);
                head.append(v);
                *v = head;
            }
            _ => body.insert(0, Block::Para(head)),
        }
        let qed = str("\u{a0}\u{25fb}");
        match body.last_mut() {
            Some(Block::Para(v)) => v.push(qed),
            _ => body.push(Block::Para(vec![qed])),
        }
        out.push(Block::Div(Attr(String::new(), vec!["proof".into()], vec![]), body));
        Ok(())
    }
}

/// Puts the heading at the beginning of the first paragraph.
fn prefix(body: &mut Vec<Block>, mut head: Inlines) {
    match body.first_mut() {
        Some(Block::Para(v)) => {
            // The heading ends with a space of its own.
            head.push(Inline::Space);
            head.append(v);
            *v = head;
        }
        _ => body.insert(0, Block::Para(head)),
    }
}

/// Removes the first label that stands directly in a paragraph.
fn take_label(body: &mut [Block]) -> Option<String> {
    let is_label = |i: &Inline| matches!(i, Inline::Span(a, c) if c.is_empty() && a.2.iter().any(|kv| kv.0 == "label"));
    for b in body {
        let Block::Para(v) = b else { continue };
        let Some(at) = v.iter().position(is_label) else { continue };
        let Inline::Span(Attr(id, ..), _) = v.remove(at) else { continue };
        // The blank after it goes too.
        if matches!(v.get(at), Some(Inline::Space | Inline::SoftBreak)) {
            v.remove(at);
        }
        return Some(id);
    }
    None
}

struct Emphasize;

impl Visitor for Emphasize {
    fn block(&mut self, b: &mut Block) {
        match b {
            Block::Para(v) | Block::Plain(v) if matches!(v.as_slice(), [Inline::Image(..)]) => {}
            Block::Para(v) | Block::Plain(v) => *v = vec![Inline::Emph(std::mem::take(v))],
            _ => {}
        }
    }
}

fn emphasize(b: &mut Block) {
    walk_block(&mut Emphasize, b);
}
