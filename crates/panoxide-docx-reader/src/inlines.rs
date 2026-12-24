//! Joining the inlines of consecutive runs.
//!
//! Word splits text into runs that repeat their complete formatting. Runs next
//! to each other are merged under the formatting they share, and white space
//! at the edges of formatted text is moved out of it.

use panoxide_core::ast::{Attr, Inline, Target};
use panoxide_core::builder::{append_inlines, push_inline};

/// An inline container without its content.
#[derive(Debug, Clone, PartialEq)]
enum Wrapper {
    Emph,
    Strong,
    Underline,
    Strikeout,
    Superscript,
    Subscript,
    SmallCaps,
    Link(Attr, Target),
    Span(Attr),
}

/// Replaces a container that is the only element of `content` by what is in it.
fn open(content: &mut Vec<Inline>) -> Option<Wrapper> {
    let [i] = &mut content[..] else { return None };
    let inner = std::mem::take(content_mut(i)?);
    let wrapper = match std::mem::replace(content, inner).pop()? {
        Inline::Emph(_) => Wrapper::Emph,
        Inline::Strong(_) => Wrapper::Strong,
        Inline::Underline(_) => Wrapper::Underline,
        Inline::Strikeout(_) => Wrapper::Strikeout,
        Inline::Superscript(_) => Wrapper::Superscript,
        Inline::Subscript(_) => Wrapper::Subscript,
        Inline::SmallCaps(_) => Wrapper::SmallCaps,
        Inline::Link(a, _, t) => Wrapper::Link(a, t),
        Inline::Span(a, _) => Wrapper::Span(a),
        _ => return None,
    };
    Some(wrapper)
}

pub fn content(i: &Inline) -> Option<&[Inline]> {
    match i {
        Inline::Emph(v)
        | Inline::Strong(v)
        | Inline::Underline(v)
        | Inline::Strikeout(v)
        | Inline::Superscript(v)
        | Inline::Subscript(v)
        | Inline::SmallCaps(v)
        | Inline::Cite(_, v)
        | Inline::Link(_, v, _)
        | Inline::Span(_, v) => Some(v),
        _ => None,
    }
}

pub fn content_mut(i: &mut Inline) -> Option<&mut Vec<Inline>> {
    match i {
        Inline::Emph(v)
        | Inline::Strong(v)
        | Inline::Underline(v)
        | Inline::Strikeout(v)
        | Inline::Superscript(v)
        | Inline::Subscript(v)
        | Inline::SmallCaps(v)
        | Inline::Link(_, v, _)
        | Inline::Span(_, v) => Some(v),
        _ => None,
    }
}

/// Splits nested containers with a single child each into their wrappers,
/// outermost first, and the innermost content.
fn peel(i: Inline) -> (Vec<Wrapper>, Vec<Inline>) {
    let mut content = vec![i];
    let mut wrappers = Vec::new();
    while let Some(w) = open(&mut content) {
        wrappers.push(w);
    }
    (wrappers, content)
}

/// Whether the content consists of spans that contain nothing.
pub fn is_blank(content: &[Inline]) -> bool {
    content.iter().all(|i| matches!(i, Inline::Span(_, v) if is_blank(v)))
}

/// Puts the content back into its wrappers. Formatting of nothing disappears;
/// spans stay.
fn wrap(wrappers: Vec<Wrapper>, mut content: Vec<Inline>) -> Vec<Inline> {
    for w in wrappers.into_iter().rev() {
        content = match w {
            Wrapper::Span(a) => vec![Inline::Span(a, content)],
            _ if is_blank(&content) => content,
            Wrapper::Emph => vec![Inline::Emph(content)],
            Wrapper::Strong => vec![Inline::Strong(content)],
            Wrapper::Underline => vec![Inline::Underline(content)],
            Wrapper::Strikeout => vec![Inline::Strikeout(content)],
            Wrapper::Superscript => vec![Inline::Superscript(content)],
            Wrapper::Subscript => vec![Inline::Subscript(content)],
            Wrapper::SmallCaps => vec![Inline::SmallCaps(content)],
            Wrapper::Link(a, t) => vec![Inline::Link(a, content, t)],
        };
    }
    content
}

