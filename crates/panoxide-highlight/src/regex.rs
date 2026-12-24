//! A small backtracking regular-expression matcher for syntax definitions.
//!
//! Syntax rules only ever test "does this pattern match right here", with
//! look-around, back-references, subroutine calls and `%1` captures taken
//! from an earlier match. The accepted dialect, and the places where pandoc
//! deviates from PCRE, were determined by running pandoc:
//!
//! * the subject starts at the current position, so look-behind cannot see
//!   earlier text and `\b`, `^` hold at the very start;
//! * `\b` as the first thing in the pattern does look at the previous char;
//! * `\w`, `\s` and POSIX classes are Unicode aware, `\d` is ASCII only;
//! * named groups, conditionals, `\K`, `\Q..\E`, `\z`, `(?#` … are errors.

mod class;
mod exec;
mod parse;

use class::is_word;
use class::Set;
pub(crate) use class::{is_alnum, is_space};
use std::cell::Cell;

#[derive(Debug, Clone)]
pub(super) enum Node {
    Empty,
    Char(char, bool),
    Any,
    Set(Box<Set>),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat { node: Box<Node>, min: u32, max: Option<u32>, kind: Kind },
    Group(usize, Box<Node>),
    Look { behind: bool, negative: bool, node: Box<Node> },
    Atomic(Box<Node>),
    Bol,
    Eol,
    WordBoundary(bool),
    Backref(usize, bool),
    Captured(usize),
    Call(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Greedy,
    Lazy,
    Possessive,
}

#[derive(Debug)]
enum Inst {
    Char(char),
    /// Compared after case folding; the payload is already folded.
    CharFold(char),
    Any,
    Set(usize),
    /// Try the next instruction first, then the target.
    Split(usize),
    /// Try the target first, then the next instruction.
    SplitLazy(usize),
    Jump(usize),
    Save(usize),
    Bol,
    Eol,
    WordBoundary(bool),
    /// The body follows and ends with `Accept`; matching resumes at `next`.
    Look {
        behind: bool,
        negative: bool,
        next: usize,
    },
    Atomic {
        next: usize,
    },
    /// Repetition of a single-character matcher.
    Repeat {
        one: One,
        min: u32,
        max: u32,
        kind: Kind,
    },
    Backref(usize, bool),
    Captured(usize),
    Call(usize),
    Return,
    LoopStart(usize),
    /// Clears the "has iterated" register.
    LoopInit(usize),
    /// Goes on at `head` if the iteration, whose start is in `slot`, consumed
    /// something; `slot + 1` tells whether an earlier one did.
    LoopEnd {
        slot: usize,
        head: usize,
        capturing: bool,
    },
    Accept,
    Fail,
}

#[derive(Debug, Clone, Copy)]
enum One {
    Char(char),
    CharFold(char),
    Any,
    Set(usize),
}

#[derive(Debug)]
pub struct Regex {
    prog: Vec<Inst>,
    sets: Vec<Set>,
    groups: usize,
    /// Capture and loop registers.
    slots: usize,
    leading_boundary: bool,
    /// The `%N` used; all of them must be available.
    captured: Vec<usize>,
    /// ASCII characters a match can start with; `None` when it may be empty.
    first: Option<First>,
}

#[derive(Debug, Clone, Copy, Default)]
struct First {
    ascii: u128,
    other: bool,
}

/// Captured substrings of a match; index 0 is the whole match.
pub type Captures = Vec<Option<(usize, usize)>>;

impl Regex {
    /// Compiles `pattern`. With `dynamic`, `%N` stands for the N-th capture
    /// of the match that entered the current context. `ungreedy` swaps the
    /// meaning of `x*` and `x*?`. The error is the byte position of the
    /// top-level item that could not be parsed.
    pub fn new(pattern: &str, ignore_case: bool, ungreedy: bool, dynamic: bool) -> Result<Self, usize> {
        let parsed = parse::parse(pattern, ignore_case, ungreedy, dynamic)?;
        Compiler::compile(parsed, pattern.starts_with("\\b")).ok_or(0)
    }

