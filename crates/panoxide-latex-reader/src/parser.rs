//! Parser state: the token stack with macro expansion, backtracking and
//! scoping.
//!
//! The remaining input is a stack of tokens (next token last), so macro
//! expansion pushes its result in place. Every change made while a mark is
//! outstanding is journaled and can be undone.

use crate::macros::Macro;
use crate::token::{Kind, Tok};
use panoxide_core::ast::{Block, Inline, Meta};
use panoxide_core::{ext, Env, Error, ReaderOptions};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Nested groups, environments and arguments beyond this depth are an error.
const MAX_DEPTH: u32 = 4000;
/// Macro results nested deeper than this are taken for an endless loop.
pub(crate) const MAX_EXPANSION_DEPTH: u16 = 10_000;

#[derive(Debug)]
pub(crate) enum Fail {
    /// The input does not match here; the caller may try something else.
    Parse,
    /// Aborts the conversion.
    Fatal(Error),
}

pub(crate) type R<T> = Result<T, Fail>;

/// The short form of a caption, if given, and the caption.
pub(crate) type ShortAndLong = (Option<Vec<Inline>>, Vec<Inline>);

enum Change {
    Pop(Tok),
    Push(u32),
    Macro(Rc<str>, Option<Rc<Macro>>),
    ScopePush,
    ScopePop(Scoped),
    ScopeOld(usize, Option<Rc<Macro>>),
    Label(String, Option<Rc<[Inline]>>),
    Meta(String, Option<panoxide_core::ast::MetaValue>),
}

/// A definition local to the current group and what it replaced.
struct Scoped {
    name: Rc<str>,
    old: Option<Rc<Macro>>,
}

pub(crate) struct Mark {
    journal: usize,
    pub captured: usize,
    state: State,
    warnings: usize,
}

/// Small parser state that is saved and restored as a whole.
#[derive(Clone, Default)]
pub(crate) struct State {
    pub in_math: bool,
    /// Inside an optional argument: `]` ends it.
    pub in_bracket: bool,
    /// Inside typewriter text: no ligatures or quotes.
    pub in_tt: bool,
    pub in_list_item: bool,
    pub quote: Quote,
    /// Inside a table cell, where `\\` is no line break.
    pub in_cell: bool,
    /// Innermost `\enquote`: whether it used double quotes.
    pub enquote_double: bool,
    /// Number of the footnote being read.
    pub in_note: Option<i64>,
    pub header_nums: [i64; 7],
    pub figure_num: i64,
    pub table_num: i64,
    pub note_num: i64,
    pub has_chapters: bool,
    pub caption: Option<Rc<ShortAndLong>>,
    pub last_label: Option<Rc<str>>,
    pub lang: Option<Rc<str>>,
    /// Included files being read, with the number of tokens after each.
    pub open_files: Rc<Vec<(String, usize)>>,
    /// Inside a figure: labels name the figure.
    pub in_figure: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Quote {
    #[default]
    None,
    /// `` `...' ``
    Single,
    /// ``` ``...'' ```
    Double,
    /// `‘...’`
    CurlySingle,
    /// `“...”`
    CurlyDouble,
    /// ``` "`..."' ```
    Babel,
}

impl Quote {
    pub fn is_double(self) -> bool {
        !matches!(self, Quote::None | Quote::Single | Quote::CurlySingle)
    }
}

pub(crate) struct P<'e> {
    stack: Vec<Tok>,
    journal: Vec<Change>,
    marks: u32,
    macros: Rc<HashMap<Rc<str>, Rc<Macro>>>,
    scope: Vec<Scoped>,
    pub groups: u32,
    pub opts: &'e ReaderOptions,
    pub env: &'e mut Env,
    pub st: State,
    /// Expand macros when fetching tokens.
    pub expand: bool,
    pub captured: Vec<Tok>,
    capturing: u32,
    depth: u32,
    /// Nesting at which parsing is given up.
    pub max_depth: u32,
    /// Position of the furthest token seen, for error messages.
    pub furthest: (u32, u32),
    /// Set when parsing ran into the end of the input.
    pub hit_eof: bool,
    /// Whether the last failed environment could be read up to something other
    /// than its end.
    pub missing_end: bool,
    /// Where the last failure was if it lets an environment starting there be
    /// skipped: an argument with an empty line, or an item inside of a quote.
    pub soft: Option<usize>,
    /// A definition or `$` outside of groups could not be read. In a package
    /// that is an error of the document.
    pub broken: bool,
    /// Whether `\let` has given a new name to a command that is not a macro.
    pub renamed: bool,
    /// Groups (by the number of tokens left) that are not closed before the
    /// end of the input.
    pub open_groups: HashSet<usize>,
    /// Where environments begin that are known to have no end, found while
    /// looking for the end of a table cell.
    pub open_environments: HashSet<usize>,
    /// No `]` follows when at most this many tokens are left.
    pub no_bracket: usize,
    /// Environments that could not be parsed in any way.
    pub failed_environments: HashSet<(usize, u32, u32, bool)>,
    /// The contents of the last failed environment ended early in a way that
    /// pandoc does not recover from, such as at an `\item`.
    pub cut_short: bool,
    pub labels: HashMap<String, Rc<[Inline]>>,
    pub meta: Meta,
    pub toggles: HashMap<String, bool>,
    pub theorems: HashMap<String, crate::theorem::Theorem>,
    pub theorem_style: crate::theorem::Style,
    /// Texts of `\footnotetext` by number.
    pub notes: HashMap<String, Vec<Block>>,
    pub files: HashMap<String, String>,
    pub title_exclusions: HashSet<String>,
    pub raw_tex: bool,
    pub smart: bool,
    pub macros_on: bool,
    pub lhs: bool,
    pub ended: bool,
}

