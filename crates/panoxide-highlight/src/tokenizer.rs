//! Runs a syntax definition over source text.

use crate::definition::{Context, Definition, Delimiters, Rule, RuleKind, Switch};
use crate::regex::{is_alnum, is_space};
use crate::registry::{Failure, FlatRule};
use crate::{registry, SourceLine, TokenType};
use std::cell::Cell;
use std::rc::Rc;

/// Context switches without progress after which the rest of the line is
/// emitted as is.
const MAX_IDLE_SWITCHES: usize = 1025;

type Captured = Rc<[Option<String>]>;

#[derive(Clone)]
struct Frame {
    def: &'static Definition,
    ctx: &'static Context,
    captures: Captured,
}

struct Tokenizer<'a> {
    stack: Vec<Frame>,
    none: Captured,
    line: &'a str,
    pos: usize,
    column: usize,
    prev: Option<char>,
    seen_non_space: bool,
    continued: bool,
    /// Regex steps left for this line, against exponential patterns.
    budget: Cell<usize>,
    out: SourceLine,
}

/// Tokenizes `code`; the error is the reason the definition cannot be used.
pub fn run(def: &'static Definition, code: &str) -> Result<Vec<SourceLine>, Failure> {
    let ctx = def.contexts.first().ok_or_else(|| format!("No contexts in syntax {}", def.header.name))?;
    let none: Captured = Rc::from(Vec::new());
    let mut t = Tokenizer {
        stack: vec![Frame { def, ctx, captures: none.clone() }],
        none,
        line: "",
        pos: 0,
        column: 0,
        prev: None,
        seen_non_space: false,
        continued: false,
        budget: Cell::new(0),
        out: Vec::new(),
    };
    lines(code).map(|l| t.line(l)).collect()
}

/// Lines of `code`, without a final empty one.
pub fn lines(code: &str) -> impl Iterator<Item = &str> {
    code.strip_suffix('\n').unwrap_or(code).split('\n').filter(move |_| !code.is_empty())
}

impl<'a> Tokenizer<'a> {
    fn top(&self) -> &Frame {
        // The bottom frame is never popped.
        &self.stack[self.stack.len() - 1]
    }

    fn line(&mut self, line: &'a str) -> Result<SourceLine, Failure> {
        self.line = line;
        self.pos = 0;
        self.column = 0;
        self.prev = None;
        self.seen_non_space = false;
        self.continued = false;
        self.budget.set(20_000_000 + 300 * line.len());
        let mut idle = 0;
        while self.pos < line.len() {
            if self.step()? {
                idle = 0;
                continue;
            }
            idle += 1;
            if idle >= MAX_IDLE_SWITCHES {
                let style = self.top().ctx.style;
                self.emit(style, line.len() - self.pos);
            }
        }
        if !self.continued {
            self.end_of_line()?;
        }
        Ok(std::mem::take(&mut self.out))
    }

    fn end_of_line(&mut self) -> Result<(), Failure> {
        for _ in 1..MAX_IDLE_SWITCHES {
            let ctx = self.top().ctx;
            let switch = if self.line.is_empty() && !ctx.line_empty.is_stay() { &ctx.line_empty } else { &ctx.line_end };
            if switch.is_stay() {
                break;
            }
            let depth = self.stack.len();
            self.apply(self.top().def, switch, None)?;
            // Entering the same context again would go on forever.
            if self.stack.len() >= depth && std::ptr::eq(self.top().ctx, ctx) {
                break;
            }
        }
        Ok(())
    }

    /// Tries the rules of the current context; false if nothing was consumed.
    fn step(&mut self) -> Result<bool, Failure> {
        let ctx = self.top().ctx;
        let rules = registry::flat_rules(self.top().def, ctx)?;
        for r in rules {
            if let Some(advanced) = self.try_rule(r)? {
                return Ok(advanced);
            }
        }
        if !ctx.fallthrough.is_stay() {
            self.apply(self.top().def, &ctx.fallthrough, None)?;
            return Ok(false);
        }
        // A word, a run of spaces, or any other single character.
        let rest = &self.line[self.pos..];
        let len = match rest.as_bytes()[0] {
            b' ' => rest.find(|c| c != ' ').unwrap_or(rest.len()),
            b if b.is_ascii_alphanumeric() => rest.find(|c| !is_alnum(c)).unwrap_or(rest.len()),
            _ => rest.chars().next().map_or(0, char::len_utf8),
        };
        self.emit(ctx.style, len);
        Ok(true)
    }

