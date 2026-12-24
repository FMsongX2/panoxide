//! Inlines made from roff lines.

use crate::readers::lexer::{Font, Line, Part};
use panoxide_core::ast::{Attr, Inline};
use panoxide_core::builder::{self, append_inlines, push_inline};

/// Wraps inlines in a font, keeping surrounding spaces outside.
pub fn in_font(font: Font, inner: Vec<Inline>) -> Vec<Inline> {
    let is_space = |i: &Inline| matches!(i, Inline::Space | Inline::SoftBreak);
    if !(font.bold || font.italic) || !(inner.first().is_some_and(is_space) || inner.last().is_some_and(is_space)) {
        return wrapped(font, inner);
    }
    // Text that is all space has it on both sides.
    let lead = inner.iter().take_while(|i| is_space(i)).count();
    let trail = inner.iter().rev().take_while(|i| is_space(i)).count();
    let mut out = inner[..lead].to_vec();
    let body = inner.get(lead..inner.len() - trail).unwrap_or_default();
    append_inlines(&mut out, wrapped(font, body.to_vec()));
    append_inlines(&mut out, inner[inner.len() - trail..].to_vec());
    out
}

/// Wraps inlines in a font.
pub fn wrapped(font: Font, mut inner: Vec<Inline>) -> Vec<Inline> {
    if font.bold {
        inner = vec![Inline::Strong(inner)];
    }
    if font.italic {
        inner = vec![Inline::Emph(inner)];
    }
    inner
}

/// Inlines of one line, which starts in the regular font.
pub fn line_inlines(line: &Line) -> Vec<Inline> {
    // Text by font; `None` if there was not even an empty string.
    let mut runs: Vec<(Font, Option<String>)> = vec![Default::default()];
    for p in line {
        match (p, runs.last_mut()) {
            (Part::Str(s), Some((_, text))) => text.get_or_insert_default().push_str(s),
            (Part::Font(f), Some(run)) if *f != run.0 || (f.mono && run.1.is_some()) => runs.push((*f, None)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    nested(&runs, Font::default(), &mut out);
    out
}

/// Inlines for runs inside of a font. Of two styles starting together the one
/// that goes on for longer is the outer one.
fn nested(mut runs: &[(Font, Option<String>)], outer: Font, out: &mut Vec<Inline>) {
    while let Some((font, text)) = runs.first() {
        let span = |has: fn(&Font) -> bool| match has(&outer) {
            true => 0,
            false => runs.iter().take_while(|(f, _)| has(f)).count(),
        };
        let (bold, italic) = (span(|f| f.bold), span(|f| f.italic));
        let n = bold.max(italic);
        if n == 0 {
            match text {
                Some(t) if font.mono && !t.is_empty() => {
                    append_inlines(out, vec![Inline::Code(Attr::empty(), t.clone())]);
                }
                Some(t) => append_inlines(out, builder::text(t)),
                None => {}
            }
            runs = &runs[1..];
            continue;
        }
        let added = Font { bold: bold > italic, italic: italic >= bold, mono: false };
        let inner_font = Font { bold: outer.bold || added.bold, italic: outer.italic || added.italic, mono: false };
        let (span, rest) = runs.split_at(n);
        if span.iter().any(|(_, t)| t.is_some()) {
            let mut inner = Vec::new();
            nested(span, inner_font, &mut inner);
            append_inlines(out, in_font(added, inner));
        }
        runs = rest;
    }
}

/// Macro arguments joined with spaces.
pub fn arg_inlines(args: &[Line]) -> Vec<Inline> {
    join_spaced(args.iter().map(line_inlines))
}

/// Joins lists of inlines with spaces.
pub fn join_spaced(parts: impl IntoIterator<Item = Vec<Inline>>) -> Vec<Inline> {
    let mut out = Vec::new();
    for (i, p) in parts.into_iter().enumerate() {
        if i > 0 {
            push_inline(&mut out, Inline::Space);
        }
        append_inlines(&mut out, p);
    }
    out
}
