//! TeX tokens. A token is a slice of a shared source string, so cloning never
//! copies text.

use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Control sequence; the text includes the backslash and skipped blanks.
    Ctrl,
    /// Blanks within a line.
    Spaces,
    Newline,
    Symbol,
    /// A run of letters and digits.
    Word,
    /// `%` up to, but not including, the end of the line.
    Comment,
    /// `#n`, or `##n`, `####n`, ... for nested definitions (level 2, 3, ...).
    Arg {
        n: u8,
        level: u8,
    },
    /// Text from a verbatim argument, without any special meaning.
    Literal,
    /// End of a part of the input that is parsed on its own.
    End,
}

#[derive(Debug, Clone)]
pub(crate) struct Tok {
    src: Rc<str>,
    pub start: u32,
    pub end: u32,
    pub line: u32,
    pub col: u32,
    /// How many nested macro expansions produced this token.
    pub depth: u16,
    pub kind: Kind,
    /// Never expand this control sequence.
    pub noexpand: bool,
}

impl Tok {
    pub fn new(kind: Kind, text: &str) -> Tok {
        Tok { src: Rc::from(text), start: 0, end: text.len() as u32, line: 1, col: 1, depth: 0, kind, noexpand: false }
    }

    /// A control sequence with the given name (no backslash).
    pub fn ctrl(name: &str) -> Tok {
        Tok::new(Kind::Ctrl, &format!("\\{name}"))
    }

    pub fn text(&self) -> &str {
        &self.src[self.start as usize..self.end as usize]
    }

    /// Name of a control sequence without the backslash and trailing blanks.
    pub fn name(&self) -> &str {
        let t = &self.text()[1..];
        let trimmed = t.trim_end_matches([' ', '\t', '\n']);
        if trimmed.is_empty() {
            &t[..t.len().min(1)]
        } else {
            trimmed
        }
    }

    pub fn is_sym(&self, c: char) -> bool {
        self.kind == Kind::Symbol && {
            let mut b = [0; 4];
            self.text() == c.encode_utf8(&mut b)
        }
    }

    pub fn same_source(&self, other: &Tok) -> bool {
        Rc::ptr_eq(&self.src, &other.src)
    }

    pub fn is_ctrl(&self, name: &str) -> bool {
        self.kind == Kind::Ctrl && self.name() == name
    }

    /// `{`, `\bgroup` or `\begingroup`.
    pub fn opens_group(&self) -> bool {
        self.is_sym('{') || (self.kind == Kind::Ctrl && matches!(self.name(), "bgroup" | "begingroup"))
    }

    /// `}`, `\egroup` or `\endgroup`.
    pub fn closes_group(&self) -> bool {
        self.is_sym('}') || (self.kind == Kind::Ctrl && matches!(self.name(), "egroup" | "endgroup"))
    }

    pub fn is_blank(&self) -> bool {
        matches!(self.kind, Kind::Spaces | Kind::Newline | Kind::Comment)
    }

    /// Same token for the purpose of matching macro delimiters.
    pub fn same(&self, other: &Tok) -> bool {
        self.kind == other.kind
            && if self.kind == Kind::Ctrl { self.name() == other.name() } else { self.text() == other.text() }
    }

    /// Splits off the first `len` bytes.
    pub fn split_at(&self, len: usize) -> (Tok, Tok) {
        let mid = self.start + len as u32;
        let (mut a, mut b) = (self.clone(), self.clone());
        a.end = mid;
        b.start = mid;
        b.col = self.col + a.text().chars().count() as u32;
        (a, b)
    }

    /// Tokenizes the text of this token again after dropping `skip` bytes.
    pub fn retokenize(&self, skip: usize, at_letter: bool) -> Vec<Tok> {
        let mut out = Vec::new();
        let (_, rest) = self.split_at(skip);
        tokenize_range(&self.src, rest.start as usize, rest.end as usize, (rest.line, rest.col), at_letter, &mut out);
        out
    }

    pub fn first_char(&self) -> char {
        self.text().chars().next().unwrap_or(' ')
    }
}

fn is_blank_char(c: char) -> bool {
    c == ' ' || c == '\t'
}

pub(crate) fn tokenize(text: &str) -> Vec<Tok> {
    tokenize_with(text, false)
}

/// `at_letter` tells whether `@` may be part of command names.
pub(crate) fn tokenize_with(text: &str, at_letter: bool) -> Vec<Tok> {
    let src: Rc<str> = Rc::from(text);
    let mut out = Vec::with_capacity(text.len() / 3 + 4);
    let end = src.len();
    tokenize_range(&src, 0, end, (1, 1), at_letter, &mut out);
    out
}

