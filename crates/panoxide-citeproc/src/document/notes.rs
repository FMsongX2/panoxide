//! Footnotes made from citations, and the placement of notes and superscripts
//! relative to the punctuation around them.

use panoxide_bib::case::TextCase;
use panoxide_bib::inlines::remove_empty_strs;
use panoxide_bib::output::CiteprocOutput;
use panoxide_bib::unicode::is_punctuation;
use panoxide_core::ast::*;
use panoxide_core::walk::{walk_block, walk_inline, Visitor};
use std::collections::VecDeque;

type Inlines = Vec<Inline>;

/// Options that depend on the style and locale.
pub struct NotePlacement {
    /// Move notes after following punctuation.
    pub after_punctuation: bool,
    /// Put the moved punctuation inside of a quotation before it.
    pub punctuation_in_quote: bool,
}

fn is_note_span(i: &Inline) -> bool {
    matches!(i, Inline::Span(a, _) if a.1.len() == 1 && a.1[0] == "csl-note")
}

fn note_content(i: Inline) -> Inlines {
    match i {
        Inline::Span(_, x) => x,
        i => vec![i],
    }
}

/// Citations inside of footnotes are not put in footnotes of their own.
pub struct InNotes;

impl Visitor for InNotes {
    fn inline(&mut self, i: &mut Inline) {
        if let Inline::Note(bs) = i {
            unwrap_leading_cite(bs);
            Unwrap.blocks(bs);
        }
    }
}

/// A citation at the start of a footnote is the footnote.
fn unwrap_leading_cite(bs: &mut [Block]) {
    let Some(Block::Para(ils) | Block::Plain(ils)) = bs.first_mut() else { return };
    let Some(Inline::Cite(cs, content)) = ils.first_mut() else { return };
    if cs.first().is_some_and(|c| c.mode == CitationMode::AuthorInText) {
        return;
    }
    let [span] = &mut content[..] else { return };
    if !is_note_span(span) {
        return;
    }
    let Inline::Span(attr, x) = span else { return };
    *attr = Attr::empty();
    if x.to_text().ends_with('.') {
        if let Some(Inline::Str(t)) = ils.get_mut(1) {
            if t == "." {
                ils.remove(1);
            }
        }
    }
}

struct Unwrap;

impl Visitor for Unwrap {
    fn inlines(&mut self, v: &mut Vec<Inline>) {
        let n = v.len();
        for (k, i) in v.iter_mut().enumerate() {
            walk_inline(self, i);
            let Inline::Cite(cs, content) = i else { continue };
            if !content.last().is_some_and(is_note_span) {
                continue;
            }
            let mut x = content.pop().map(note_content).unwrap_or_default();
            let author_in_text = cs.first().is_some_and(|c| c.mode == CitationMode::AuthorInText);
            if author_in_text && x.is_empty() {
                content.push(Inline::Span(Attr::empty(), x));
                continue;
            }
            if !author_in_text {
                drop_final_period(&mut x);
                x.insert(0, Inline::Str("(".into()));
                x.push(Inline::Str(")".into()));
            } else {
                if k + 1 < n {
                    drop_final_period(&mut x);
                }
                if !content.is_empty() {
                    content.extend([Inline::Str(",".into()), Inline::Space]);
                }
            }
            content.extend(x);
        }
    }
}

fn is_closing_quote(c: char) -> bool {
    matches!(c, '\u{2019}' | '\u{201d}' | '\u{bb}')
}

/// Removes a period at the end, also inside of some formatting and quotation marks.
fn drop_final_period(x: &mut Inlines) {
    match x.last_mut() {
        Some(Inline::Str(t)) if t.ends_with(is_closing_quote) => {
            let quote = t.pop().unwrap_or_default().to_string();
            if t.is_empty() {
                x.pop();
            } else {
                drop_final_period(x);
            }
            x.push(Inline::Str(quote));
        }
        Some(Inline::Str(t)) if t.ends_with('.') => {
            t.pop();
        }
        Some(Inline::Span(a, y)) if a.1.iter().any(|c| c == "csl-quoted") => {
            let quote = y.pop();
            drop_final_period(y);
            y.extend(quote);
        }
        Some(Inline::Emph(y) | Inline::Strong(y) | Inline::SmallCaps(y) | Inline::Span(_, y)) => drop_final_period(y),
        _ => {}
    }
}

/// Turns the citations of note styles into footnotes.
pub struct MakeNotes;

impl Visitor for MakeNotes {
    fn inline(&mut self, i: &mut Inline) {
        let Inline::Cite(_, content) = i else { return };
        if let Some(last) = content.last_mut().filter(|l| is_note_span(l)) {
            let x = note_content(std::mem::replace(last, Inline::Space));
            *last = Inline::Note(vec![Block::Para(x.text_case(None, TextCase::CapitalizeFirst))]);
        }
    }
}