    fn try_rule(&mut self, r: &FlatRule) -> Result<Option<bool>, Failure> {
        let (def, rule) = (r.def, r.rule);
        if !self.may_match(rule, self.pos) {
            return Ok(None);
        }
        let mut captures = None;
        let Some(len) = self.match_rule(def, rule, self.pos, self.prev, &mut captures)? else { return Ok(None) };
        if len == 0 {
            return Ok(None);
        }
        self.continued |= matches!(rule.kind, RuleKind::LineContinue(_));
        if rule.look_ahead {
            self.apply(def, &rule.switch, captures)?;
            return Ok(Some(false));
        }
        let mut len = len;
        let mut inner = None;
        for child in &rule.children {
            let at = self.pos + len;
            if at >= self.line.len() {
                break;
            }
            if !self.may_match(child, at) {
                continue;
            }
            let prev = self.line[..at].chars().next_back();
            if let Some(n) = self.match_rule(def, child, at, prev, &mut captures)? {
                if n > 0 {
                    if !child.look_ahead {
                        len += n;
                    }
                    inner = Some(&child.switch);
                    break;
                }
            }
        }
        self.emit(r.style, len);
        // The child's switch comes first, so the rule's own ends up on top.
        if let Some(s) = inner {
            self.apply(def, s, None)?;
        }
        self.apply(def, &rule.switch, captures)?;
        Ok(Some(true))
    }

    /// Whether the `column` and `firstNonSpace` conditions hold at `at`.
    fn may_match(&self, rule: &Rule, at: usize) -> bool {
        let skipped = &self.line[self.pos..at];
        rule.column.is_none_or(|c| c == self.column + skipped.chars().count())
            && !(rule.first_non_space
                && (self.seen_non_space || !blank(skipped) || self.line[at..].starts_with(is_space)))
    }

    fn emit(&mut self, style: TokenType, len: usize) {
        let text = &self.line[self.pos..self.pos + len];
        for c in text.chars() {
            self.column += 1;
            self.seen_non_space |= !is_space(c);
            self.prev = Some(c);
        }
        self.pos += len;
        match self.out.last_mut() {
            Some((s, t)) if *s == style => t.push_str(text),
            _ => self.out.push((style, text.to_owned())),
        }
    }

    /// Switches contexts; `from` is the definition containing the reference.
    fn apply(
        &mut self,
        from: &'static Definition,
        s: &'static Switch,
        captures: Option<Captured>,
    ) -> Result<(), Failure> {
        let keep = self.stack.len().saturating_sub(s.pops).max(1);
        self.stack.truncate(keep);
        for t in &s.pushes {
            let (def, ctx) = registry::resolve(from, t)?;
            self.stack.push(Frame { def, ctx: &def.contexts[ctx], captures: self.none.clone() });
        }
        if let (Some(c), Some(top)) = (captures, self.stack.last_mut()) {
            top.captures = c;
        }
        Ok(())
    }

    /// In a dynamic rule a digit stands for the first character of a capture.
    fn captured_char(&self, c: char) -> Option<char> {
        let Some(n) = c.to_digit(10) else { return Some(c) };
        self.top().captures.get(n as usize)?.as_ref()?.chars().next()
    }

    fn match_rule(
        &self,
        def: &'static Definition,
        rule: &'static Rule,
        at: usize,
        prev: Option<char>,
        captures: &mut Option<Captured>,
    ) -> Result<Option<usize>, Failure> {
        let rest = &self.line[at..];
        let bytes = rest.as_bytes();
        let starts_word = |d: &Delimiters| prev.is_none_or(|c| d.contains(c));
        Ok(match &rule.kind {
            RuleKind::DetectChar(c) => rest.starts_with(*c).then(|| c.len_utf8()),
            RuleKind::DetectCaptured(c) => {
                self.captured_char(*c).filter(|c| rest.starts_with(*c)).map(char::len_utf8)
            }
            RuleKind::Detect2Chars { chars: (a, b), dynamic } => {
                let pair = if *dynamic { self.captured_char(*a).zip(self.captured_char(*b)) } else { Some((*a, *b)) };
                pair.filter(|(a, b)| rest.strip_prefix(*a).is_some_and(|r| r.starts_with(*b)))
                    .map(|(a, b)| a.len_utf8() + b.len_utf8())
            }
            RuleKind::AnyChar(set) => rest.chars().next().filter(|c| set.contains(*c)).map(char::len_utf8),
            RuleKind::RangeDetect(a, b) => {
                rest.strip_prefix(*a).and_then(|r| r.find(*b)).map(|i| a.len_utf8() + i + b.len_utf8())
            }
            RuleKind::StringDetect { text, insensitive, dynamic } => {
                if *dynamic {
                    substitute(text, &self.top().captures).and_then(|t| prefix(rest, &t, *insensitive))
                } else {
                    prefix(rest, text, *insensitive)
                }
            }
            RuleKind::WordDetect { text, insensitive, delimiters } => prefix(rest, text, *insensitive).filter(|n| {
                let before = prev.is_none_or(|c| {
                    delimiters.contains(c) || text.chars().next().is_some_and(|f| delimiters.contains(f))
                });
                before
                    && rest[*n..].chars().next().is_none_or(|c| {
                        delimiters.contains(c) || text.chars().next_back().is_some_and(|l| delimiters.contains(l))
                    })
            }),
            RuleKind::RegExpr(r) => {
                if r.anchored && self.column + at - self.pos != 0 {
                    return Ok(None);
                }
                let m = r.regex()?.match_at(rest, prev, &self.top().captures, &self.budget);
                m.map(|caps| {
                    // Groups that did not take part leave earlier captures alone.
                    if caps[1..].iter().any(Option::is_some) {
                        *captures =
                            Some(caps.iter().map(|c| c.map(|(a, b)| rest[a..b].to_owned())).collect::<Vec<_>>().into());
                    }
                    caps[0].map_or(0, |c| c.1)
                })
            }
            RuleKind::Keyword { list, insensitive, delimiters } => {
                let words = def.words(list, *insensitive)?;
                if !starts_word(delimiters) {
                    return Ok(None);
                }
                let len = rest.find(|c| delimiters.contains(c)).unwrap_or(rest.len());
                let word = &rest[..len];
                let known = if *insensitive { words.contains(&word.to_lowercase()) } else { words.contains(word) };
                (len > 0 && known).then_some(len)
            }
            RuleKind::Int(d) => digits(bytes, u8::is_ascii_digit).filter(|_| starts_word(d)),
            RuleKind::Float(d) => float(bytes).filter(|_| starts_word(d)),
            RuleKind::HlCOct(d) => match bytes {
                [b'0', r @ ..] if starts_word(d) => digits(r, |b| (b'0'..=b'7').contains(b)).map(|n| n + 1),
                _ => None,
            },
            RuleKind::HlCHex(d) => match bytes {
                [b'0', b'x' | b'X', r @ ..] if starts_word(d) => digits(r, u8::is_ascii_hexdigit).map(|n| n + 2),
                _ => None,
            },
            RuleKind::HlCStringChar => c_escape(bytes),
            RuleKind::HlCChar => c_char(bytes),
            RuleKind::LineContinue(c) => (rest.chars().eq([*c])).then_some(rest.len()),
            RuleKind::DetectSpaces => digits(bytes, |b| matches!(b, b' ' | b'\t'..=b'\r')),
            RuleKind::DetectIdentifier => match bytes[0] {
                b if b.is_ascii_alphabetic() || b == b'_' => {
                    digits(bytes, |b| b.is_ascii_alphanumeric() || *b == b'_')
                }
                _ => None,
            },
            RuleKind::IncludeRules(_) | RuleKind::Never => None,
        })
    }
}

