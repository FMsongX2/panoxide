//! Pattern parser.

use super::class::{Class, Set};
use super::{Kind, Node};

pub struct Parsed {
    pub node: Node,
    pub groups: usize,
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    groups: usize,
    ignore_case: bool,
    ungreedy: bool,
    dynamic: bool,
    depth: usize,
    /// Start of the top-level item being parsed, for error messages.
    item: usize,
}

const MAX_DEPTH: usize = 200;

pub fn parse(src: &str, ignore_case: bool, ungreedy: bool, dynamic: bool) -> Result<Parsed, usize> {
    let mut p = Parser { src, pos: 0, groups: 0, ignore_case, ungreedy, dynamic, depth: 0, item: 0 };
    match p.alternatives() {
        Some(node) if p.pos == src.len() => Ok(Parsed { node, groups: p.groups }),
        Some(_) => Err(p.pos),
        None => Err(p.item),
    }
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn eat(&mut self, s: &str) -> bool {
        let ok = self.rest().starts_with(s);
        if ok {
            self.pos += s.len();
        }
        ok
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn alternatives(&mut self) -> Option<Node> {
        let mut alts = vec![self.sequence()?];
        while self.eat("|") {
            alts.push(self.sequence()?);
        }
        Some(if alts.len() == 1 { alts.swap_remove(0) } else { Node::Alt(alts) })
    }

    fn sequence(&mut self) -> Option<Node> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            if self.depth == 0 {
                self.item = self.pos;
            }
            let atom = self.atom()?;
            items.push(self.quantified(atom)?);
        }
        Some(match items.len() {
            0 => Node::Empty,
            1 => items.swap_remove(0),
            _ => Node::Concat(items),
        })
    }

    fn quantified(&mut self, atom: Node) -> Option<Node> {
        if matches!(atom, Node::Bol | Node::Eol | Node::WordBoundary(_)) {
            return Some(atom);
        }
        let braces = self.peek() == Some('{');
        let (min, max) = match self.peek() {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            Some('{') => match self.bounds() {
                Some((min, max, len)) if max.is_none_or(|m| m >= min) => {
                    self.pos += len - 1;
                    (min, max)
                }
                _ => return Some(atom),
            },
            _ => return Some(atom),
        };
        self.pos += 1;
        let kind = if self.eat("+") {
            Kind::Possessive
        } else if self.eat("?") != self.ungreedy {
            Kind::Lazy
        } else {
            Kind::Greedy
        };
        if braces && max.is_none() && min > 0 && !matches!(atom, Node::Char(..) | Node::Any | Node::Set(_)) {
            // `x{n,}` is `x{n}x*`.
            let part = |min, max, kind| Node::Repeat { node: Box::new(atom.clone()), min, max, kind };
            let greedy = if kind == Kind::Possessive { Kind::Greedy } else { kind };
            let both = Node::Concat(vec![part(min, Some(min), greedy), part(0, None, greedy)]);
            return Some(if kind == Kind::Possessive { Node::Atomic(Box::new(both)) } else { both });
        }
        Some(Node::Repeat { node: Box::new(atom), min, max, kind })
    }

    /// `{n}`, `{n,}` or `{n,m}` at the current position, with its length.
    fn bounds(&self) -> Option<(u32, Option<u32>, usize)> {
        let body = &self.rest()[1..];
        let end = body.find('}')?;
        let (a, b) = body[..end].split_once(',').map_or((&body[..end], None), |(a, b)| (a, Some(b)));
        let number = |s: &str| s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse::<u32>().ok()).flatten();
        if a.is_empty() && b.is_none_or(str::is_empty) {
            return None;
        }
        let min = if a.is_empty() { 0 } else { number(a)? };
        let max = match b {
            None => Some(min),
            Some("") => None,
            Some(b) => Some(number(b)?),
        };
        Some((min, max, end + 2))
    }

    fn atom(&mut self) -> Option<Node> {
        let start = self.pos;
        Some(match self.next()? {
            '^' => Node::Bol,
            '$' => Node::Eol,
            '.' => Node::Any,
            '(' => return self.group(),
            '[' => return self.bracket(),
            '\\' => return self.escape(),
            '*' | '+' | '?' => return None,
            '{' => {
                self.pos = start;
                if self.bounds().is_some() {
                    return None;
                }
                self.pos += 1;
                Node::Char('{', false)
            }
            '%' if self.dynamic => match self.digits(1) {
                Some(n) => Node::Captured(n),
                None => Node::Char('%', false),
            },
            c => Node::Char(c, self.ignore_case),
        })
    }

    fn digits(&mut self, limit: usize) -> Option<usize> {
        let n = self.rest().bytes().take(limit).take_while(u8::is_ascii_digit).count();
        let v = self.rest()[..n].parse().ok();
        self.pos += n;
        v
    }

    fn octal(&mut self, limit: usize) -> Option<char> {
        let n = self.rest().bytes().take(limit).take_while(|b| (b'0'..=b'7').contains(b)).count();
        let v = u32::from_str_radix(&self.rest()[..n], 8).unwrap_or(0);
        self.pos += n;
        char::from_u32(v)
    }

    fn group(&mut self) -> Option<Node> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let case = self.ignore_case;
        let node = self.group_body();
        self.ignore_case = case;
        self.depth -= 1;
        // `(?i)` applies to the rest of the enclosing group.
        match node? {
            (node, Some(flag)) => {
                self.ignore_case = flag;
                Some(node)
            }
            (node, None) => Some(node),
        }
    }

    fn group_body(&mut self) -> Option<(Node, Option<bool>)> {
        let close = |p: &mut Self, n: Node| p.eat(")").then_some((n, None));
        if !self.eat("?") {
            if self.rest().starts_with('*') {
                return None;
            }
            self.groups += 1;
            let index = self.groups;
            let n = self.alternatives()?;
            return close(self, Node::Group(index, Box::new(n)));
        }
        for (open, behind, negative) in
            [("=", false, false), ("!", false, true), ("<=", true, false), ("<!", true, true)]
        {
            if self.eat(open) {
                let node = Box::new(self.alternatives()?);
                return close(self, Node::Look { behind, negative, node });
            }
        }
        if self.eat(":") {
            let n = self.alternatives()?;
            return close(self, n);
        }
        if self.eat(">") {
            let n = self.alternatives()?;
            return close(self, Node::Atomic(Box::new(n)));
        }
        if self.eat("|") {
            // Branch reset: every alternative numbers its groups from the same start.
            let base = self.groups;
            let mut top = base;
            let mut alts = Vec::new();
            loop {
                self.groups = base;
                alts.push(self.sequence()?);
                top = top.max(self.groups);
                if !self.eat("|") {
                    break;
                }
            }
            self.groups = top;
            return close(self, Node::Alt(alts));
        }
        if self.eat("R") {
            return close(self, Node::Call(0));
        }
        if self.peek()?.is_ascii_digit() {
            let n = self.digits(9)?;
            return close(self, Node::Call(n));
        }
        // Option letters.
        let mut on = true;
        let mut case = self.ignore_case;
        loop {
            match self.next()? {
                'i' => case = on,
                'm' | 's' | 'U' => {}
                '-' if on => on = false,
                ')' => return Some((Node::Empty, Some(case))),
                ':' => {
                    self.ignore_case = case;
                    let n = self.alternatives()?;
                    return close(self, n);
                }
                _ => return None,
            }
        }
    }

    fn escape(&mut self) -> Option<Node> {
        let c = self.next()?;
        Some(match c {
            'b' => Node::WordBoundary(true),
            'B' => Node::WordBoundary(false),
            'A' => Node::Bol,
            'G' => Node::Bol,
            '1'..='9' => Node::Backref(c as usize - '0' as usize, self.ignore_case),
            'g' => {
                let braces = self.eat("{");
                let n = self.digits(9)?;
                if braces && !self.eat("}") {
                    return None;
                }
                Node::Backref(n, self.ignore_case)
            }
            '%' if self.dynamic => Node::Char('%', false),
            '0' => Node::Char(self.octal(2)?, false),
            _ => match self.class_escape(c)? {
                Item::Char(c) => Node::Char(c, self.ignore_case),
                Item::Class(k, n) => Node::Set(Box::new(Set::class(k, n))),
            },
        })
    }

    /// Escapes that are valid both inside and outside brackets.
    fn class_escape(&mut self, c: char) -> Option<Item> {
        Some(match c {
            'd' => Item::Class(Class::Digit, false),
            'D' => Item::Class(Class::Digit, true),
            'w' => Item::Class(Class::Word, false),
            'W' => Item::Class(Class::Word, true),
            's' => Item::Class(Class::Space, false),
            'S' => Item::Class(Class::Space, true),
            'h' => Item::Class(Class::Horizontal, false),
            'H' => Item::Class(Class::Horizontal, true),
            'p' | 'P' => {
                let (start, end, skip) = if self.rest().starts_with('{') {
                    let end = self.rest().find('}')?;
                    (1, end, end + 1)
                } else {
                    self.peek().filter(char::is_ascii_alphabetic)?;
                    (0, 1, 1)
                };
                let name = &self.rest()[start..end];
                let (name, inverted) = name.strip_prefix('^').map_or((name, false), |n| (n, true));
                let class = Class::property(name);
                self.pos += skip;
                Item::Class(class, (c == 'P') != inverted)
            }
            'n' => Item::Char('\n'),
            't' => Item::Char('\t'),
            'r' => Item::Char('\r'),
            'f' => Item::Char('\u{c}'),
            'v' => Item::Char('\u{b}'),
            'a' => Item::Char('\u{7}'),
            '0'..='7' => {
                self.pos -= 1;
                Item::Char(self.octal(3)?)
            }
            'x' => {
                let hex = if self.eat("{") {
                    let end = self.rest().find('}')?;
                    let h = self.rest()[..end].to_owned();
                    self.pos += end + 1;
                    h
                } else {
                    let h = self.rest().get(..2)?.to_owned();
                    self.pos += 2;
                    h
                };
                if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                Item::Char(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?)
            }
            c if c.is_ascii() && !c.is_ascii_alphanumeric() => Item::Char(c),
            _ => return None,
        })
    }

    fn bracket(&mut self) -> Option<Node> {
        let mut set = Set { ignore_case: self.ignore_case, negated: self.eat("^"), ..Set::default() };
        let mut first = true;
        loop {
            if !first && self.eat("]") {
                break;
            }
            first = false;
            if self.eat("\\Q") {
                let end = self.rest().find("\\E")?;
                set.ranges.extend(self.rest()[..end].chars().map(|c| (c, c)));
                self.pos += end + 2;
                continue;
            }
            let item = self.bracket_item()?;
            let low = match item {
                Item::Class(k, n) => {
                    set.classes.push((k, n));
                    continue;
                }
                Item::Char(c) => c,
            };
            let rest = self.rest();
            if rest.starts_with('-') && !rest.starts_with("-]") {
                let back = self.pos;
                self.pos += 1;
                if let Some(Item::Char(high)) = self.range_end() {
                    set.ranges.push((low, high));
                    continue;
                }
                self.pos = back;
            }
            set.ranges.push((low, low));
        }
        set.seal();
        Some(Node::Set(Box::new(set)))
    }

    fn range_end(&mut self) -> Option<Item> {
        match self.next()? {
            '\\' => {
                let c = self.next()?;
                if c == 'b' {
                    Some(Item::Char('\u{8}'))
                } else {
                    self.class_escape(c)
                }
            }
            c => Some(Item::Char(c)),
        }
    }

    fn bracket_item(&mut self) -> Option<Item> {
        if self.rest().starts_with("[:") {
            if let Some(end) = self.rest().find(":]") {
                let name = &self.rest()[2..end];
                let (name, negated) = name.strip_prefix('^').map_or((name, false), |n| (n, true));
                if let Some(k) = Class::posix(name) {
                    self.pos += end + 2;
                    return Some(Item::Class(k, negated));
                }
            }
        }
        self.range_end()
    }
}

enum Item {
    Char(char),
    Class(Class, bool),
}
