// Ported from djot 0.1.4.3, module Djot.Attributes (https://hackage.haskell.org/package/djot).
// Copyright (c) 2023 John MacFarlane. MIT license; the text is in licenses/djot.txt.

//! Attribute specifiers such as `{#id .class key="value"}`.

use super::ast::Attr;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Scanning,
    AfterKey,
    Value,
    QuotedValue,
    Escape,
    Comment,
    Fail,
    Done,
    Start,
}

#[derive(Debug, Clone)]
enum Part {
    Id(String),
    Class(String),
    Key(String),
    Value(String),
}

/// State of an attribute parser that can be resumed with more input.
#[derive(Debug, Clone)]
pub struct AttrParser {
    state: State,
    parts: Vec<Part>,
}

pub enum AttrResult {
    /// The attributes and the offset after the closing brace.
    Done(Attr, usize),
    Failed,
    Partial(AttrParser),
}

pub fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

/// Bytes are classified as Latin-1 characters, as upstream does.
pub fn is_alnum(b: u8) -> bool {
    let c = b as char;
    c.is_alphanumeric()
}

fn is_name_byte(b: u8) -> bool {
    let punct = matches!(
        b,
        b'!' | b'"'
            | b'#'
            | b'%'
            | b'&'
            | b'\''
            | b'('
            | b')'
            | b'*'
            | b','
            | b'-'
            | b'.'
            | b'/'
            | b':'
            | b';'
            | b'?'
            | b'@'
            | b'['
            | b'\\'
            | b']'
            | b'_'
            | b'{'
            | b'}'
            | 0xA1
            | 0xA7
            | 0xAB
            | 0xB6
            | 0xB7
            | 0xBB
            | 0xBF
    );
    !is_ws(b) && (!punct || matches!(b, b':' | b'_' | b'-'))
}

fn is_key_byte(b: u8) -> bool {
    is_alnum(b) || matches!(b, b':' | b'_' | b'-')
}

impl AttrParser {
    pub fn new() -> Self {
        AttrParser { state: State::Start, parts: Vec::new() }
    }

    /// Consumes `s` and reports whether the specifier is complete.
    pub fn feed(mut self, s: &[u8]) -> AttrResult {
        let mut i = 0;
        // Takes the longest non-empty run accepted by `f`.
        fn run(s: &[u8], i: &mut usize, f: impl Fn(u8) -> bool) -> Option<String> {
            let n = s[*i..].iter().take_while(|b| f(**b)).count();
            let v = String::from_utf8_lossy(&s[*i..*i + n]).into_owned();
            *i += n;
            (n > 0).then_some(v)
        }
        while i < s.len() && !matches!(self.state, State::Fail | State::Done) {
            let b = s[i];
            let (part, next) = match self.state {
                State::Start => {
                    i += 1;
                    self.state = if b == b'{' { State::Scanning } else { State::Fail };
                    continue;
                }
                State::Scanning => match b {
                    b'}' => {
                        i += 1;
                        self.state = State::Done;
                        continue;
                    }
                    b'%' => {
                        i += 1;
                        self.state = State::Comment;
                        continue;
                    }
                    b'#' => {
                        i += 1;
                        (run(s, &mut i, is_name_byte).map(Part::Id), State::Scanning)
                    }
                    b'.' => {
                        i += 1;
                        (run(s, &mut i, is_name_byte).map(Part::Class), State::Scanning)
                    }
                    _ if is_key_byte(b) => (run(s, &mut i, is_key_byte).map(Part::Key), State::AfterKey),
                    _ if is_ws(b) => {
                        i += 1;
                        continue;
                    }
                    _ => (None, State::Fail),
                },
                State::AfterKey => {
                    i += 1;
                    self.state = if b == b'=' { State::Value } else { State::Fail };
                    continue;
                }
                State::Value => {
                    if b == b'"' {
                        i += 1;
                        self.state = State::QuotedValue;
                        continue;
                    }
                    (run(s, &mut i, is_key_byte).map(Part::Value), State::Scanning)
                }
                State::QuotedValue => match b {
                    b'"' => {
                        i += 1;
                        self.state = State::Scanning;
                        continue;
                    }
                    b'\\' => {
                        i += 1;
                        self.state = State::Escape;
                        continue;
                    }
                    _ if is_ws(b) => {
                        run(s, &mut i, is_ws);
                        (Some(Part::Value(" ".into())), State::QuotedValue)
                    }
                    _ => {
                        let v = run(s, &mut i, |b| !(is_ws(b) || b == b'"' || b == b'\\'));
                        (v.map(Part::Value), State::QuotedValue)
                    }
                },
                State::Escape => {
                    // Take the whole character so that values stay valid UTF-8.
                    let start = i;
                    i += 1;
                    while i < s.len() && s[i] & 0xC0 == 0x80 {
                        i += 1;
                    }
                    let v = String::from_utf8_lossy(&s[start..i]).into_owned();
                    (Some(Part::Value(v)), State::QuotedValue)
                }
                State::Comment => {
                    i += 1;
                    match b {
                        b'%' => self.state = State::Scanning,
                        b'}' => self.state = State::Done,
                        _ => {}
                    }
                    continue;
                }
                State::Fail | State::Done => break,
            };
            match part {
                Some(p) => {
                    self.parts.push(p);
                    self.state = next;
                }
                None => self.state = State::Fail,
            }
        }
        match self.state {
            State::Done => AttrResult::Done(to_attr(self.parts), i),
            State::Fail => AttrResult::Failed,
            _ => AttrResult::Partial(self),
        }
    }
}

fn to_attr(parts: Vec<Part>) -> Attr {
    let mut kvs: Vec<(String, String)> = Vec::new();
    let mut it = parts.into_iter().peekable();
    while let Some(p) = it.next() {
        let kv = match p {
            Part::Id(s) => ("id".to_string(), s),
            Part::Class(s) => ("class".to_string(), s),
            Part::Key(k) => {
                let mut v = String::new();
                while let Some(Part::Value(x)) = it.peek() {
                    v.push_str(x);
                    it.next();
                }
                (k, v)
            }
            Part::Value(_) => continue,
        };
        kvs = Attr(kvs).combine(Attr(vec![kv])).0;
    }
    Attr(kvs)
}

/// Parses a complete specifier at the start of `s`.
pub fn parse_attributes(s: &[u8]) -> Option<(Attr, usize)> {
    match AttrParser::new().feed(s) {
        AttrResult::Done(a, n) => Some((a, n)),
        _ => None,
    }
}
