//! A cursor over tokens with the primitive parsers of commonmark 0.3.1,
//! `Commonmark.TokParsers`. Copyright John MacFarlane (c) 2018. BSD-3-Clause,
//! see `licenses/commonmark-hs.txt`.
//!
//! Parsers return `None` or `false` on failure and may leave the cursor
//! anywhere; callers that go on after a failure restore a copy, usually with
//! [`Cur::attempt`].

use crate::tokens::{Pos, Tok, Ty};

/// Spaces standing for the rest of a partially consumed tab.
const TAB: &str = "        ";

#[derive(Debug, Clone, Copy)]
pub struct Cur<'t, 'a> {
    pub toks: &'t [Tok<'a>],
    pub i: usize,
    /// Columns already consumed from the current `Spaces` token.
    part: u32,
}

impl<'t, 'a> Cur<'t, 'a> {
    pub fn new(toks: &'t [Tok<'a>], i: usize) -> Self {
        Cur { toks, i, part: 0 }
    }

    pub fn peek(&self) -> Option<Tok<'a>> {
        let mut t = *self.toks.get(self.i)?;
        if self.part > 0 {
            let width = self.width(self.i);
            t.pos.col += self.part;
            t.text = if t.text.starts_with('\t') {
                &TAB[..width.saturating_sub(self.part) as usize]
            } else {
                &t.text[self.part as usize..]
            };
        }
        Some(t)
    }

    pub fn peek_ty(&self) -> Option<Ty> {
        self.toks.get(self.i).map(|t| t.ty)
    }

    pub fn at(&self, ty: Ty) -> bool {
        self.peek_ty() == Some(ty)
    }

    pub fn at_sym(&self, c: char) -> bool {
        self.at(Ty::Sym(c))
    }

    pub fn eof(&self) -> bool {
        self.i >= self.toks.len()
    }

    /// Whether the cursor is at a line ending or at the end of the tokens.
    pub fn at_line_end(&self) -> bool {
        matches!(self.peek_ty(), None | Some(Ty::LineEnd))
    }

    /// Current position; after the last token, the position it ends at.
    pub fn pos(&self) -> Pos {
        match self.toks.get(self.i) {
            Some(t) => Pos { col: t.pos.col + self.part, ..t.pos },
            None => self.toks.last().map_or(Pos { src: 0, line: 1, col: 1 }, Tok::end),
        }
    }

    pub fn advance(&mut self) {
        self.i += 1;
        self.part = 0;
    }

    pub fn next_tok(&mut self) -> Option<Tok<'a>> {
        let t = self.peek()?;
        self.advance();
        Some(t)
    }

    /// Runs a parser and restores the cursor if it fails.
    pub fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let saved = *self;
        let r = f(self);
        if r.is_none() {
            *self = saved;
        }
        r
    }

    pub fn eat(&mut self, ty: Ty) -> bool {
        let ok = self.at(ty);
        if ok {
            self.advance();
        }
        ok
    }

    /// Consumes the symbol `c` or fails.
    pub fn sym(&mut self, c: char) -> Option<()> {
        self.eat(Ty::Sym(c)).then_some(())
    }

    /// Consumes a word satisfying `f`.
    pub fn word(&mut self, f: impl FnOnce(&str) -> bool) -> Option<&'a str> {
        let t = self.toks.get(self.i)?;
        (t.ty == Ty::Word && f(t.text)).then(|| {
            self.advance();
            t.text
        })
    }

    pub fn skip_while(&mut self, f: impl Fn(&Tok<'a>) -> bool) {
        while self.toks.get(self.i).is_some_and(&f) {
            self.advance();
        }
    }

    pub fn count_sym(&mut self, c: char) -> usize {
        let start = self.i;
        self.skip_while(|t| t.is_sym(c));
        self.i - start
    }

    pub fn skip_spaces(&mut self) {
        self.skip_while(|t| t.ty == Ty::Spaces);
    }

    /// Skips spaces and line endings.
    pub fn skip_white(&mut self) {
        self.skip_while(Tok::is_white);
    }

    /// Consumes one or more spaces and line endings.
    pub fn white(&mut self) -> Option<()> {
        let start = self.i;
        self.skip_white();
        (self.i > start).then_some(())
    }

    /// Whether only spaces precede the next line ending (which must exist).
    pub fn at_blank_line(&self) -> bool {
        let mut c = *self;
        c.skip_spaces();
        c.at(Ty::LineEnd)
    }

    fn width(&self, i: usize) -> u32 {
        let t = &self.toks[i];
        let end = self.toks.get(i + 1).map_or_else(|| t.end(), |n| n.pos);
        end.col.saturating_sub(t.pos.col)
    }

    /// Consumes up to `n` columns of spaces, splitting tabs.
    pub fn gobble_up_to(&mut self, n: u32) -> u32 {
        let mut got = 0;
        while got < n && self.at(Ty::Spaces) {
            let left = self.width(self.i).saturating_sub(self.part);
            if left <= n - got {
                got += left;
                self.advance();
            } else {
                self.part += n - got;
                got = n;
            }
        }
        got
    }

    /// Consumes exactly `n` columns of spaces or nothing.
    pub fn gobble(&mut self, n: u32) -> Option<()> {
        self.attempt(|c| (c.gobble_up_to(n) == n).then_some(()))
    }

    pub fn nonindent(&mut self) {
        self.gobble_up_to(3);
    }
}
