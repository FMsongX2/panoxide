// Ported from tagsoup 0.14.8, modules Text.HTML.TagSoup.Specification and
// Text.HTML.TagSoup.Render.
// Copyright Neil Mitchell 2006-2019. License: BSD-3-Clause, see licenses/tagsoup.txt.
//! Tolerant HTML tokenizer: any input becomes a flat list of tags and text.

use crate::entities;

#[derive(Debug, Clone, PartialEq)]
pub enum Tag {
    /// Name and attributes. [`parse`] makes names lowercase, but uppercase for `<!NAME`.
    Open(String, Vec<(String, String)>),
    Close(String),
    Text(String),
    Comment(String),
}

/// A tag and the byte offset where it starts.
#[derive(Debug, Clone)]
pub struct Token {
    pub tag: Tag,
    pub offset: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Normal,
    /// `<?name ... ?>`
    Xml,
    /// `<!name ...>`
    Decl,
    Script,
}

enum End {
    Open,
    SelfClosed,
}

fn is_white(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0c | b'\r')
}

/// Splits `src` into tags. Entities are decoded; `<a/>` yields an opening and a
/// closing tag. Names are lowercased and lose their namespace prefixes.
pub fn parse(src: &str) -> Vec<Token> {
    tokenize(src, false)
}

/// Like [`parse`], but keeps names as they are written.
pub fn parse_verbatim(src: &str) -> Vec<Token> {
    tokenize(src, true)
}

fn tokenize(src: &str, verbatim: bool) -> Vec<Token> {
    let mut t =
        Tokenizer { src, b: src.as_bytes(), verbatim, i: 0, text: String::new(), text_start: 0, out: Vec::new() };
    t.data();
    t.out
}

/// Lowercase name without its XML namespace prefix (the latter is not part of tagsoup).
fn local_name(name: &str) -> String {
    local_part(name).to_lowercase()
}

fn local_part(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

struct Tokenizer<'a> {
    src: &'a str,
    b: &'a [u8],
    verbatim: bool,
    i: usize,
    text: String,
    text_start: usize,
    out: Vec<Token>,
}