fn tokenize_range(src: &Rc<str>, mut i: usize, end: usize, pos: (u32, u32), at_letter: bool, out: &mut Vec<Tok>) {
    let s: &str = &src[..end];
    let (mut line, mut col) = pos;
    let mut at_letter = at_letter;
    let mut expl = false;
    // `###1` is two plain signs and a parameter.
    let mut plain_hashes = 0;
    while i < end {
        let start = i;
        let rest = &s[i..];
        let c = rest.chars().next().unwrap();
        let mut extra: Option<Tok> = None;
        if c == '#' && plain_hashes > 0 {
            plain_hashes -= 1;
        }
        let kind = match c {
            '\n' => {
                i += 1;
                Kind::Newline
            }
            ' ' | '\t' => {
                i += rest.find(|c| !is_blank_char(c)).unwrap_or(rest.len());
                Kind::Spaces
            }
            '%' => {
                i += rest.find('\n').unwrap_or(rest.len());
                Kind::Comment
            }
            '\\' => {
                i += 1;
                let r = &s[i..];
                match r.chars().next() {
                    None => {}
                    Some(d) if d.is_alphabetic() || (at_letter && d == '@') || (expl && (d == '_' || d == ':')) => {
                        let letters =
                            |c: char| c.is_alphabetic() || (at_letter && c == '@') || (expl && (c == '_' || c == ':'));
                        let n = r.find(|c| !letters(c)).unwrap_or(r.len());
                        match &r[..n] {
                            "makeatletter" => at_letter = true,
                            "makeatother" => at_letter = false,
                            "ExplSyntaxOn" => expl = true,
                            "ExplSyntaxOff" => expl = false,
                            _ => {}
                        }
                        i += n;
                        let r = &s[i..];
                        i += r.find(|c| !is_blank_char(c)).unwrap_or(r.len());
                    }
                    Some(d) if is_blank_char(d) || d == '\n' => {
                        i += r.find(|c| !is_blank_char(c)).unwrap_or(r.len());
                        if s[i..].starts_with('\n') {
                            let r = &s[i + 1..];
                            let n = r.find(|c| !is_blank_char(c)).unwrap_or(r.len());
                            if !r[n..].starts_with('\n') {
                                i += 1 + n;
                            } else if d == '\n' {
                                // The blank line still ends the paragraph.
                                let mut t = Tok::new(Kind::Ctrl, "\\ ");
                                (t.line, t.col) = (line, col);
                                extra = Some(t);
                            }
                        }
                    }
                    Some(d) => i += d.len_utf8(),
                }
                Kind::Ctrl
            }
            '#' => {
                let n = rest.find(|c| c != '#').unwrap_or(rest.len());
                match rest[n..].chars().next() {
                    Some('0'..='9') if n.is_power_of_two() && plain_hashes == 0 => {
                        let digits = &rest[n..];
                        let len = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
                        i += n + len;
                        let arg = digits[..len].parse::<u8>().unwrap_or(0);
                        Kind::Arg { n: arg, level: n.trailing_zeros() as u8 + 1 }
                    }
                    Some('0'..='9') if n > 2 && plain_hashes == 0 => {
                        plain_hashes = n - 1;
                        i += 1;
                        Kind::Symbol
                    }
                    _ => {
                        i += 1;
                        Kind::Symbol
                    }
                }
            }
            '^' if rest.starts_with("^^") && rest.len() > 2 => match caret_char(&rest[2..]) {
                Some((ch, n)) => {
                    i += 2 + n;
                    let k = if ch.is_alphanumeric() { Kind::Word } else { Kind::Symbol };
                    let mut t = Tok::new(k, ch.encode_utf8(&mut [0; 4]));
                    (t.line, t.col) = (line, col);
                    extra = Some(t);
                    k
                }
                None => {
                    i += 1;
                    Kind::Symbol
                }
            },
            c if c.is_alphanumeric() => {
                i += rest.find(|c: char| !c.is_alphanumeric()).unwrap_or(rest.len());
                Kind::Word
            }
            c => {
                i += c.len_utf8();
                Kind::Symbol
            }
        };
        out.push(extra.unwrap_or_else(|| Tok {
            src: src.clone(),
            start: start as u32,
            end: i as u32,
            line,
            col,
            depth: 0,
            kind,
            noexpand: false,
        }));
        let text = &s[start..i];
        match text.rfind('\n') {
            Some(p) => {
                line += text.matches('\n').count() as u32;
                col = 1 + text[p + 1..].chars().count() as u32;
            }
            None => col += if text.is_ascii() { text.len() as u32 } else { text.chars().count() as u32 },
        }
    }
}

/// `^^41`, `^^^^00e9`, `^^M`: the character and the length after the first two carets.
fn caret_char(r: &str) -> Option<(char, usize)> {
    let carets = r.len() - r.trim_start_matches('^').len();
    if carets == 2 || carets == 4 {
        let digits = carets + 2;
        let hex = r.get(carets..carets + digits)?;
        if hex.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
            return Some((char::from_u32(u32::from_str_radix(hex, 16).ok()?)?, carets + digits));
        }
    }
    if let Some(hex) = r.get(..2) {
        if hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Some((char::from_u32(u32::from_str_radix(hex, 16).ok()?)?, 2));
        }
    }
    let c = r.chars().next()?;
    if !c.is_ascii() || c == '^' {
        return None;
    }
    let n = c as u8;
    Some(((if n < 64 { n + 64 } else { n - 64 }) as char, 1))
}

/// Source text of a token list. A control word followed by a letter gets a
/// separating space if expansion has brought them together.
pub(crate) fn untokenize(toks: &[Tok]) -> String {
    let mut s = String::with_capacity(toks.iter().map(|t| t.text().len()).sum());
    for t in toks {
        push_token(&mut s, t);
    }
    s
}

pub(crate) fn push_token(s: &mut String, t: &Tok) {
    let text = t.text();
    if t.kind == Kind::Word && s.ends_with(char::is_alphabetic) && text.starts_with(char::is_alphabetic) {
        let head = s.trim_end_matches(|c: char| c.is_alphabetic());
        if (head.len() - head.trim_end_matches('\\').len()) % 2 == 1 {
            s.push(' ');
        }
    }
    s.push_str(text);
}
