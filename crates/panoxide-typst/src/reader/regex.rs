//! POSIX-style regular expressions as provided by typst-hs.
//!
//! Pattern preprocessing is ported from typst-hs 0.12 (module `Typst.Regex`).
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.
//!
//! Matching is leftmost-longest: an "all matches" automaton finds the end of
//! the longest match and the ordinary engine then fills in the groups.

use super::value::{fail, Res};
use regex_automata::hybrid::dfa::{Cache, DFA};
use regex_automata::util::syntax;
use regex_automata::{Anchored, Input, MatchKind};
use std::cell::RefCell;
use std::rc::Rc;

pub struct Re {
    /// The pattern after preprocessing; it identifies the expression.
    pub source: Rc<str>,
    finder: regex::Regex,
    whole: regex::Regex,
    longest: DFA,
    cache: RefCell<Cache>,
}

impl std::fmt::Debug for Re {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "/{}/", self.source)
    }
}

impl PartialEq for Re {
    fn eq(&self, other: &Re) -> bool {
        self.source == other.source
    }
}

/// Byte ranges of the match and its groups.
pub struct Match {
    pub start: usize,
    pub end: usize,
    pub groups: Vec<Option<(usize, usize)>>,
}

impl Re {
    pub fn new(pattern: &str) -> Res<Re> {
        let (insensitive, pattern) = match pattern.strip_prefix("(?i)") {
            Some(p) => (true, p),
            None => (false, pattern),
        };
        let source = preprocess(pattern);
        let translated = Translator { src: source.chars().collect(), pos: 0 }.run()?;
        let flags = if insensitive { "(?mi)" } else { "(?m)" };
        let build = |p: &str| match regex::Regex::new(p) {
            Ok(r) => Ok(r),
            Err(e) => fail(format!("invalid regular expression: {e}")),
        };
        let finder = build(&format!("{flags}{translated}"))?;
        let whole = build(&format!("{flags}\\A(?:{translated})\\z"))?;
        let longest = DFA::builder()
            .configure(DFA::config().match_kind(MatchKind::All))
            .syntax(syntax::Config::new().multi_line(true).case_insensitive(insensitive))
            .build(&translated);
        let longest = match longest {
            Ok(d) => d,
            Err(e) => return fail(format!("invalid regular expression: {e}")),
        };
        let cache = RefCell::new(longest.create_cache());
        Ok(Re { source: source.into(), finder, whole, longest, cache })
    }

    /// Matches `s` literally.
    pub fn literal(s: &str) -> Res<Re> {
        if s.is_empty() {
            return Re::new(".{0,0}");
        }
        let mut p = String::with_capacity(s.len());
        for c in s.chars() {
            if ".*?+(){}[]|\\^$".contains(c) {
                p.push('\\');
            }
            p.push(c);
        }
        Re::new(&p)
    }

    pub fn is_match(&self, s: &str) -> bool {
        self.finder.is_match(s)
    }

    /// The first match starting at or after byte `from`.
    pub fn find_at(&self, s: &str, from: usize) -> Option<Match> {
        let start = self.finder.find_at(s, from)?.start();
        let input = Input::new(s).range(start..).anchored(Anchored::Yes);
        let end = self.longest.try_search_fwd(&mut self.cache.borrow_mut(), &input).ok()??.offset();
        let groups = if self.whole.captures_len() > 1 {
            match self.whole.captures(&s[start..end]) {
                Some(c) => c.iter().skip(1).map(|g| g.map(|g| (start + g.start(), start + g.end()))).collect(),
                // Anchors looking outside of the match: fall back to the ordinary groups.
                None => {
                    let c = self.finder.captures_at(s, from)?;
                    c.iter().skip(1).map(|g| g.map(|g| (g.start(), g.end()))).collect()
                }
            }
        } else {
            Vec::new()
        };
        Some(Match { start, end, groups })
    }

    /// All matches; an empty match may directly follow a nonempty one.
    pub fn find_all(&self, s: &str) -> Vec<Match> {
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(m) = self.find_at(s, from) {
            from = m.end;
            let empty = m.start == m.end;
            out.push(m);
            if empty {
                match s[from..].chars().next() {
                    Some(c) => from += c.len_utf8(),
                    None => break,
                }
            }
        }
        out
    }
}

/// Rewrites Perl classes and the `?` and `+` operators to POSIX syntax.
fn preprocess(p: &str) -> String {
    let cs: Vec<char> = p.chars().collect();
    let mut out = String::with_capacity(p.len());
    let mut in_class = false;
    let mut i = 0;
    while i < cs.len() {
        let rest = &cs[i + 1..];
        match cs[i] {
            ']' if in_class => {
                out.push(']');
                in_class = false;
            }
            '[' if !in_class => {
                out.push('[');
                in_class = true;
                let (text, skip) = match rest {
                    ['^', ']', ..] => ("^]", 2),
                    ['^', '\\', ']', ..] => ("^]", 3),
                    [']', ..] => ("]", 1),
                    ['\\', ']', ..] => ("]", 2),
                    _ => ("", 0),
                };
                out.push_str(text);
                i += skip;
            }
            '?' if !in_class => out.push_str("{0,1}"),
            '+' if !in_class => out.push_str("{1,}"),
            '\\' if !rest.is_empty() => {
                let class = match rest[0] {
                    'd' => "[:digit:]",
                    'D' => "^[:digit:]",
                    's' => "[:space:]",
                    'S' => "^[:space:]",
                    'w' => "[:word:]",
                    'W' => "^[:word:]",
                    _ => "",
                };
                if class.is_empty() {
                    out.push('\\');
                    out.push(rest[0]);
                } else if in_class {
                    out.push_str(class);
                } else {
                    out.push('[');
                    out.push_str(class);
                    out.push(']');
                }
                i += 1;
            }
            c => out.push(c),
        }
        i += 1;
    }
    out
}