    /// Matches at the start of `text`; `prev` is the character before it and
    /// `captured` the captures available to `%N`. The steps taken are
    /// subtracted from `budget`; a match that would exceed it fails.
    pub fn match_at(
        &self,
        text: &str,
        prev: Option<char>,
        captured: &[Option<String>],
        budget: &Cell<usize>,
    ) -> Option<Captures> {
        if budget.get() == 0 || self.captured.iter().any(|&i| i == 0 || !matches!(captured.get(i), Some(Some(_)))) {
            return None;
        }
        if let Some(first) = &self.first {
            match text.as_bytes().first() {
                None => return None,
                Some(&b) if b < 128 => {
                    if first.ascii >> b & 1 == 0 {
                        return None;
                    }
                }
                Some(_) if !first.other => return None,
                Some(_) => {}
            }
        }
        if self.leading_boundary {
            let before = prev.is_some_and(is_word);
            if before == text.chars().next().is_some_and(is_word) {
                return None;
            }
        }
        exec::run(self, text, captured, budget)
    }
}

struct Compiler {
    prog: Vec<Inst>,
    sets: Vec<Set>,
    slots: usize,
    /// Calls to patch: (instruction, group).
    calls: Vec<(usize, usize)>,
}

const MAX_PROGRAM: usize = 60_000;

impl Compiler {
    fn compile(parsed: parse::Parsed, leading_boundary: bool) -> Option<Regex> {
        let mut c = Compiler { prog: Vec::new(), sets: Vec::new(), slots: 2 * (parsed.groups + 1), calls: Vec::new() };
        c.node(&parsed.node)?;
        c.prog.push(Inst::Accept);
        // Subroutine bodies, one per called group.
        let mut entry: Vec<Option<usize>> = vec![None; parsed.groups + 1];
        let mut done = 0;
        while done < c.calls.len() {
            let (at, group) = c.calls[done];
            done += 1;
            let target = match entry.get(group).copied().flatten() {
                Some(t) => t,
                None => match find_group(&parsed.node, group) {
                    None => {
                        c.prog[at] = Inst::Fail;
                        continue;
                    }
                    Some(body) => {
                        let t = c.prog.len();
                        entry[group] = Some(t);
                        c.node(body)?;
                        c.prog.push(Inst::Return);
                        t
                    }
                },
            };
            c.prog[at] = Inst::Call(target);
        }
        let mut f = First::default();
        let nullable = first_of(&parsed.node, &mut f);
        Some(Regex {
            first: (!nullable).then_some(f),
            captured: c.prog.iter().filter_map(|i| if let Inst::Captured(n) = i { Some(*n) } else { None }).collect(),
            prog: c.prog,
            sets: c.sets,
            groups: parsed.groups,
            slots: c.slots,
            leading_boundary,
        })
    }

    fn one(&mut self, n: &Node) -> Option<One> {
        Some(match n {
            Node::Char(c, false) => One::Char(*c),
            Node::Char(c, true) => One::CharFold(class::fold(*c)),
            Node::Any => One::Any,
            Node::Set(s) => {
                self.sets.push((**s).clone());
                One::Set(self.sets.len() - 1)
            }
            _ => return None,
        })
    }

    fn node(&mut self, n: &Node) -> Option<()> {
        if self.prog.len() > MAX_PROGRAM {
            return None;
        }
        match n {
            Node::Empty => {}
            Node::Char(..) | Node::Any | Node::Set(_) => {
                let inst = match self.one(n)? {
                    One::Char(c) => Inst::Char(c),
                    One::CharFold(c) => Inst::CharFold(c),
                    One::Any => Inst::Any,
                    One::Set(s) => Inst::Set(s),
                };
                self.prog.push(inst);
            }
            Node::Concat(v) => {
                for x in v {
                    self.node(x)?;
                }
            }
            Node::Alt(v) => {
                let mut ends = Vec::new();
                for (i, x) in v.iter().enumerate() {
                    if i + 1 == v.len() {
                        self.node(x)?;
                        break;
                    }
                    let split = self.push(Inst::Fail);
                    self.node(x)?;
                    ends.push(self.push(Inst::Fail));
                    self.prog[split] = Inst::Split(self.prog.len());
                }
                for e in ends {
                    self.prog[e] = Inst::Jump(self.prog.len());
                }
            }
            Node::Group(i, x) => {
                self.prog.push(Inst::Save(2 * i));
                self.node(x)?;
                self.prog.push(Inst::Save(2 * i + 1));
            }
            Node::Look { behind, negative, node } => {
                let at = self.push(Inst::Fail);
                self.node(node)?;
                self.prog.push(Inst::Accept);
                self.prog[at] = Inst::Look { behind: *behind, negative: *negative, next: self.prog.len() };
            }
            Node::Atomic(x) => self.atomic(x)?,
            Node::Bol => self.prog.push(Inst::Bol),
            Node::Eol => self.prog.push(Inst::Eol),
            Node::WordBoundary(yes) => self.prog.push(Inst::WordBoundary(*yes)),
            Node::Backref(i, icase) => self.prog.push(Inst::Backref(*i, *icase)),
            Node::Captured(i) => self.prog.push(Inst::Captured(*i)),
            Node::Call(g) => {
                let at = self.push(Inst::Fail);
                self.calls.push((at, *g));
            }
            Node::Repeat { node, min, max, kind } => self.repeat(node, *min, *max, *kind)?,
        }
        Some(())
    }

    fn push(&mut self, i: Inst) -> usize {
        self.prog.push(i);
        self.prog.len() - 1
    }

    fn atomic(&mut self, x: &Node) -> Option<()> {
        let at = self.push(Inst::Fail);
        self.node(x)?;
        self.prog.push(Inst::Accept);
        self.prog[at] = Inst::Atomic { next: self.prog.len() };
        Some(())
    }