impl<'e> P<'e> {
    pub fn new(mut toks: Vec<Tok>, opts: &'e ReaderOptions, env: &'e mut Env) -> Self {
        toks.reverse();
        P {
            stack: toks,
            journal: Vec::new(),
            marks: 0,
            macros: Rc::default(),
            scope: Vec::new(),
            groups: 0,
            opts,
            env,
            st: State::default(),
            expand: true,
            captured: Vec::new(),
            capturing: 0,
            depth: 0,
            max_depth: MAX_DEPTH,
            furthest: (1, 1),
            hit_eof: false,
            missing_end: false,
            soft: None,
            broken: false,
            renamed: false,
            open_groups: HashSet::new(),
            open_environments: HashSet::new(),
            no_bracket: 0,
            failed_environments: HashSet::new(),
            cut_short: false,
            labels: HashMap::new(),
            meta: Meta::new(),
            toggles: HashMap::new(),
            theorems: HashMap::new(),
            theorem_style: crate::theorem::Style::Plain,
            notes: HashMap::new(),
            files: HashMap::new(),
            title_exclusions: HashSet::new(),
            raw_tex: opts.has(ext::RAW_TEX),
            smart: opts.has(ext::SMART),
            macros_on: opts.has(ext::LATEX_MACROS),
            lhs: opts.has(ext::LITERATE_HASKELL),
            ended: false,
        }
    }

    // ------------------------------------------------------------ backtracking

    fn log(&mut self, c: Change) {
        if self.marks > 0 {
            self.journal.push(c);
        }
    }

    pub fn mark(&mut self) -> Mark {
        self.marks += 1;
        Mark {
            journal: self.journal.len(),
            captured: self.captured.len(),
            state: self.st.clone(),
            warnings: self.env.warnings.len(),
        }
    }

    pub fn commit(&mut self, _m: Mark) {
        self.marks -= 1;
        if self.marks == 0 {
            self.journal.clear();
        }
    }

    pub fn reset(&mut self, m: Mark) {
        while self.journal.len() > m.journal {
            match self.journal.pop().unwrap() {
                Change::Pop(t) => self.stack.push(t),
                Change::Push(n) => self.stack.truncate(self.stack.len() - n as usize),
                Change::Macro(name, old) => match old {
                    Some(o) => {
                        Rc::make_mut(&mut self.macros).insert(name, o);
                    }
                    None => {
                        Rc::make_mut(&mut self.macros).remove(&name);
                    }
                },
                Change::ScopePush => {
                    self.scope.pop();
                }
                Change::ScopePop(s) => self.scope.push(s),
                Change::ScopeOld(i, old) => self.scope[i].old = old,
                Change::Meta(k, old) => {
                    match old {
                        Some(v) => self.meta.insert(k, v),
                        None => self.meta.remove(&k),
                    };
                }
                Change::Label(k, old) => match old {
                    Some(o) => {
                        self.labels.insert(k, o);
                    }
                    None => {
                        self.labels.remove(&k);
                    }
                },
            }
        }
        self.captured.truncate(m.captured);
        self.env.warnings.truncate(m.warnings);
        self.st = m.state;
        self.marks -= 1;
        if self.marks == 0 {
            self.journal.clear();
        }
    }