/// Translates a POSIX extended expression to the syntax of the regex crate.
struct Translator {
    src: Vec<char>,
    pos: usize,
}

impl Translator {
    fn run(mut self) -> Res<String> {
        let r = self.alternatives()?;
        if self.pos < self.src.len() {
            return fail("invalid regular expression: unmatched parenthesis");
        }
        Ok(r)
    }

    fn peek(&self) -> Option<char> {
        self.src.get(self.pos).copied()
    }

    /// One or more nonempty branches.
    fn alternatives(&mut self) -> Res<String> {
        let mut out = String::new();
        loop {
            if matches!(self.peek(), None | Some('|' | ')')) {
                return fail("invalid regular expression: empty branch");
            }
            while !matches!(self.peek(), None | Some('|' | ')')) {
                out.push_str(&self.piece()?);
            }
            if self.peek() != Some('|') {
                return Ok(out);
            }
            self.pos += 1;
            out.push('|');
        }
    }

    /// An atom with at most one repetition operator; anchors take none.
    fn piece(&mut self) -> Res<String> {
        let anchor = matches!(self.peek(), Some('^' | '$')) || self.src[self.pos..].starts_with(&['(', ')']);
        let atom = self.atom()?;
        if anchor {
            return Ok(atom);
        }
        if self.peek() == Some('*') {
            self.pos += 1;
            return Ok(atom + "*");
        }
        if self.peek() == Some('{') {
            if let Some(len) = self.src[self.pos..].iter().position(|c| *c == '}') {
                let body: String = self.src[self.pos + 1..self.pos + len].iter().collect();
                let (low, high) = body.split_once(',').unwrap_or((&body, ""));
                let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
                let valid = !low.is_empty()
                    && digits(low)
                    && digits(high)
                    && (high.is_empty() || low.parse::<u64>().ok() <= high.parse::<u64>().ok());
                if valid {
                    self.pos += len + 1;
                    return Ok(format!("{atom}{{{body}}}"));
                }
            }
        }
        Ok(atom)
    }

    fn atom(&mut self) -> Res<String> {
        let Some(c) = self.peek() else { return Ok(String::new()) };
        self.pos += 1;
        Ok(match c {
            '(' if self.peek() == Some(')') => {
                self.pos += 1;
                "()".into()
            }
            '(' => {
                let inner = self.alternatives()?;
                if self.peek() != Some(')') {
                    return fail("invalid regular expression: missing parenthesis");
                }
                self.pos += 1;
                format!("({inner})")
            }
            '[' => self.bracket()?,
            '.' => "[^\\n]".into(),
            '^' | '$' => format!("(?:{c})"),
            '{' if self.peek().is_some_and(|c| c.is_ascii_digit()) => {
                return fail("invalid regular expression: misplaced repetition");
            }
            '\\' => {
                let Some(e) = self.peek() else {
                    return fail("invalid regular expression: trailing backslash");
                };
                self.pos += 1;
                match e {
                    '`' => "\\A".into(),
                    '\'' => "\\z".into(),
                    'b' | 'B' => format!("(?-u:\\{e})"),
                    '<' => "(?-u:\\b{start})".into(),
                    '>' => "(?-u:\\b{end})".into(),
                    e if e.is_ascii_digit() && e != '0' => {
                        return fail("invalid regular expression: back reference");
                    }
                    e => regex::escape(&e.to_string()),
                }
            }
            '*' => return fail("invalid regular expression: nothing to repeat"),
            c => regex::escape(&c.to_string()),
        })
    }

    fn bracket(&mut self) -> Res<String> {
        let mut out = String::from("[");
        let negated = self.peek() == Some('^');
        if negated {
            self.pos += 1;
            out.push_str("^\\n");
        }
        let mut first = true;
        loop {
            let Some(c) = self.peek() else {
                return fail("invalid regular expression: missing bracket");
            };
            self.pos += 1;
            if c == ']' && !first {
                break;
            }
            first = false;
            if c == '[' && self.peek() == Some(':') {
                let rest = &self.src[self.pos + 1..];
                if let Some(len) = rest.windows(2).position(|w| w == [':', ']']) {
                    let name: String = rest[..len].iter().collect();
                    self.pos += len + 3;
                    out.push_str(match name.as_str() {
                        "digit" => "0-9",
                        "space" => " \\t-\\r",
                        "word" => "a-zA-Z0-9_",
                        "alpha" => "a-zA-Z",
                        "alnum" => "a-zA-Z0-9",
                        "upper" => "A-Z",
                        "lower" => "a-z",
                        "punct" => "!-/:-@\\[-`{-~",
                        "blank" => " \\t",
                        "cntrl" => "\\x00-\\x1f\\x7f",
                        "graph" => "!-~",
                        "print" => " -~",
                        "xdigit" => "0-9a-fA-F",
                        _ => return fail("invalid regular expression: unknown class"),
                    });
                    continue;
                }
            }
            let mut push = |c: char| {
                if c.is_ascii_punctuation() {
                    out.push('\\');
                }
                out.push(c);
            };
            push(c);
            if let (Some('-'), Some(end)) = (self.peek(), self.src.get(self.pos + 1).filter(|c| **c != ']')) {
                if *end < c {
                    return fail("invalid regular expression: inverted range");
                }
                self.pos += 2;
                push(*end);
                let at = out.len() - end.len_utf8() - usize::from(end.is_ascii_punctuation());
                out.insert(at, '-');
            }
        }
        out.push(']');
        Ok(out)
    }
}