/// Appends joined inlines; only the first one can merge. Nothing still keeps
/// white space before it from being merged into formatting.
fn append_all(out: &mut Vec<Inline>, new: Vec<Inline>) {
    let mut it = new.into_iter();
    match it.next() {
        Some(first) => append(out, first),
        None => settle_end(out),
    }
    out.extend(it);
}

/// Appends an inline, merging it with the last one under shared formatting.
fn append(out: &mut Vec<Inline>, new: Inline) {
    let Some(last) = out.pop() else {
        let (wrappers, content) = peel(new);
        *out = wrap(wrappers, content);
        if let Some(space) = take_space(out, false) {
            out.insert(0, space);
        }
        return;
    };
    let (mut left, mut left_content) = peel(last);
    let (mut right, right_content) = peel(new);
    let mut shared = Vec::new();
    left.retain(|w| {
        let is_shared = right.contains(w);
        if is_shared {
            shared.push(w.clone());
        }
        !is_shared
    });
    for w in &shared {
        if let Some(i) = right.iter().position(|r| r == w) {
            right.remove(i);
        }
    }
    if !shared.is_empty() {
        let mut content = wrap(left, left_content);
        append_all(&mut content, wrap(right, right_content));
        out.extend(wrap(shared, content));
        return;
    }
    // Empty spans are put into each other.
    let has_span = |w: &[Wrapper]| w.iter().any(|w| matches!(w, Wrapper::Span(_)));
    if left_content.is_empty() && right_content.is_empty() && has_span(&left) && has_span(&right) {
        left_content = wrap(right, right_content);
        left.retain(|w| matches!(w, Wrapper::Span(_)));
        out.extend(wrap(left, left_content));
        return;
    }
    let mut left = wrap(left, left_content);
    let space = take_space(&mut left, true);
    out.extend(left);
    out_push(out, space);
    let mut right = wrap(right, right_content);
    let space = take_space(&mut right, false);
    out_push(out, space);
    append_inlines(out, right);
}

/// Moves white space at the end of the last inline behind it, and drops the
/// inline if it is formatting without content.
fn settle_end(out: &mut Vec<Inline>) {
    if let Some(last) = out.pop() {
        let (wrappers, content) = peel(last);
        out.extend(wrap(wrappers, content));
    }
    let space = take_space(out, true);
    out_push(out, space);
}

fn out_push(out: &mut Vec<Inline>, i: Option<Inline>) {
    if let Some(i) = i {
        push_inline(out, i);
    }
}

/// Takes the white space at the end (or start) of a list, also from inside a
/// container there. Tracked changes keep theirs.
fn take_space(list: &mut Vec<Inline>, end: bool) -> Option<Inline> {
    let at = if end { list.len().checked_sub(1)? } else { 0 };
    let edge = list.get_mut(at)?;
    let is_link = matches!(edge, Inline::Link(..));
    let is_span = match edge {
        Inline::Space | Inline::SoftBreak => return Some(list.remove(at)),
        Inline::Span(a, _) if a.1.iter().any(|c| c == "insertion" || c == "deletion") => return None,
        Inline::Span(..) => true,
        _ => false,
    };
    let content = content_mut(edge)?;
    // Only nested containers with a single child each are looked through.
    let inner_edge = if end { content.last() } else { content.first() };
    if content.len() > 1 && !matches!(inner_edge, Some(Inline::Space | Inline::SoftBreak)) {
        return None;
    }
    // White space alone in a span only ever moves to its left.
    if end && is_span && matches!(content[..], [Inline::Space | Inline::SoftBreak]) {
        return None;
    }
    let space = take_space(content, end)?;
    // Formatting that was only around this space disappears.
    if !is_span && (content.is_empty() || !end && !is_link && is_blank(content)) {
        let content = std::mem::take(content);
        list.splice(at..=at, content);
    }
    Some(space)
}

/// Joins the inlines of the parts of a paragraph, each of them already joined.
pub fn join(parts: Vec<Vec<Inline>>) -> Vec<Inline> {
    let mut out = Vec::new();
    for part in parts {
        append_all(&mut out, part);
    }
    settle_end(&mut out);
    out
}