    /// Runs `f`; on failure restores the state and returns `None`.
    pub fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<Option<T>> {
        let m = self.mark();
        let (expand, depth, groups) = (self.expand, self.depth, self.groups);
        match f(self) {
            Ok(v) => {
                self.commit(m);
                Ok(Some(v))
            }
            Err(Fail::Parse) => {
                (self.expand, self.depth, self.groups) = (expand, depth, groups);
                self.reset(m);
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    pub fn fail<T>(&self) -> R<T> {
        Err(Fail::Parse)
    }

    /// Limits recursion.
    pub fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        if self.depth >= self.max_depth {
            return Err(Fail::Fatal(Error::Parse("nesting too deep".into())));
        }
        self.depth += 1;
        let r = f(self);
        self.depth -= 1;
        r
    }

    // ------------------------------------------------------------ token stack

    pub fn raw_top(&self) -> Option<&Tok> {
        self.stack.last().filter(|t| t.kind != Kind::End)
    }

    /// Whether the end of a separately parsed part has been reached.
    pub fn at_end_mark(&self) -> bool {
        self.stack.last().is_some_and(|t| t.kind == Kind::End)
    }

    /// Drops the rest of a separately parsed part and its end mark.
    pub fn drop_part(&mut self) {
        while self.raw_pop().is_some() {}
        if let Some(t) = self.stack.pop() {
            self.log(Change::Pop(t));
        }
    }

    /// The `n`th token from the top, without expansion.
    pub fn raw_nth(&self, n: usize) -> Option<&Tok> {
        self.stack.len().checked_sub(n + 1).map(|i| &self.stack[i]).filter(|t| t.kind != Kind::End)
    }

    pub fn raw_pop(&mut self) -> Option<Tok> {
        if self.at_end_mark() {
            return None;
        }
        let t = self.stack.pop()?;
        if self.marks > 0 {
            self.journal.push(Change::Pop(t.clone()));
        }
        Some(t)
    }

    pub fn remaining(&self) -> usize {
        self.stack.len()
    }

    pub fn push_back(&mut self, t: Tok) {
        self.stack.push(t);
        self.log(Change::Push(1));
    }

    /// Puts tokens in front of the remaining input.
    pub fn push_all(&mut self, toks: impl DoubleEndedIterator<Item = Tok>) {
        let before = self.stack.len();
        self.stack.extend(toks.rev());
        let n = self.stack.len() - before;
        self.log(Change::Push(n as u32));
    }

    pub fn peek(&mut self) -> R<Option<&Tok>> {
        if self.expand && self.stack.last().is_some_and(|t| t.kind == Kind::Ctrl && !t.noexpand) {
            self.expand_top()?;
        }
        if self.stack.is_empty() {
            self.hit_eof = true;
        }
        Ok(self.raw_top())
    }

    pub fn next(&mut self) -> R<Option<Tok>> {
        self.peek()?;
        let t = self.raw_pop();
        if let Some(t) = &t {
            self.furthest = (t.line, t.col);
            if self.capturing > 0 {
                self.captured.push(t.clone());
            }
        }
        Ok(t)
    }

    /// Replaces the tokens consumed since the capture began at `from`.
    pub fn capture<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<(T, Vec<Tok>)> {
        let from = self.captured.len();
        self.capturing += 1;
        let r = f(self);
        self.capturing -= 1;
        let v = r?;
        let toks = if self.capturing == 0 { self.captured.split_off(from) } else { self.captured[from..].to_vec() };
        Ok((v, toks))
    }

    pub fn peek_sym(&mut self, c: char) -> R<bool> {
        Ok(self.peek()?.is_some_and(|t| t.is_sym(c)))
    }

    pub fn eat_sym(&mut self, c: char) -> R<bool> {
        if self.peek_sym(c)? {
            self.next()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn expect_sym(&mut self, c: char) -> R<()> {
        if self.eat_sym(c)? {
            Ok(())
        } else {
            self.note_position()?;
            self.fail()
        }
    }

    pub fn note_position(&mut self) -> R<()> {
        self.soft = None;
        if let Some((l, c)) = self.peek()?.map(|t| (t.line, t.col)) {
            self.furthest = (l, c);
        }
        Ok(())
    }

    /// Skips blanks on the current line.
    pub fn skip_spaces(&mut self) -> R<()> {
        while self.peek()?.is_some_and(|t| t.kind == Kind::Spaces) {
            self.next()?;
        }
        Ok(())
    }

    /// Skips blanks, comments and line breaks, but no blank line.
    pub fn skip_ws(&mut self) -> R<()> {
        let mut newline = false;
        loop {
            match self.peek()?.map(|t| t.kind) {
                Some(Kind::Spaces | Kind::Comment) => {}
                Some(Kind::Newline) if !newline || !self.at_blank_line() => newline = true,
                _ => return Ok(()),
            }
            if newline && self.at_blank_line() {
                return Ok(());
            }
            self.next()?;
        }
    }

    /// Skips all blanks, comments and line breaks.
    pub fn skip_all_ws(&mut self) -> R<()> {
        while self.peek()?.is_some_and(Tok::is_blank) {
            self.next()?;
        }
        Ok(())
    }

    /// The next token is a line break followed by a blank line.
    pub fn at_blank_line(&self) -> bool {
        if self.raw_top().is_none_or(|t| t.kind != Kind::Newline) {
            return false;
        }
        let mut n = 1;
        while self.raw_nth(n).is_some_and(|t| t.kind == Kind::Spaces) {
            n += 1;
        }
        self.raw_nth(n).is_some_and(|t| t.kind == Kind::Newline)
    }

    // ------------------------------------------------------------ macros and groups

    pub fn get_macro(&self, name: &str) -> Option<&Rc<Macro>> {
        self.macros.get(name)
    }

    pub fn has_macro(&self, name: &str) -> bool {
        self.macros.contains_key(name)
    }

    fn put_macro(&mut self, name: Rc<str>, new: Option<Rc<Macro>>) -> Option<Rc<Macro>> {
        let old = match new {
            Some(m) => Rc::make_mut(&mut self.macros).insert(name.clone(), m),
            None => Rc::make_mut(&mut self.macros).remove(&name),
        };
        if self.marks > 0 {
            self.journal.push(Change::Macro(name, old.clone()));
        }
        old
    }

    pub fn define(&mut self, name: &str, mut m: Macro, global: bool) {
        crate::macros::separate_words(&mut m.body);
        self.define_rc(name, Rc::new(m), global);
    }

    pub fn define_rc(&mut self, name: &str, m: Rc<Macro>, global: bool) {
        let name: Rc<str> = Rc::from(name);
        let old = self.put_macro(name.clone(), Some(m.clone()));
        if self.groups == 0 {
            return;
        }
        if global {
            for i in 0..self.scope.len() {
                if self.scope[i].name == name {
                    let prev = self.scope[i].old.replace(m.clone());
                    self.log(Change::ScopeOld(i, prev));
                }
            }
        } else {
            self.scope.push(Scoped { name, old });
            self.log(Change::ScopePush);
        }
    }

    /// Runs `f` in a TeX group: local definitions end with it.
    pub fn group<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let start = self.scope.len();
        self.groups += 1;
        let r = self.nested(f)?;
        self.groups -= 1;
        self.end_scope(start);
        Ok(r)
    }

    /// The number of definitions to undo; an argument for `end_scope`.
    pub fn scope_len(&self) -> usize {
        self.scope.len()
    }

    /// Undoes the definitions made since `scope_len` was `start`.
    pub fn end_scope(&mut self, start: usize) {
        while self.scope.len() > start {
            let s = self.scope.pop().unwrap();
            self.put_macro(s.name.clone(), s.old.clone());
            self.log(Change::ScopePop(s));
        }
    }

    /// Metadata to be changed; the old value is kept for backtracking.
    pub fn meta_mut(&mut self, key: &str) -> &mut Meta {
        if self.marks > 0 {
            let old = self.meta.get(key).cloned();
            self.journal.push(Change::Meta(key.to_string(), old));
        }
        &mut self.meta
    }

    pub fn set_label(&mut self, key: &str, value: Vec<Inline>) {
        let old = self.labels.insert(key.to_string(), Rc::from(value));
        self.log(Change::Label(key.to_string(), old));
    }

    pub fn set_macros(&mut self, m: Rc<HashMap<Rc<str>, Rc<Macro>>>) {
        self.macros = m;
    }

    pub fn take_macros(&mut self) -> Rc<HashMap<Rc<str>, Rc<Macro>>> {
        std::mem::take(&mut self.macros)
    }

    /// The lowest `n` tokens of the stack, that is the end of the input.
    pub fn stack_from_bottom(&self, n: usize) -> impl Iterator<Item = &Tok> {
        self.stack[..n.min(self.stack.len())].iter()
    }
}
