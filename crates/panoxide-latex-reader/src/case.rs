//! Changing the case of formatted text.

use crate::inline::Inlines;
use panoxide_core::ast::Inline;
use std::collections::HashSet;

pub(crate) fn children(i: &mut Inline) -> Option<&mut Inlines> {
    match i {
        Inline::Emph(v)
        | Inline::Strong(v)
        | Inline::Underline(v)
        | Inline::Strikeout(v)
        | Inline::SmallCaps(v)
        | Inline::Superscript(v)
        | Inline::Subscript(v)
        | Inline::Quoted(_, v)
        | Inline::Link(_, v, _) => Some(v),
        Inline::Span(a, v) if !a.1.iter().any(|c| c == "nocasechange") => Some(v),
        _ => None,
    }
}

/// Applies `f` to all text except code, math, notes and `\NoCaseChange`.
pub(crate) fn map(v: &mut Inlines, f: &dyn Fn(&str) -> String) {
    for i in v {
        if let Inline::Str(s) = i {
            *s = f(s);
        } else if let Some(c) = children(i) {
            map(c, f);
        }
    }
}

/// Capitalizes the first word, or all words that are not in `exclusions`.
pub(crate) fn titlecase(v: &mut Inlines, all: bool, exclusions: &HashSet<String>) {
    walk(v, all, exclusions, &mut true, &mut true);
}

fn walk(v: &mut Inlines, all: bool, exclusions: &HashSet<String>, first: &mut bool, start: &mut bool) {
    for i in v {
        match i {
            Inline::Str(s) => {
                if *start && if all { !exclusions.contains(s.as_str()) } else { *first } {
                    let mut c = s.chars();
                    if let Some(x) = c.next() {
                        *s = x.to_uppercase().chain(c).collect();
                    }
                }
                (*first, *start) = (false, false);
            }
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => *start = true,
            other => match children(other) {
                Some(c) => walk(c, all, exclusions, first, start),
                None => (*first, *start) = (false, false),
            },
        }
    }
}

/// Dissolves `\NoCaseChange` once the surrounding text has been changed.
pub(crate) fn release(v: Inlines) -> Inlines {
    let mut out = Vec::with_capacity(v.len());
    for mut i in v {
        if let Inline::Span(a, c) = &mut i {
            if a.1.iter().any(|c| c == "nocasechange") {
                panoxide_core::builder::append_inlines(&mut out, std::mem::take(c));
                continue;
            }
        }
        if let Some(c) = children(&mut i) {
            *c = release(std::mem::take(c));
        }
        panoxide_core::builder::push_inline(&mut out, i);
    }
    out
}

/// Turns the line ends of the source into line breaks.
pub(crate) fn break_lines(v: &mut Inlines) {
    for i in v {
        if matches!(i, Inline::SoftBreak) {
            *i = Inline::LineBreak;
        } else if let Some(c) = children(i) {
            break_lines(c);
        }
    }
}

/// Removes the anchor made by `\label{id}`.
pub(crate) fn remove_label(v: &mut Inlines, id: &str) {
    let is_label = |i: &Inline| matches!(i, Inline::Span(a, c) if c.is_empty() && a.0 == id && a.2.iter().any(|kv| kv.0 == "label"));
    let here = v.iter().any(is_label);
    for i in v.iter_mut() {
        if let Some(c) = children(i) {
            remove_label(c, id);
        }
    }
    if here {
        let mut out = Vec::with_capacity(v.len());
        // The blank after it goes too.
        let mut after = false;
        for i in std::mem::take(v) {
            if is_label(&i) {
                after = true;
            } else if !std::mem::take(&mut after) || !matches!(i, Inline::Space | Inline::SoftBreak) {
                // Words around it are not joined.
                out.push(i);
            }
        }
        *v = out;
    }
}
