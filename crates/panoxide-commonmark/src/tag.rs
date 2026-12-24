//! HTML tags, ported from commonmark 0.3.1, `Commonmark.Tag`. Copyright John
//! MacFarlane (c) 2018. BSD-3-Clause, see `licenses/commonmark-hs.txt`.
//!
//! All parsers expect the cursor after the opening `<`.

use crate::cursor::Cur;
use crate::tokens::Ty;

fn ascii_name(s: &str) -> bool {
    s.is_ascii() && s.starts_with(|c: char| c.is_ascii_alphabetic())
}

fn tag_name(c: &mut Cur) -> Option<()> {
    c.word(ascii_name)?;
    c.skip_while(|t| t.is_sym('-') || t.ty == Ty::Word && t.text.is_ascii());
    Some(())
}

pub fn attribute_name(c: &mut Cur) -> Option<()> {
    if c.word(ascii_name).is_none() && c.sym('_').is_none() {
        c.sym(':')?;
    }
    c.skip_while(|t| match t.ty {
        Ty::Word => t.text.is_ascii(),
        Ty::Sym(ch) => matches!(ch, '_' | '-' | '.' | ':'),
        _ => false,
    });
    Some(())
}

/// A value enclosed in the quote character `q`.
pub fn quoted_value(c: &mut Cur, q: char) -> Option<()> {
    c.sym(q)?;
    c.skip_while(|t| !t.is_sym(q));
    c.sym(q)
}

fn attribute_value(c: &mut Cur) -> Option<()> {
    match c.peek_ty()? {
        Ty::Sym(q @ ('"' | '\'')) => quoted_value(c, q),
        _ => {
            let start = c.i;
            c.skip_while(|t| {
                !matches!(t.ty, Ty::Spaces | Ty::LineEnd | Ty::Sym('<' | '>' | '=' | '`' | '\'' | '"'))
            });
            (c.i > start).then_some(())
        }
    }
}

fn attribute(c: &mut Cur) -> Option<()> {
    c.white()?;
    attribute_name(c)?;
    c.attempt(|c| {
        c.skip_white();
        c.sym('=')?;
        c.skip_white();
        attribute_value(c)
    });
    Some(())
}

pub fn open_tag(c: &mut Cur) -> Option<()> {
    tag_name(c)?;
    while c.attempt(attribute).is_some() {}
    c.skip_white();
    c.sym('/');
    c.sym('>')
}

pub fn closing_tag(c: &mut Cur) -> Option<()> {
    c.sym('/')?;
    tag_name(c)?;
    c.skip_white();
    c.sym('>')
}

/// Remembers how far failed scans for closing sequences went, so that each
/// kind of unterminated construct is scanned only once per text.
#[derive(Debug, Default)]
pub struct Enders {
    comment: bool,
    cdata: Option<usize>,
    instruction: Option<usize>,
    declaration: Option<usize>,
}

impl Enders {
    fn comment(&mut self, c: &mut Cur) -> Option<()> {
        c.sym('!')?;
        c.sym('-')?;
        c.sym('-')?;
        if c.sym('>').is_some() {
            return Some(());
        }
        if c.at_sym('-') && c.toks.get(c.i + 1).is_some_and(|t| t.is_sym('>')) {
            c.i += 2;
            return Some(());
        }
        if self.comment {
            return None;
        }
        let end = c.toks[c.i..]
            .windows(3)
            .position(|w| w[0].is_sym('-') && w[1].is_sym('-') && w[2].is_sym('>'));
        self.comment = end.is_none();
        c.i += end? + 3;
        Some(())
    }

    fn instruction(&mut self, c: &mut Cur) -> Option<()> {
        c.sym('?')?;
        if self.instruction.is_some_and(|p| c.i <= p) {
            return None;
        }
        while let Some(ty) = c.peek_ty() {
            if ty == Ty::Sym('?') && c.toks.get(c.i + 1).is_some_and(|t| t.is_sym('>')) {
                break;
            }
            c.advance();
        }
        self.instruction = Some(c.i);
        c.sym('?')?;
        c.sym('>')
    }

    fn declaration(&mut self, c: &mut Cur) -> Option<()> {
        c.sym('!')?;
        if self.declaration.is_some_and(|p| c.i <= p) {
            return None;
        }
        c.word(|w| w.bytes().all(|b| b.is_ascii_alphabetic()))?;
        c.white()?;
        c.skip_while(|t| !t.is_sym('>'));
        self.declaration = Some(c.i);
        c.sym('>')
    }

    fn cdata(&mut self, c: &mut Cur) -> Option<()> {
        c.sym('!')?;
        c.sym('[')?;
        c.word(|w| w == "CDATA")?;
        c.sym('[')?;
        if self.cdata.is_some_and(|p| c.i <= p) {
            return None;
        }
        let end = c.toks[c.i..]
            .windows(3)
            .position(|w| w[0].is_sym(']') && w[1].is_sym(']') && w[2].is_sym('>'));
        self.cdata = Some(end.map_or(c.toks.len(), |e| c.i + e));
        c.i += end? + 3;
        Some(())
    }

    /// Any HTML tag, comment, processing instruction, declaration or CDATA section.
    pub fn html_tag(&mut self, c: &mut Cur) -> Option<()> {
        c.attempt(open_tag)
            .or_else(|| c.attempt(closing_tag))
            .or_else(|| c.attempt(|c| self.comment(c)))
            .or_else(|| c.attempt(|c| self.instruction(c)))
            .or_else(|| c.attempt(|c| self.declaration(c)))
            .or_else(|| c.attempt(|c| self.cdata(c)))
    }
}