fn is_note_or_superscript(i: &Inline) -> bool {
    matches!(i, Inline::Note(_) | Inline::Superscript(_))
}

fn ends_phrase(c: char) -> bool {
    matches!(c, '.' | ',' | ';' | ':' | '!' | '?')
}

/// Also with a bracket or quotation mark after the punctuation.
fn has_final_punctuation(s: &str) -> bool {
    s.ends_with(ends_phrase) || s.strip_suffix(is_movable).is_some_and(|s| s.ends_with(ends_phrase))
}

/// Punctuation that a note is moved after.
fn is_movable(c: char) -> bool {
    is_punctuation(c) && !matches!(c, '\u{2013}' | '\u{2014}')
}

impl NotePlacement {
    fn move_into_quotes(&self, ils: Inlines) -> Inlines {
        if self.punctuation_in_quote {
            ils.move_punctuation_inside_quotes()
        } else {
            ils
        }
    }

    fn place(&self, ils: Inlines) -> Inlines {
        let mut out = Inlines::with_capacity(ils.len());
        let mut rest = VecDeque::from(ils);
        let mut cleaned = false;
        // Where punctuation moves, empty strings go away in all of the text after it.
        let mut take = |rest: &mut VecDeque<Inline>, starts: fn(char) -> bool| {
            let punct = take_punctuation(rest, starts);
            if !punct.is_empty() && !std::mem::replace(&mut cleaned, true) {
                let mut tail = Inlines::from(std::mem::take(rest));
                remove_empty_strs(&mut tail);
                *rest = tail.into();
            }
            punct
        };
        while let Some(x) = rest.pop_front() {
            let is_attached = matches!(rest.front(), Some(Inline::Space | Inline::SoftBreak))
                && matches!(rest.get(1), Some(Inline::Cite(_, c)) if matches!(&c[..], [n] if is_note_or_superscript(n)));
            if is_attached {
                rest.pop_front();
                let cite = rest.pop_front();
                let punct = if self.after_punctuation { take(&mut rest, |_| true) } else { String::new() };
                if punct.is_empty() {
                    out.push(x);
                    out.extend(cite);
                } else {
                    let moved = [x, Inline::Str(punct)].into_iter().chain(cite).collect();
                    out.append(&mut self.move_into_quotes(moved));
                }
                continue;
            }
            match x {
                Inline::Cite(cs, mut content)
                    if self.after_punctuation && content.last().is_some_and(is_note_or_superscript) =>
                {
                    let punct = take(&mut rest, ends_phrase);
                    let ends = has_final_punctuation(&content[..content.len() - 1].to_vec().to_text());
                    // Punctuation is not doubled.
                    if punct.is_empty() || ends {
                        out.push(Inline::Cite(cs, content));
                    } else {
                        content.insert(content.len() - 1, Inline::Str(punct));
                        out.append(&mut self.move_into_quotes(vec![Inline::Cite(cs, content)]));
                    }
                }
                x => {
                    let ends_sentence = matches!(&x, Inline::Cite(_, c) if c.to_text().ends_with('.'));
                    if ends_sentence && matches!(rest.front(), Some(Inline::Str(t)) if t == ".") {
                        rest.pop_front();
                    }
                    out.push(x);
                }
            }
        }
        out
    }
}

/// Removes punctuation from the start of the text and returns it.
fn take_punctuation(rest: &mut VecDeque<Inline>, starts: impl Fn(char) -> bool) -> String {
    // Punctuation ends at the first space, so the rest of the paragraph does not matter.
    let end = rest.iter().position(|i| matches!(i, Inline::Space | Inline::SoftBreak)).unwrap_or(rest.len());
    let mut text = String::new();
    for i in rest.iter().take(end) {
        text.push_str(&std::slice::from_ref(i).to_vec().to_text());
        if !text.chars().all(is_movable) {
            break;
        }
    }
    let punct: String = text.chars().take_while(|c| is_movable(*c)).collect();
    if !punct.chars().next().is_some_and(starts) {
        return String::new();
    }
    let mut head: Inlines = rest.drain(..end).collect();
    head.drop_text_while(&is_movable);
    for i in head.into_iter().rev() {
        rest.push_front(i);
    }
    punct
}

impl Visitor for NotePlacement {
    fn inlines(&mut self, v: &mut Vec<Inline>) {
        for i in v.iter_mut() {
            walk_inline(self, i);
        }
        if v.iter().any(|i| matches!(i, Inline::Cite(..))) {
            *v = self.place(std::mem::take(v));
        }
    }
    fn blocks(&mut self, v: &mut Vec<Block>) {
        for b in v.iter_mut() {
            walk_block(self, b);
        }
    }
}