impl Switch {
    fn is_stay(&self) -> bool {
        self.pops == 0 && self.pushes.is_empty()
    }
}

/// Whether `s` is all white space.
pub fn blank(s: &str) -> bool {
    s.chars().all(is_space)
}

/// Length of the leading run of bytes accepted by `f`, if any.
fn digits(b: &[u8], f: impl Fn(&u8) -> bool) -> Option<usize> {
    let n = b.iter().take_while(|b| f(b)).count();
    (n > 0).then_some(n)
}

fn float(b: &[u8]) -> Option<usize> {
    let run = |b: &[u8]| digits(b, u8::is_ascii_digit).unwrap_or(0);
    let int = run(b);
    if b.get(int) != Some(&b'.') {
        return None;
    }
    let frac = run(&b[int + 1..]);
    if int + frac == 0 {
        return None;
    }
    let mut n = int + 1 + frac;
    if let [b'e' | b'E', r @ ..] = &b[n..] {
        let sign = usize::from(matches!(r.first(), Some(b'+' | b'-')));
        let exp = run(&r[sign..]);
        if exp > 0 {
            n += 1 + sign + exp;
        }
    }
    Some(n)
}

fn c_escape(b: &[u8]) -> Option<usize> {
    match b {
        [b'\\', b'x' | b'X', r @ ..] => digits(r, u8::is_ascii_hexdigit).map(|n| n + 2),
        [b'\\', b'0', r @ ..] => Some(2 + digits(r, |b| (b'0'..=b'7').contains(b)).unwrap_or(0)),
        [b'\\', c, ..] if b"abefnrtv\"'?\\".contains(c) => Some(2),
        _ => None,
    }
}

fn c_char(b: &[u8]) -> Option<usize> {
    let n = match b {
        [b'\'', b'\\', ..] => c_escape(&b[1..])?,
        [b'\'', c, ..] if c.is_ascii() && *c != b'\'' => 1,
        _ => return None,
    };
    (b.get(n + 1) == Some(&b'\'')).then_some(n + 2)
}

fn prefix(rest: &str, want: &str, insensitive: bool) -> Option<usize> {
    if !insensitive {
        return rest.starts_with(want).then_some(want.len());
    }
    let mut n = 0;
    let mut have = rest.chars();
    for w in want.chars() {
        let c = have.next()?;
        if c != w && !c.to_lowercase().eq(w.to_lowercase()) {
            return None;
        }
        n += c.len_utf8();
    }
    Some(n)
}

/// Replaces `%N` by the N-th capture; `None` if there is no such capture.
fn substitute(text: &str, captures: &[Option<String>]) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match it.peek().and_then(|d| d.to_digit(10)).filter(|_| c == '%') {
            // `%0` is not a capture.
            Some(0) => return None,
            Some(d) => {
                it.next();
                out.push_str(captures.get(d as usize)?.as_deref()?);
            }
            None => out.push(c),
        }
    }
    Some(out)
}
