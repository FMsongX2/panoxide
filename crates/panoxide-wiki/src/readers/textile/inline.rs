//! Inline markup.

use super::attributes::{self, image_size};
use super::block::{first_line, Reader};
use crate::readers::common::builder::{self, code, Inlines};
use crate::readers::common::chars::is_alnum;
use crate::readers::common::html::{self, TagKind};
use crate::readers::common::notes;
use crate::readers::common::parse_error;
use crate::readers::common::smart::{punctuation, Quote};
use panoxide_core::ast::*;
use panoxide_core::ext;
use panoxide_core::uri::decode_entity;
use panoxide_core::Error;

/// Whether `c` separates words. Marks have to be next to such a character.
fn is_boundary(c: char) -> bool {
    c.is_whitespace() || "\"'()[]!.,:;?*+-_~^@%&#=<>|\\".contains(c)
}

/// What was read last, which decides whether marks can follow.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Last {
    Other,
    Word,
    Symbol,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Until {
    End,
    /// `:=` after a term.
    Term,
    /// A mark after which no word starts.
    Mark(&'static str),
    /// A mark and a closing bracket.
    Bracketed(&'static str),
    Single,
    Double,
    /// `":` and a target.
    Label,
}

const MARKS: [&str; 10] = ["??", "**", "__", "*", "_", "-", "+", "^", "~", "%"];

pub struct InlineParser<'r, 'a> {
    r: &'r Reader<'a>,
    s: &'r str,
    pub pos: usize,
    quote: Quote,
    last: Last,
    /// Whether the end of the paragraph has been reached.
    ended: bool,
    error: Option<usize>,
}

impl<'r, 'a> InlineParser<'r, 'a> {
    pub fn new(r: &'r Reader<'a>, s: &'r str, pos: usize) -> Self {
        InlineParser { r, s, pos, quote: Quote::None, last: Last::Other, ended: false, error: None }
    }

    /// The error for an element that has to be closed but is not.
    pub fn result(&self, out: Inlines) -> Result<Inlines, Error> {
        match self.error {
            Some(at) => Err(parse_error(self.s, at, "end of input")),
            None => Ok(out),
        }
    }

    pub fn rest(&self) -> &'r str {
        &self.s[self.pos..]
    }

    pub fn inlines(&mut self, until: Until) -> Inlines {
        let mut out = Inlines::new();
        // If the closing text is missing, it is also missing for every opener
        // of the same kind in this text.
        let closes = !matches!(until, Until::End | Until::Term);
        let mut seen = Vec::new();
        while let Some(c) = self.rest().chars().next() {
            if self.ends(until) {
                break;
            }
            if closes {
                let key = (self.s.as_ptr() as usize + self.pos, until, self.quote, self.last);
                if self.r.dead.borrow().contains(&key) {
                    break;
                }
                seen.push(key);
            }
            if c == '\n' {
                if matches!(until, Until::Mark(_) | Until::Bracketed(_)) {
                    break;
                }
                let next = self.pos + 1;
                let ends = match until {
                    Until::Term => is_blank(&self.s[next..]),
                    _ => next >= self.s.len() || self.r.ends_paragraph(self.s, next),
                };
                if ends {
                    break;
                }
                self.pos += 1;
                self.pos += self.rest().len() - self.rest().trim_start_matches(' ').len();
                self.last = Last::Other;
                out.push(Inline::LineBreak);
            } else if c == ' ' {
                self.pos += self.rest().len() - self.rest().trim_start_matches(' ').len();
                self.last = Last::Other;
                out.push(Inline::Space);
            } else if !self.inline(c, &mut out) {
                self.ended = true;
                break;
            }
        }
        if closes && !self.ends(until) {
            self.r.dead.borrow_mut().extend(seen);
        }
        out
    }

    fn ends(&self, until: Until) -> bool {
        let rest = self.rest();
        match until {
            Until::End => false,
            Until::Term => rest.starts_with(":="),
            Until::Mark(m) => {
                rest.strip_prefix(m)
                    .is_some_and(|r| r.is_empty() || (r.starts_with(is_boundary) && !(m == "-" && r.starts_with('-'))))
                    && !self.s[..self.pos].ends_with(char::is_whitespace)
            }
            Until::Bracketed(m) => rest.strip_prefix(m).is_some_and(|r| r.starts_with(']')),
            Until::Single => rest.strip_prefix('\'').is_some_and(|r| !r.starts_with(is_alnum)),
            Until::Double => rest.starts_with('"'),
            Until::Label => rest.starts_with('"'),
        }
    }

    /// Reads one element. Returns `false` where a block starts.
    fn inline(&mut self, c: char, out: &mut Inlines) -> bool {
        let start = self.pos;
        let rest = self.rest();
        if !is_boundary(c) {
            self.word(out);
            return true;
        }
        let smart = self.r.opts.has(ext::SMART);
        let mut text: Option<String> = None;
        let found = match c {
            '<' => {
                if let Some((raw, n)) =
                    self.raw_text("<notextile>", "</notextile>").or_else(|| self.raw_text("==", "=="))
                {
                    self.pos += n;
                    text = Some(raw.to_string());
                    None
                } else if rest.starts_with("<tt>") {
                    let content = &rest[4..self.r.paragraph_end(self.s, self.pos) - self.pos];
                    match content.find("</tt>") {
                        Some(n) => {
                            self.pos += n + "<tt></tt>".len();
                            Some(code(&content[..n]))
                        }
                        None => {
                            self.error.get_or_insert(self.pos + 4 + content.len());
                            None
                        }
                    }
                } else {
                    match html_tag(rest) {
                        Some((TagKind::Block, _)) => return false,
                        Some((_, n)) => {
                            self.pos += n;
                            Some(Inline::RawInline("html".into(), rest[..n].to_string()))
                        }
                        None => None,
                    }
                }
            }
            '=' => {
                if let Some((raw, n)) = self.raw_text("==", "==") {
                    self.pos += n;
                    text = Some(raw.to_string());
                }
                None
            }
            '"' => self.link(false).or_else(|| if smart { self.quoted(c) } else { None }),
            '\'' if smart => self.quoted(c),
            '!' => self.image(),
            '@' => self.code(),
            '[' => {
                if let Some(m) = self.note() {
                    Some(m)
                } else {
                    self.bracketed(out)
                }
            }
            '(' => {
                let sign = [("(tm)", "™"), ("(r)", "®"), ("(c)", "©")]
                    .iter()
                    .find(|(m, _)| rest.get(..m.len()).is_some_and(|r| r.eq_ignore_ascii_case(m)));
                if let Some((m, sign)) = sign {
                    self.pos += m.len();
                    text = Some(sign.to_string());
                }
                None
            }
            '&' => {
                if let Some((s, n)) = decode_entity(rest) {
                    self.pos += n;
                    text = Some(s.into_owned());
                }
                None
            }
            '\\' if self.r.opts.has(ext::RAW_TEX) => panoxide_latex_reader::raw_latex_inline(rest).map(|n| {
                self.pos += n;
                Inline::RawInline("latex".into(), rest[..n].to_string())
            }),
            _ => self.marked(),
        };
        if let Some(x) = found {
            self.last = Last::Other;
            out.push(x);
            return true;
        }
        if let Some(t) = text {
            self.last = Last::Symbol;
            out.push_str(&t);
            return true;
        }
        self.pos = start;
        if smart {
            let old_dashes = self.r.opts.has(ext::OLD_DASHES);
            let sign = punctuation(rest, old_dashes).or_else(|| match c {
                '-' if old_dashes && rest[1..].starts_with(|c: char| c.is_ascii_digit()) => Some(("–", 1)),
                '\'' => Some(("’", 1)),
                '"' if self.last == Last::Other && !rest[1..].starts_with(char::is_whitespace) => Some(("“", 1)),
                '"' => Some(("”", 1)),
                _ => None,
            });
            if let Some((s, n)) = sign {
                self.pos += n;
                if !matches!(c, '"' | '\'') || self.last != Last::Other {
                    self.last = Last::Symbol;
                }
                out.push_str(s);
                return true;
            }
        }
        self.pos += c.len_utf8();
        self.last = Last::Symbol;
        out.push_str(&rest[..c.len_utf8()]);
        true
    }

    /// A word, which can have single marks inside, or an acronym.
    fn word(&mut self, out: &mut Inlines) {
        let rest = self.rest();
        let chunk = |s: &str| s.find(is_boundary).unwrap_or(s.len());
        let mut n = chunk(rest);
        if rest[..n].chars().all(char::is_uppercase) {
            if let Some(r) = rest[n..].strip_prefix('(').filter(|r| !r.starts_with(char::is_whitespace)) {
                let end = r.find(')').filter(|e| *e > 0 && !r[..*e].contains("\n\n"));
                if let Some(end) = end {
                    out.push_str(&rest[..n]);
                    out.push_str(" ");
                    out.push_str(&rest[n..n + end + 2]);
                    self.pos += n + end + 2;
                    self.last = Last::Word;
                    return;
                }
            }
        }
        while let Some(c) = rest[n..].chars().next().filter(|c| "-_@&*+^~%.,:;#?".contains(*c)) {
            let next = chunk(&rest[n + c.len_utf8()..]);
            if next == 0 {
                break;
            }
            n += c.len_utf8() + next;
        }
        self.pos += n;
        self.last = Last::Word;
        out.push_str(&rest[..n]);
    }

    /// Text without markup, up to the end of the paragraph at most.
    fn raw_text(&self, open: &str, close: &str) -> Option<(&'r str, usize)> {
        let r = self.rest().strip_prefix(open)?;
        let n = r.find(close).filter(|n| *n > 0 && !r[..*n].contains("\n\n"))?;
        Some((&r[..n], open.len() + n + close.len()))
    }

    /// `@code@`
    fn code(&mut self) -> Option<Inline> {
        let r = &self.rest()[1..];
        if r.starts_with(char::is_whitespace) {
            return None;
        }
        let n = r.find('@').filter(|n| *n > 0 && !r[..*n].contains("\n\n"))?;
        self.pos += n + 2;
        Some(code(&r[..n]))
    }

    fn marked(&mut self) -> Option<Inline> {
        if self.last != Last::Other {
            return None;
        }
        let rest = self.rest();
        MARKS.iter().filter(|m| rest.starts_with(**m)).find_map(|m| self.enclosed(m, Until::Mark(m)))
    }

    /// `[*text*]` or `["label":target]`; there can be spaces before the text.
    fn bracketed(&mut self, out: &mut Inlines) -> Option<Inline> {
        let start = self.pos;
        let rest = &self.rest()[1..];
        let text = rest.trim_start_matches(' ');
        let from = start + 1 + rest.len() - text.len();
        let found = if text.starts_with('"') {
            self.pos = from;
            self.link(true)
        } else {
            MARKS.iter().filter(|m| **m != "%" && text.starts_with(**m)).find_map(|m| {
                self.pos = from;
                self.enclosed(m, Until::Bracketed(m))
            })
        };
        if found.is_none() || !self.rest().starts_with(']') {
            self.pos = start;
            return None;
        }
        self.pos += 1;
        if from > start + 1 {
            out.push(Inline::Space);
        }
        found
    }

    fn enclosed(&mut self, mark: &'static str, until: Until) -> Option<Inline> {
        let start = self.pos;
        let last = self.last;
        let key = (self.s.as_ptr() as usize + start, mark, self.quote, matches!(until, Until::Bracketed(_)));
        if self.r.unclosed.borrow().contains(&key) {
            return None;
        }
        self.pos += mark.len();
        self.last = Last::Other;
        let mut content = Inlines::new();
        let mut a = Attr::empty();
        if matches!(mark, "-" | "+") && self.rest().starts_with(mark) {
            // Two of them are something else.
            self.pos = start;
            self.last = last;
            return None;
        }
        let mut closed = self.ends(until);
        if !closed && !self.rest().starts_with(char::is_whitespace) {
            let (found, n) = attributes::parse(self.rest());
            if n > 0 && !self.rest()[n..].starts_with(char::is_whitespace) && self.rest().len() > n {
                a = found;
                self.pos += n;
            }
            content = self.inlines(until);
            closed = self.ends(until);
        }
        self.ended = false;
        if !closed {
            self.pos = start;
            self.last = last;
            self.r.unclosed.borrow_mut().insert(key);
            return None;
        }
        self.pos += mark.len();
        let content = content.0;
        if mark == "%" {
            return Some(Inline::Span(a, content));
        }
        let content = if a.is_empty() { content } else { vec![Inline::Span(a, content)] };
        Some(match mark {
            "??" => Inline::Cite(Vec::new(), content),
            "**" | "*" => Inline::Strong(content),
            "__" | "_" => Inline::Emph(content),
            "-" => Inline::Strikeout(content),
            "+" => Inline::Underline(content),
            "^" => Inline::Superscript(content),
            _ => Inline::Subscript(content),
        })
    }

    fn quoted(&mut self, c: char) -> Option<Inline> {
        let start = self.pos;
        let (kind, until, mark) = if c == '"' {
            (Quote::Double, Until::Double, QuoteType::DoubleQuote)
        } else {
            (Quote::Single, Until::Single, QuoteType::SingleQuote)
        };
        let key = (self.s.as_ptr() as usize + start, "quote", self.quote, false);
        if self.last != Last::Other
            || self.quote == kind
            || self.rest()[1..].starts_with(char::is_whitespace)
            || self.rest().len() < 2
            || self.r.unclosed.borrow().contains(&key)
        {
            return None;
        }
        self.pos += 1;
        let outer = std::mem::replace(&mut self.quote, kind);
        let empty = self.ends(until);
        let content = self.inlines(until);
        self.quote = outer;
        self.ended = false;
        if self.ends(until) && (c == '"' || !empty) {
            self.pos += 1;
            return Some(Inline::Quoted(mark, content.0));
        }
        self.pos = start;
        self.last = Last::Other;
        self.r.unclosed.borrow_mut().insert(key);
        None
    }

    /// `"label":target`, where brackets around it can mark the end
    fn link(&mut self, bracketed: bool) -> Option<Inline> {
        let start = self.pos;
        let last = self.last;
        let key = (self.s.as_ptr() as usize + start, "link", Quote::None, bracketed);
        // Labels cannot contain quotation marks.
        let after = &self.rest()[1..];
        let end = after.find('"')?;
        if !after[end + 1..].starts_with(':') || self.r.unclosed.borrow().contains(&key) {
            return None;
        }
        self.pos += 1;
        let (mut a, n) = attributes::parse(self.rest());
        if n > 0 && !self.rest()[n..].starts_with(' ') {
            self.pos += n;
        } else {
            a = Attr::empty();
        }
        let from = self.pos;
        let mut content = Inlines::new();
        if !self.rest().starts_with(' ') {
            self.last = Last::Other;
            content = self.inlines(Until::Label);
        }
        self.ended = false;
        let target = self.rest().strip_prefix("\":").map(|r| match r.find([']', ' ', '\n']) {
            Some(n) if bracketed && r[n..].starts_with(']') => &r[..n],
            _ => link_target(r),
        });
        let target = target.filter(|t| !t.is_empty() && self.pos > from);
        let Some(target) = target else {
            self.pos = start;
            self.last = last;
            self.r.unclosed.borrow_mut().insert(key);
            return None;
        };
        self.pos += 2 + target.len();
        let mut label = content.trimmed().0;
        if label == [Inline::Str("$".into())] {
            label = vec![Inline::Str(target.to_string())];
        }
        let link = builder::link(label, target, "");
        Some(if a.is_empty() { link } else { Inline::Span(a, vec![link]) })
    }

    /// `!source(alternative text)!`, which can be a link.
    fn image(&mut self) -> Option<Inline> {
        let r = &self.rest()[1..];
        let (a, n) = attributes::parse(r);
        let r = &r[n..];
        let n = r.find(|c: char| c.is_whitespace() || matches!(c, '!' | '(')).filter(|n| *n > 0)?;
        let src = &r[..n];
        let mut after = &r[n..];
        let mut alt = "";
        if let Some(r) = after.strip_prefix('(') {
            let n = r.find(')')?;
            alt = &r[..n];
            after = &r[n + 1..];
        }
        after = after.strip_prefix('!')?;
        let image = Inline::Image(image_size(a), vec![Inline::Str(alt.into())], Target(src.into(), alt.into()));
        let target = after.strip_prefix(':').map(link_target).filter(|t| !t.is_empty());
        self.pos = self.s.len() - after.len() + target.map_or(0, |t| t.len() + 1);
        Some(match target {
            Some(t) => builder::link(vec![image], t, ""),
            None => image,
        })
    }

    /// `[1]`
    fn note(&mut self) -> Option<Inline> {
        let rest = self.rest();
        let marker = &rest[..=rest.find(']')?];
        if !self.r.known.contains(marker) {
            return None;
        }
        self.pos += marker.len();
        Some(notes::reference(marker))
    }
}

/// The target of a link, without punctuation that follows it.
fn link_target(s: &str) -> &str {
    let end = s.find(|c: char| c.is_whitespace() || c == ']').unwrap_or(s.len());
    let t = &s[..end];
    t.strip_suffix(['!', '.', ',', ';', ':', '*']).unwrap_or(t)
}

/// Kind and length of the HTML tag or comment at the start of `s`.
pub fn html_tag(s: &str) -> Option<(TagKind, usize)> {
    if let Some(n) = html::comment(s) {
        return Some((TagKind::Inline, n));
    }
    let (tag, n) = html::tag(s)?;
    if tag.name.contains(':') && s[1 + tag.name.len()..].starts_with('/') {
        return None;
    }
    let kind = match html::kind(&tag.name) {
        // Scripts run on to their closing tag.
        _ if tag.closing && tag.name == "script" => TagKind::Either,
        kind => kind.unwrap_or(TagKind::Inline),
    };
    Some((kind, n))
}

pub fn is_blank(s: &str) -> bool {
    first_line(s).trim().is_empty()
}