    fn repeat(&mut self, x: &Node, min: u32, max: Option<u32>, kind: Kind) -> Option<()> {
        if let Some(one) = self.one(x) {
            self.prog.push(Inst::Repeat { one, min, max: max.unwrap_or(u32::MAX), kind });
            return Some(());
        }
        if kind == Kind::Possessive {
            let greedy = Node::Repeat { node: Box::new(x.clone()), min, max, kind: Kind::Greedy };
            return self.atomic(&greedy);
        }
        let split = |to| if kind == Kind::Lazy { Inst::SplitLazy(to) } else { Inst::Split(to) };
        match max {
            None => {
                let slot = self.slots;
                self.slots += 2;
                self.prog.push(Inst::LoopInit(slot + 1));
                // `x+` enters the body without a choice.
                let enter = (min > 0).then(|| self.push(Inst::Fail));
                let head = self.push(Inst::Fail);
                if let Some(e) = enter {
                    self.prog[e] = Inst::Jump(self.prog.len());
                }
                self.prog.push(Inst::LoopStart(slot));
                self.node(x)?;
                let capturing = matches!(x, Node::Group(..));
                self.prog.push(Inst::LoopEnd { slot, head, capturing });
                self.prog[head] = split(self.prog.len());
            }
            Some(max) => {
                for _ in 0..min {
                    self.node(x)?;
                }
                let mut splits = Vec::new();
                for _ in min..max {
                    splits.push(self.push(Inst::Fail));
                    self.node(x)?;
                }
                for s in splits {
                    self.prog[s] = split(self.prog.len());
                }
            }
        }
        Some(())
    }
}

fn find_group(n: &Node, group: usize) -> Option<&Node> {
    if group == 0 {
        return Some(n);
    }
    match n {
        Node::Group(i, _) if *i == group => Some(n),
        Node::Group(_, x) | Node::Atomic(x) => find_group(x, group),
        Node::Look { node, .. } | Node::Repeat { node, .. } => find_group(node, group),
        Node::Concat(v) | Node::Alt(v) => v.iter().find_map(|x| find_group(x, group)),
        _ => None,
    }
}

/// Adds the characters `n` can start with to `f`; true if `n` may match
/// without consuming anything.
fn first_of(n: &Node, f: &mut First) -> bool {
    let all = First { ascii: u128::MAX, other: true };
    match n {
        Node::Empty | Node::Bol | Node::Eol | Node::WordBoundary(_) => true,
        Node::Look { .. } => true,
        Node::Char(c, icase) => {
            for b in 0..128u8 {
                let x = b as char;
                if x == *c || *icase && class::fold(x) == class::fold(*c) {
                    f.ascii |= 1 << b;
                }
            }
            f.other |= !c.is_ascii() || *icase;
            false
        }
        Node::Any => {
            *f = all;
            false
        }
        Node::Set(s) => {
            f.ascii |= s.ascii();
            f.other = true;
            false
        }
        Node::Concat(v) => v.iter().all(|x| first_of(x, f)),
        Node::Alt(v) => v.iter().fold(false, |e, x| first_of(x, f) | e),
        Node::Repeat { node, min, max, .. } => {
            if *max == Some(0) {
                return true;
            }
            first_of(node, f) | (*min == 0)
        }
        Node::Group(_, x) | Node::Atomic(x) => first_of(x, f),
        Node::Backref(..) | Node::Captured(_) | Node::Call(_) => {
            *f = all;
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m<'a>(p: &str, s: &'a str) -> Option<&'a str> {
        let c = Regex::new(p, false, false, false).unwrap().match_at(s, None, &[], &Cell::new(1_000_000))?;
        Some(&s[..c[0].unwrap().1])
    }

    #[test]
    fn backtracking() {
        assert_eq!(m("(a|ab)(c|bcd)(d*)", "abcd"), Some("abcd"));
        assert_eq!(m("(a*)*b", "aab"), Some("aab"));
        assert_eq!(m("a*+a", "aaa"), None);
        assert_eq!(m("(?>a+)b", "aab"), Some("aab"));
        assert_eq!(m(r"\((?:[^()]|(?R))*\)", "(b(c)d)e"), Some("(b(c)d)"));
        assert_eq!(m(r"(a|(b))*c\2", "bacb"), Some("bacb"));
        assert_eq!(m("aab(?<=a+b)c", "aabc"), Some("aabc"));
        assert_eq!(m(".+?c", "abcbc"), Some("abc"));
    }

    #[test]
    fn exponential_patterns_give_up() {
        let s = "a".repeat(200);
        assert_eq!(m("(?:a|a)*b", &s), None);
        assert_eq!(m("(?0)a", &s), None);
    }

    #[test]
    fn errors_report_the_top_level_item() {
        for (p, at) in [("a|\\q", 2), ("ab(a\\q)c", 2), ("a{2}{3}", 4), ("a++*", 3), ("[^]", 0), ("éé\\q", 4)] {
            assert_eq!(Regex::new(p, false, false, false).unwrap_err(), at, "{p}");
        }
    }
}
