//! Bare URLs and e-mail addresses, ported from commonmark-extensions 0.2.7.3,
//! `Commonmark.Extensions.Autolink`. Copyright John MacFarlane (c) 2018.
//! BSD-3-Clause, see `licenses/commonmark-hs.txt`.

use crate::cursor::Cur;
use crate::tokens::Ty;

/// Remembers failures so that each stretch of text is scanned once.
#[derive(Debug, Default)]
pub struct Autolinks {
    /// No e-mail address starts before this token.
    no_email_before: usize,
}

/// Parses an autolink and returns what its text lacks to be a URL. `before`
/// is the type of the preceding token, if there is one.
pub fn autolink(c: &mut Cur, before: Option<Ty>, state: &mut Autolinks) -> Option<&'static str> {
    if let Some(word) = c.peek().filter(|t| t.ty == Ty::Word) {
        // Words are only preceded by symbols, spaces and line endings.
        let allowed = match before {
            Some(Ty::Sym(ch)) => matches!(ch, '(' | '*' | '_' | '~' | '['),
            _ => true,
        };
        if allowed && word.text == "www" && c.attempt(|c| domain_and_path(c)).is_some() {
            return Some("http://");
        }
        let is_url = |c: &mut Cur| {
            c.advance();
            c.sym(':')?;
            c.sym('/')?;
            c.sym('/')?;
            domain_and_path(c)
        };
        if allowed && matches!(word.text, "http" | "https" | "ftp") && c.attempt(is_url).is_some() {
            return Some("");
        }
    }
    if c.i < state.no_email_before {
        return None;
    }
    c.skip_while(|t| matches!(t.ty, Ty::Word | Ty::Sym('.' | '-' | '_' | '+')));
    let end = c.i;
    if c.sym('@').is_some() && domain(c).is_some() {
        return Some("mailto:");
    }
    state.no_email_before = end;
    None
}

fn domain_and_path(c: &mut Cur) -> Option<()> {
    domain(c)?;
    path(c);
    Some(())
}

fn domain(c: &mut Cur) -> Option<()> {
    let part = |c: &mut Cur| {
        let start = c.i;
        c.skip_while(|t| matches!(t.ty, Ty::Word | Ty::Sym('-' | '_')));
        (c.i > start && c.toks[c.i - 1].ty == Ty::Word).then_some(())
    };
    part(c)?;
    let mut parts = 0;
    while c
        .attempt(|c| {
            c.sym('.')?;
            part(c)
        })
        .is_some()
    {
        parts += 1;
    }
    (parts > 0).then_some(())
}

fn is_trailing(ty: Ty) -> bool {
    matches!(ty, Ty::Sym('!' | '"' | '\'' | ')' | '*' | ',' | '.' | ':' | ';' | '?' | '_' | '~' | '<'))
}

/// Punctuation that belongs to the path only if more of the path follows it.
struct Trailing {
    start: usize,
    end: usize,
    parens: usize,
    brackets: usize,
}

/// Consumes as much as belongs to the path of a URL.
fn path(c: &mut Cur) {
    let (mut parens, mut brackets) = (0usize, 0usize);
    let mut open: Vec<Trailing> = Vec::new();
    // Punctuation known to end the path.
    let mut dead_end = None;
    loop {
        let start = c.i;
        match c.peek_ty() {
            None | Some(Ty::LineEnd | Ty::Spaces | Ty::Sym('<')) => {}
            Some(Ty::Sym('&')) => {
                c.advance();
                if entity_at_end(*c) {
                    c.i = start;
                } else {
                    continue;
                }
            }
            Some(Ty::Sym('(')) => {
                c.advance();
                parens += 1;
                continue;
            }
            Some(Ty::Sym(')')) => {
                if parens > 0 {
                    c.advance();
                    parens -= 1;
                    continue;
                }
            }
            Some(Ty::Sym('[')) => {
                c.advance();
                brackets += 1;
                continue;
            }
            Some(Ty::Sym(']')) => {
                if brackets > 0 {
                    c.advance();
                    brackets -= 1;
                    continue;
                }
            }
            Some(ty) if is_trailing(ty) => {
                if dead_end != Some(start) {
                    c.skip_while(|t| is_trailing(t.ty));
                    open.push(Trailing { start, end: c.i, parens, brackets });
                    continue;
                }
            }
            Some(_) => {
                c.advance();
                continue;
            }
        }
        // The path cannot go on here. Go back to the last punctuation after
        // which it did not, and otherwise try again with the brackets that
        // were open at that point.
        loop {
            let Some(t) = open.pop() else { return };
            if c.i > t.end {
                (parens, brackets) = (t.parens, t.brackets);
                break;
            }
            if !c.at_sym(']') {
                dead_end = Some(t.start);
            }
            c.i = t.start;
        }
    }
}

/// Whether a named entity follows and ends the link.
fn entity_at_end(mut c: Cur) -> bool {
    if c.word(|_| true).is_none() || c.sym(';').is_none() {
        return false;
    }
    c.skip_while(|t| is_trailing(t.ty));
    matches!(c.peek_ty(), None | Some(Ty::Spaces | Ty::LineEnd))
}
