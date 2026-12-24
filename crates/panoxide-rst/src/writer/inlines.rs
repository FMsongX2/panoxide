//! Preparation of inlines for reStructuredText, which has no nested markup
//! and recognizes markup only next to spaces and punctuation.

use panoxide_core::ast::Attr;
use panoxide_core::ast::Inline::{self, *};
use panoxide_core::util::is_alnum;
use panoxide_core::walk::Visitor;
use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory};

struct Normalizer;

impl Visitor for Normalizer {
    fn inlines(&mut self, inlines: &mut Vec<Inline>) {
        *inlines = normalize_inlines(std::mem::take(inlines));
    }
}

/// An empty escape that separates markup from adjacent text.
fn separator() -> Inline {
    RawInline("rst".into(), "\\ ".into())
}

/// Flattens nested markup, moves spaces out of markup, removes empty elements
/// and inserts separators where markup touches text.
pub fn normalize_inlines(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut flat = Vec::with_capacity(inlines.len());
    for mut i in inlines {
        if let Note(blocks) = &mut i {
            // Notes are normalized again when written; like in pandoc, this doubles their separators.
            Normalizer.blocks(blocks);
        } else if let Some(children) = children_mut(&mut i) {
            *children = normalize_inlines(std::mem::take(children));
        }
        if is_markup(&i) {
            flatten(i, &mut flat);
        } else {
            flat.push(i);
        }
    }
    let mut spaced = Vec::with_capacity(flat.len());
    for i in flat {
        trim_markup(i, &mut spaced);
    }
    let mut out: Vec<Inline> = Vec::with_capacity(spaced.len());
    for i in spaced {
        if !has_contents(&i) {
            continue;
        }
        if let Some(prev) = out.last() {
            if is_display_math(prev) && i == Space {
                continue;
            }
            if (is_complex(prev) && !may_follow(&i)) || (is_complex(&i) && !may_precede(prev)) {
                out.push(separator());
            }
        }
        out.push(i);
    }
    out
}

/// Attributes of highlighted text.
pub fn is_mark(attr: &Attr) -> bool {
    attr.0.is_empty() && attr.2.is_empty() && attr.1 == ["mark"]
}

fn is_display_math(i: &Inline) -> bool {
    matches!(i, Math(panoxide_core::ast::MathType::DisplayMath, _))
}

pub fn children_mut(i: &mut Inline) -> Option<&mut Vec<Inline>> {
    match i {
        Emph(x)
        | Underline(x)
        | Strong(x)
        | Strikeout(x)
        | Superscript(x)
        | Subscript(x)
        | SmallCaps(x)
        | Quoted(_, x)
        | Cite(_, x)
        | Link(_, x, _)
        | Image(_, x, _)
        | Span(_, x) => Some(x),
        _ => None,
    }
}

/// Elements that cannot contain further markup. Quotes and spans without
/// key-value attributes can, because they are written as plain text.
fn is_markup(i: &Inline) -> bool {
    match i {
        Emph(_) | Underline(_) | Strong(_) | Strikeout(_) | Superscript(_) | Subscript(_) | SmallCaps(_) | Cite(..)
        | Link(..) | Image(..) => true,
        Span(a, _) => !a.2.is_empty(),
        _ => false,
    }
}

fn has_contents(i: &Inline) -> bool {
    match i {
        Str(s) => !s.is_empty(),
        Emph(x)
        | Underline(x)
        | Strong(x)
        | Strikeout(x)
        | Superscript(x)
        | Subscript(x)
        | SmallCaps(x)
        | Quoted(_, x)
        | Cite(_, x)
        | Span(_, x) => !x.is_empty(),
        Link(_, x, t) | Image(_, x, t) => !x.is_empty() || !t.0.is_empty() || !t.1.is_empty(),
        _ => true,
    }
}

/// Dissolves markup inside of `outer`, except that links, and bold text in
/// emphasis, split it instead.
fn flatten(mut outer: Inline, out: &mut Vec<Inline>) {
    let children = children_mut(&mut outer).map(std::mem::take).unwrap_or_default();
    if children.is_empty() {
        out.push(outer);
        return;
    }
    let first = out.len();
    let shell = |contents: Vec<Inline>| {
        let mut o = outer.clone();
        if let Some(c) = children_mut(&mut o) {
            *c = contents;
        }
        o
    };
    for mut child in children {
        let splits = match (&outer, &child) {
            (_, Link(..)) | (Emph(_), Strong(_)) => true,
            (Link(..), Image(..)) => false,
            _ if is_markup(&child) => {
                let inner = children_mut(&mut child).map(std::mem::take).unwrap_or_default();
                append(&outer, inner, out, first, &shell);
                continue;
            }
            _ => false,
        };
        if splits {
            out.push(child);
        } else {
            append(&outer, vec![child], out, first, &shell);
        }
    }
}