impl Tokenizer<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn cur_char(&self) -> Option<char> {
        self.src[self.i..].chars().next()
    }

    fn is_script_at(&self, i: usize) -> bool {
        self.b.get(i..i + 6).is_some_and(|w| w.eq_ignore_ascii_case(b"script"))
            && self.b.get(i + 6).is_none_or(|&c| is_white(c) || matches!(c, b'/' | b'>' | b'?'))
    }

    fn begin_text(&mut self) {
        if self.text.is_empty() {
            self.text_start = self.i;
        }
    }

    fn emit(&mut self, offset: usize, tag: Tag) {
        if !self.text.is_empty() {
            let text = std::mem::take(&mut self.text);
            self.out.push(Token { tag: Tag::Text(text), offset: self.text_start });
        }
        self.out.push(Token { tag, offset });
    }

    fn data(&mut self) {
        while self.i < self.b.len() {
            self.begin_text();
            match self.b[self.i] {
                b'&' => {
                    self.i += 1;
                    let mut text = std::mem::take(&mut self.text);
                    self.char_ref(None, &mut text);
                    self.text = text;
                }
                b'<' => self.tag_open(),
                _ => {
                    let end = self.b[self.i..]
                        .iter()
                        .position(|c| matches!(c, b'&' | b'<'))
                        .map_or(self.b.len(), |n| self.i + n);
                    self.text.push_str(&self.src[self.i..end]);
                    self.i = end;
                }
            }
        }
        if !self.text.is_empty() {
            let text = std::mem::take(&mut self.text);
            self.out.push(Token { tag: Tag::Text(text), offset: self.text_start });
        }
    }

    fn tag_open(&mut self) {
        let start = self.i;
        self.i += 1;
        match self.cur_char() {
            Some('!') => {
                self.i += 1;
                self.markup_decl(start);
            }
            Some('/') => {
                self.i += 1;
                self.close_tag(start);
            }
            Some(c) if c.is_alphabetic() => {
                let kind = if self.is_script_at(self.i) { Kind::Script } else { Kind::Normal };
                self.open_tag(start, "", kind);
            }
            Some('>') => {
                self.i += 1;
                self.text.push_str("<>");
            }
            Some('?') => {
                self.i += 1;
                if self.cur_char().is_some_and(char::is_alphabetic) {
                    self.open_tag(start, "?", Kind::Xml);
                } else {
                    self.text.push_str("<?");
                }
            }
            _ => self.text.push('<'),
        }
    }

    fn open_tag(&mut self, start: usize, prefix: &str, kind: Kind) {
        let name = format!("{prefix}{}", self.tag_name(kind));
        let mut attrs = Vec::new();
        let end = self.attributes(kind, &mut attrs);
        let close = if self.verbatim { name.clone() } else { local_name(&name) };
        let name = if self.verbatim {
            name
        } else if kind == Kind::Decl {
            local_part(&name).to_uppercase()
        } else {
            for (k, _) in &mut attrs {
                if k.chars().any(char::is_uppercase) {
                    *k = k.to_lowercase();
                }
            }
            close.clone()
        };
        match end {
            End::Open => {
                self.emit(start, Tag::Open(name, attrs));
                if kind == Kind::Script {
                    self.script_body();
                }
            }
            End::SelfClosed => {
                self.emit(start, Tag::Open(name, attrs));
                self.emit(start, Tag::Close(close));
            }
        }
    }

    /// Text up to `</script` or the end of the input, taken literally.
    fn script_body(&mut self) {
        let mut j = self.i;
        while j < self.b.len() && !(self.b[j..].starts_with(b"</") && self.is_script_at(j + 2)) {
            j += 1;
        }
        self.begin_text();
        self.text.push_str(&self.src[self.i..j]);
        self.i = j;
    }

    fn close_tag(&mut self, start: usize) {
        match self.cur_char() {
            Some(c) if c.is_alphabetic() || c == '?' || c == '!' => {
                let verbatim = self.verbatim;
                let name = self.tag_name(Kind::Normal);
                let name = if verbatim { name.to_string() } else { local_name(name) };
                self.attributes(Kind::Normal, &mut Vec::new());
                self.emit(start, Tag::Close(name));
            }
            Some('>') => {
                self.i += 1;
                self.text.push_str("</>");
            }
            None => self.text.push_str("</"),
            _ => self.bogus_comment(start),
        }
    }

    fn tag_name(&mut self, kind: Kind) -> &str {
        let from = self.i;
        let stop = |c: &u8| is_white(*c) || matches!(c, b'/' | b'>') || (*c == b'?' && kind == Kind::Xml);
        self.i = self.b[from..].iter().position(stop).map_or(self.b.len(), |n| from + n);
        &self.src[from..self.i]
    }

    /// Attributes up to and including the end of the tag.
    fn attributes(&mut self, kind: Kind, attrs: &mut Vec<(String, String)>) -> End {
        // Whether an attribute value may still follow the last name (`a = b`).
        let mut named = false;
        // Whether a quoted string after a stray `/` or `?` is the last name's value.
        let mut pending = false;
        loop {
            while self.peek().is_some_and(is_white) {
                self.i += 1;
            }
            let Some(c) = self.peek() else { return End::Open };
            match c {
                b'/' if kind != Kind::Xml && self.b.get(self.i + 1) == Some(&b'>') => {
                    self.i += 2;
                    return End::SelfClosed;
                }
                b'/' => {
                    self.i += 1;
                    pending |= std::mem::take(&mut named);
                }
                b'>' => {
                    self.i += 1;
                    return End::Open;
                }
                b'?' if kind == Kind::Xml => {
                    self.i += 1;
                    if self.peek() == Some(b'>') {
                        self.i += 1;
                        return End::Open;
                    }
                    pending |= std::mem::take(&mut named);
                }
                b'=' if named => {
                    self.i += 1;
                    named = false;
                    if let Some(v) = self.attr_value(kind) {
                        if let Some(last) = attrs.last_mut() {
                            last.1 = v;
                        }
                    }
                }
                b'"' | b'\'' if kind != Kind::Normal => {
                    named = false;
                    if let Some(v) = self.attr_value(kind) {
                        match attrs.last_mut() {
                            Some(last) if std::mem::take(&mut pending) => last.1 = v,
                            _ => attrs.push((String::new(), v)),
                        }
                    }
                }
                _ => {
                    let from = self.i;
                    // The first character always belongs to the name, even `=`.
                    self.i += self.cur_char().map_or(1, char::len_utf8);
                    let stop = |c: &u8| {
                        is_white(*c) || matches!(c, b'/' | b'=' | b'>') || (*c == b'?' && kind == Kind::Xml)
                    };
                    self.i = self.b[self.i..].iter().position(stop).map_or(self.b.len(), |n| self.i + n);
                    attrs.push((self.src[from..self.i].to_string(), String::new()));
                    named = true;
                    pending = false;
                }
            }
        }
    }

    fn attr_value(&mut self, kind: Kind) -> Option<String> {
        while self.peek().is_some_and(is_white) {
            self.i += 1;
        }
        let quote = match self.peek()? {
            b'>' => return None,
            b'?' if kind == Kind::Xml => return None,
            q @ (b'"' | b'\'') => {
                self.i += 1;
                Some(q)
            }
            _ => None,
        };
        let mut v = String::new();
        let mut first = true;
        while let Some(c) = self.peek() {
            match (c, quote) {
                (b'&', _) => {
                    self.i += 1;
                    self.char_ref(Some(quote), &mut v);
                }
                (c, Some(q)) if c == q => {
                    self.i += 1;
                    break;
                }
                (b'>', None) if !first => break,
                (b'?', None) if kind == Kind::Xml && !first => break,
                (c, None) if is_white(c) => break,
                _ => {
                    let ch = self.cur_char().unwrap_or('\u{fffd}');
                    v.push(ch);
                    self.i += ch.len_utf8();
                }
            }
            first = false;
        }
        Some(v)
    }

    /// A character reference whose `&` has been consumed. `attr` is set inside
    /// attribute values and holds the closing quote.
    fn char_ref(&mut self, attr: Option<Option<u8>>, out: &mut String) {
        let Some(c) = self.cur_char() else {
            out.push('&');
            return;
        };
        if c == '#' {
            let hex = matches!(self.b.get(self.i + 1), Some(b'x' | b'X'));
            let from = self.i + 1 + hex as usize;
            let is_digit = |c: &u8| if hex { c.is_ascii_hexdigit() } else { c.is_ascii_digit() };
            let len = self.b[from..].iter().take_while(|c| is_digit(c)).count();
            if len == 0 {
                out.push('&');
                return;
            }
            let digits = self.src[from..from + len].trim_start_matches('0');
            let code = if digits.is_empty() {
                Some(0)
            } else {
                u32::from_str_radix(digits, if hex { 16 } else { 10 }).ok()
            };
            out.push(match code {
                Some(n) if n <= 0x10ffff => char::from_u32(n).unwrap_or('\u{fffd}'),
                _ => '?',
            });
            self.i = from + len;
            if self.peek() == Some(b';') {
                self.i += 1;
            }
            return;
        }
        if !c.is_alphabetic() || attr.flatten().is_some_and(|q| c == q as char) {
            out.push('&');
            return;
        }
        let rest = &self.src[self.i..];
        let len = rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, ':' | '-' | '_'))).unwrap_or(rest.len());
        let name = &rest[..len];
        self.i += len;
        let semicolon = self.peek() == Some(b';');
        if semicolon {
            self.i += 1;
        }
        match entities::lookup(name, semicolon) {
            Some(t) => out.push_str(t),
            None => {
                out.push('&');
                out.push_str(name);
                if semicolon {
                    out.push(';');
                }
            }
        }
    }

    fn bogus_comment(&mut self, start: usize) {
        let end = self.src[self.i..].find('>').map_or(self.b.len(), |n| self.i + n);
        let text = self.src[self.i..end].to_string();
        self.i = (end + 1).min(self.b.len());
        self.emit(start, Tag::Comment(text));
    }

    fn markup_decl(&mut self, start: usize) {
        let rest = &self.src[self.i..];
        if rest.starts_with("--") {
            self.i += 2;
            self.comment(start);
        } else if rest.starts_with(|c: char| c.is_alphabetic()) {
            self.open_tag(start, "!", Kind::Decl);
        } else if let Some(body) = rest.strip_prefix("[CDATA[") {
            let end = body.find("]]>").unwrap_or(body.len());
            self.text.push_str(&body[..end]);
            self.i = (self.i + 7 + end + 3).min(self.b.len());
        } else {
            self.bogus_comment(start);
        }
    }

    fn comment(&mut self, start: usize) {
        let rest = &self.src[self.i..];
        let from = self.i;
        if rest.starts_with('>') || rest.starts_with("->") {
            self.i += rest.find('>').unwrap_or(0) + 1;
            return self.emit(start, Tag::Comment(String::new()));
        }
        // The comment ends at `-->` or `--!>`; `-- >` also ends it but keeps the dashes.
        let mut j = from;
        while let Some(n) = self.src[j..].find("--") {
            let dashes = j + n;
            let mut k = dashes + 2;
            while self.b.get(k) == Some(&b'-') {
                k += 1;
            }
            match self.b.get(k) {
                Some(b'>') => {
                    self.i = k + 1;
                    let text = self.src[from..k - 2].to_string();
                    return self.emit(start, Tag::Comment(text));
                }
                Some(b'!') if self.b.get(k + 1) == Some(&b'>') => {
                    self.i = k + 2;
                    let text = self.src[from..k - 2].to_string();
                    return self.emit(start, Tag::Comment(text));
                }
                Some(&c) if is_white(c) => {
                    let mut s = k;
                    while self.b.get(s).is_some_and(|c| is_white(*c)) {
                        s += 1;
                    }
                    if self.b.get(s) == Some(&b'>') {
                        self.i = s + 1;
                        let text = self.src[from..s].to_string();
                        return self.emit(start, Tag::Comment(text));
                    }
                    j = s;
                }
                _ => j = k,
            }
        }
        // Unterminated: a trailing dash or two is dropped.
        let text = self.src[from..].to_string();
        let trimmed = text.strip_suffix("--").or(text.strip_suffix('-')).unwrap_or(&text).to_string();
        self.i = self.b.len();
        self.emit(start, Tag::Comment(trimmed));
    }
}

fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

fn render_open(name: &str, attrs: &[(String, String)], shut: &str, out: &mut String) {
    out.push('<');
    out.push_str(name);
    for (k, v) in attrs {
        out.push(' ');
        out.push_str(k);
        if k.is_empty() || !v.is_empty() {
            out.push_str(if k.is_empty() { "\"" } else { "=\"" });
            escape(v, out);
            out.push('"');
        }
    }
    out.push_str(shut);
    out.push('>');
}

/// Elements written as `<x />` when empty.
const VOID: &[&str] = &["hr", "br", "img", "col", "meta", "link", "use", "path", "rect"];

/// HTML source of a run of tags. Text inside `raw` elements is not escaped.
pub fn render<'a>(tags: impl IntoIterator<Item = &'a Tag>, raw: &[&str]) -> String {
    let mut out = String::new();
    let mut raw_until: Option<&str> = None;
    let mut it = tags.into_iter().peekable();
    while let Some(t) = it.next() {
        match t {
            Tag::Open(name, attrs) => {
                let closes = matches!(it.peek(), Some(Tag::Close(n)) if n == name);
                if raw_until.is_none() && closes && VOID.contains(&name.as_str()) {
                    it.next();
                    render_open(name, attrs, " /", &mut out);
                } else {
                    render_open(name, attrs, if name.starts_with('?') { " ?" } else { "" }, &mut out);
                    if raw_until.is_none() && raw.contains(&name.as_str()) {
                        raw_until = Some(name);
                    }
                }
            }
            Tag::Close(name) => {
                out.push_str("</");
                out.push_str(name);
                out.push('>');
                if raw_until == Some(name) {
                    raw_until = None;
                }
            }
            Tag::Text(s) if raw_until.is_some() => out.push_str(s),
            Tag::Text(s) => escape(s, &mut out),
            Tag::Comment(s) => {
                out.push_str("<!--");
                out.push_str(&s.replace("-->", "-- >"));
                out.push_str("-->");
            }
        }
    }
    out
}
