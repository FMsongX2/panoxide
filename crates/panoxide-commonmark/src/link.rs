//! Link labels, destinations, titles and reference definitions, ported from
//! commonmark 0.3.1, `Commonmark.Inlines` and `Commonmark.Blocks`. Copyright
//! John MacFarlane (c) 2018. BSD-3-Clause, see `licenses/commonmark-hs.txt`.

use crate::attributes::{attributes, Attributes};
use crate::cursor::Cur;
use crate::entity::{entity, un_entity, Piece};
use crate::tokens::{untokenize, Tok, Ty};
use panoxide_core::chars::is_space;

/// Where a reference link points to.
#[derive(Debug, Clone, Default)]
pub struct LinkInfo {
    pub dest: String,
    pub title: String,
    pub attrs: Attributes,
    /// Source in which the definition was found.
    pub src: Option<u32>,
}

fn is_ascii_symbol(t: Tok) -> bool {
    matches!(t.ty, Ty::Sym(c) if c.is_ascii())
}

/// A backslash and the ASCII symbol it escapes, which is returned; or just the backslash.
pub fn escaped_symbol<'a>(c: &mut Cur<'_, 'a>) -> Option<Tok<'a>> {
    let backslash = c.next_tok()?;
    match c.peek() {
        Some(t) if is_ascii_symbol(t) => c.next_tok(),
        _ => Some(backslash),
    }
}

/// The text between `[` and `]`, which must not contain unescaped brackets.
/// `stop_at_line_end` also excludes unescaped line endings.
pub fn bracketed_text<'t, 'a>(c: &mut Cur<'t, 'a>, stop_at_line_end: bool) -> Option<&'t [Tok<'a>]> {
    c.sym('[')?;
    let start = c.i;
    loop {
        match c.peek_ty()? {
            Ty::Sym(']') => break,
            Ty::Sym('[') => return None,
            Ty::LineEnd if stop_at_line_end => return None,
            Ty::Sym('\\') => {
                c.advance();
                if c.peek().is_some_and(|t| is_ascii_symbol(t) || t.ty == Ty::LineEnd) {
                    c.advance();
                }
            }
            _ => c.advance(),
        }
    }
    let text = &c.toks[start..c.i];
    c.advance();
    Some(text)
}

/// Length in characters is limited to 999.
pub fn label_text(toks: &[Tok]) -> Option<String> {
    let s = untokenize(toks);
    (s.len() <= 999 || s.chars().count() <= 999).then_some(s)
}

pub fn link_label(c: &mut Cur) -> Option<String> {
    label_text(bracketed_text(c, false)?)
}

pub fn link_destination<'a>(c: &mut Cur<'_, 'a>) -> Option<Vec<Piece<'a>>> {
    let mut out = Vec::new();
    let push_entity = |c: &mut Cur<'_, 'a>, out: &mut Vec<Piece<'a>>| {
        if let Some((text, n)) = entity(&c.toks[c.i..]) {
            out.push(Piece { ty: Ty::Word, text });
            c.i += n;
            return true;
        }
        false
    };
    if c.sym('<').is_some() {
        loop {
            match c.peek()?.ty {
                Ty::Sym('>') => break,
                Ty::Sym('<') | Ty::LineEnd => return None,
                Ty::Sym('\\') => {
                    let backslash = c.next_tok()?;
                    let next = c.peek().filter(|t| is_ascii_symbol(*t) || t.ty == Ty::LineEnd);
                    if next.is_some() {
                        c.advance();
                    }
                    out.push(next.unwrap_or(backslash).into());
                }
                Ty::Sym('&') if push_entity(c, &mut out) => {}
                _ => out.push(c.next_tok()?.into()),
            }
        }
        c.advance();
        return Some(out);
    }
    let mut parens = 0;
    while let Some(t) = c.peek() {
        match t.ty {
            Ty::Sym('\\') => {
                out.push(escaped_symbol(c)?.into());
                continue;
            }
            Ty::Sym('&') if push_entity(c, &mut out) => continue,
            Ty::Sym('(') => {
                parens += 1;
                if parens > 32 {
                    return None;
                }
            }
            Ty::Sym(')') => {
                if parens == 0 {
                    break;
                }
                parens -= 1;
            }
            Ty::Sym(ch) if ch < ' ' || ch == '\u{7f}' => break,
            Ty::Spaces | Ty::LineEnd => break,
            _ => {}
        }
        out.push(t.into());
        c.advance();
    }
    // An empty destination is only valid as in `[a]()`.
    (parens == 0 && (!out.is_empty() || c.at_sym(')'))).then_some(out)
}

pub fn link_title(c: &mut Cur) -> Option<String> {
    let (open, close) = match c.peek_ty()? {
        Ty::Sym('"') => ('"', '"'),
        Ty::Sym('\'') => ('\'', '\''),
        Ty::Sym('(') => ('(', ')'),
        _ => return None,
    };
    c.advance();
    let mut out = Vec::new();
    loop {
        match c.peek()?.ty {
            Ty::Sym(ch) if ch == close => break,
            Ty::Sym(ch) if ch == open => return None,
            Ty::Sym('\\') => out.push(escaped_symbol(c)?),
            _ => out.push(c.next_tok()?),
        }
    }
    c.advance();
    Some(un_entity(&out))
}

/// Parses `(dest "title")` after a closing bracket.
pub fn inline_link(c: &mut Cur) -> Option<LinkInfo> {
    c.sym('(')?;
    c.skip_white();
    let mut dest = String::new();
    link_destination(c)?.iter().for_each(|p| dest.push_str(&p.text));
    // White space before `)` is only allowed after a title.
    let title = if c.white().is_some() { link_title(c)? } else { String::new() };
    c.skip_white();
    c.sym(')')?;
    Some(LinkInfo { dest, title, ..Default::default() })
}

/// Parses one link reference definition and its line ending.
pub fn reference_definition(c: &mut Cur, with_attributes: bool) -> Option<(String, LinkInfo)> {
    let label = link_label(c)?;
    if label.chars().all(is_space) {
        return None;
    }
    c.sym(':')?;
    c.skip_white();
    let src = c.pos().src;
    let dest = un_entity(&link_destination(c)?);
    let (title, attrs) = c
        .attempt(|c| {
            let title = c.attempt(|c| {
                c.white()?;
                link_title(c)
            });
            c.skip_spaces();
            let attrs = if with_attributes { c.attempt(attributes) } else { None };
            c.skip_spaces();
            c.at_line_end().then(|| (title.unwrap_or_default(), attrs.unwrap_or_default()))
        })
        .unwrap_or_default();
    if !c.eof() && !c.eat(Ty::LineEnd) {
        return None;
    }
    Some((label, LinkInfo { dest, title, attrs, src: Some(src) }))
}