/// Adds `contents` to the last piece of `outer`, or starts a new piece.
fn append(
    outer: &Inline,
    contents: Vec<Inline>,
    out: &mut Vec<Inline>,
    first: usize,
    shell: &impl Fn(Vec<Inline>) -> Inline,
) {
    let continues = out.len() > first && out.last().is_some_and(|last| same_shell(outer, last));
    match out.last_mut().and_then(children_mut) {
        Some(c) if continues => c.extend(contents),
        _ => out.push(shell(contents)),
    }
}

fn same_shell(a: &Inline, b: &Inline) -> bool {
    match (a, b) {
        (Link(a1, _, t1), Link(a2, _, t2)) | (Image(a1, _, t1), Image(a2, _, t2)) => a1 == a2 && t1 == t2,
        (Span(a, _), Span(b, _)) => a == b,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

/// Moves spaces at the edges of markup out of it.
fn trim_markup(mut i: Inline, out: &mut Vec<Inline>) {
    let is_blank = |i: &Inline| matches!(i, Space | SoftBreak);
    if !is_complex(&i) {
        out.push(i);
        return;
    }
    let Some(c) = children_mut(&mut i) else {
        out.push(i);
        return;
    };
    let before = matches!(c.first(), Some(Space));
    let after = matches!(c.last(), Some(Space));
    let lead = c.iter().take_while(|i| is_blank(i)).count();
    c.drain(..lead);
    while c.last().is_some_and(is_blank) {
        c.pop();
    }
    if before {
        out.push(Space);
    }
    out.push(i);
    if after {
        out.push(Space);
    }
}

/// Whether an element starts and ends with markup characters.
fn is_complex(i: &Inline) -> bool {
    match i {
        Emph(_) | Underline(_) | Strong(_) | Strikeout(_) | Superscript(_) | Subscript(_) | SmallCaps(_) | Link(..)
        | Image(..) | Code(..) | Math(..) => true,
        Span(_, x) | Cite(_, x) => x.first().is_some_and(is_complex),
        _ => false,
    }
}

/// Whether markup may directly precede `i`.
fn may_follow(i: &Inline) -> bool {
    match i {
        Space | SoftBreak | LineBreak => true,
        Str(s) => s.starts_with(|c: char| is_space(c) || "!\"'),-./:;>?\\]}–—".contains(c)),
        _ => false,
    }
}

/// Whether markup may directly follow `i`.
fn may_precede(i: &Inline) -> bool {
    match i {
        Space | SoftBreak | LineBreak => true,
        Str(s) => s.ends_with(|c: char| is_space(c) || "\"'(-/:<[{–—".contains(c)),
        _ => false,
    }
}

/// Appends `text` with characters escaped that would start or end markup.
/// With `smart`, typographic characters become the ASCII sequences that
/// docutils turns back into them.
pub fn escape(text: &str, smart: bool, out: &mut String) {
    let mut prev = None;
    let mut rest = text.chars();
    while let Some(c) = rest.next() {
        let next = rest.clone().next();
        let escaped = match c {
            '\\' => true,
            '*' | '`' | '|' if starts_markup(prev) => next.is_none_or(|n| !is_space(n)),
            '*' | '`' | '|' => next.is_none_or(ends_markup),
            '_' => starts_markup(prev) || !next.is_some_and(is_alnum),
            '"' | '\'' => smart,
            '-' => smart && next == Some('-'),
            '.' => smart && rest.as_str().starts_with(".."),
            _ => false,
        };
        if escaped {
            out.push('\\');
        }
        match c {
            '\u{201c}' | '\u{201d}' if smart => out.push('"'),
            '\u{2018}' | '\u{2019}' if smart => out.push('\''),
            '\u{2013}' if smart => out.push_str("--"),
            '\u{2014}' if smart => out.push_str("---"),
            '\u{2026}' if smart => out.push_str("..."),
            _ => out.push(c),
        }
        prev = Some(c);
    }
}

fn is_space(c: char) -> bool {
    c.is_whitespace() && !matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}')
}

fn is_unicode_punctuation(c: char, except: GeneralCategory) -> bool {
    let category = c.general_category();
    !c.is_ascii()
        && c.general_category_group() == GeneralCategoryGroup::Punctuation
        && category != except
        && category != GeneralCategory::ConnectorPunctuation
}

/// Whether markup is recognized after `prev` (`None` at the start of the text).
fn starts_markup(prev: Option<char>) -> bool {
    prev.is_none_or(|c| {
        is_space(c) || "'\"([{<-/:".contains(c) || is_unicode_punctuation(c, GeneralCategory::OpenPunctuation)
    })
}

/// Whether markup is recognized before `next`.
fn ends_markup(next: char) -> bool {
    is_space(next) || "'\")]}>-:.,;!?".contains(next) || is_unicode_punctuation(next, GeneralCategory::ClosePunctuation)
}
