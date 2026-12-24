//! A small text cursor with parsec-like backtracking.
//!
//! A parser is a function `Fn(&mut P<S>) -> R<T>`. When it fails, `pos` stays
//! where the failure happened, so "failed after consuming input" is simply
//! `pos` having moved. [`P::attempt`] undoes that, [`P::opt`] and [`P::many`]
//! accept only failures that consumed nothing.

pub struct Fail;
pub type R<T> = Result<T, Fail>;

pub struct P<'a, S> {
    pub s: &'a str,
    pub pos: usize,
    pub st: S,
}

impl<'a, S> P<'a, S> {
    pub fn new(s: &'a str, st: S) -> Self {
        P { s, pos: 0, st }
    }

    pub fn rest(&self) -> &'a str {
        &self.s[self.pos..]
    }

    pub fn at_end(&self) -> bool {
        self.pos >= self.s.len()
    }

    pub fn peek(&self) -> Option<char> {
        match self.s.as_bytes().get(self.pos) {
            Some(b) if b.is_ascii() => Some(*b as char),
            Some(_) => self.rest().chars().next(),
            None => None,
        }
    }

    /// The character before the cursor.
    pub fn prev(&self) -> Option<char> {
        self.s[..self.pos].chars().next_back()
    }

    pub fn looking_at(&self, lit: &str) -> bool {
        self.s.as_bytes()[self.pos..].starts_with(lit.as_bytes())
    }

    pub fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    /// Skips `lit` if the input continues with it.
    pub fn eat(&mut self, lit: &str) -> bool {
        let ok = self.looking_at(lit);
        if ok {
            self.pos += lit.len();
        }
        ok
    }

    pub fn eat_if(&mut self, f: impl Fn(char) -> bool) -> Option<char> {
        let c = self.peek().filter(|c| f(*c))?;
        self.pos += c.len_utf8();
        Some(c)
    }

    pub fn take_while(&mut self, f: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let n = rest.find(|c| !f(c)).unwrap_or(rest.len());
        self.pos += n;
        &rest[..n]
    }

    /// Skips spaces and tabs.
    pub fn skip_spaces(&mut self) -> usize {
        self.take_while(|c| c == ' ' || c == '\t').len()
    }

    /// The rest of the current line without its line ending, which is skipped.
    pub fn line(&mut self) -> &'a str {
        let l = self.take_while(|c| c != '\n');
        self.eat("\n");
        l
    }

    /// Skips a line consisting only of spaces and tabs. The end of the input
    /// does not count as a line.
    pub fn blank_line(&mut self) -> bool {
        let start = self.pos;
        self.skip_spaces();
        let ok = self.eat("\n");
        if !ok {
            self.pos = start;
        }
        ok
    }

    pub fn blank_lines(&mut self) -> usize {
        let mut n = 0;
        while self.blank_line() {
            n += 1;
        }
        n
    }

    /// Text up to the next `end`, which is skipped too. Leaves the cursor in
    /// place when there is none.
    pub fn until(&mut self, end: &str) -> Option<&'a str> {
        let rest = self.rest();
        let n = rest.find(end)?;
        self.pos += n + end.len();
        Some(&rest[..n])
    }

}

impl<S: Clone> P<'_, S> {
    /// Runs `f`; a failure leaves neither input consumed nor state changed.
    pub fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let (pos, st) = (self.pos, self.st.clone());
        let r = f(self);
        if r.is_err() {
            self.pos = pos;
            self.st = st;
        }
        r
    }

    /// Whether `f` succeeds here; never moves the cursor.
    pub fn check<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> bool {
        let (pos, st) = (self.pos, self.st.clone());
        let ok = f(self).is_ok();
        self.pos = pos;
        self.st = st;
        ok
    }
}

/// `Err(Fail)` unless the condition holds.
pub fn guard(cond: bool) -> R<()> {
    if cond {
        Ok(())
    } else {
        Err(Fail)
    }
}
