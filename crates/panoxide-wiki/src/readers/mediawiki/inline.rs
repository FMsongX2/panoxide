//! Inline markup.

use super::block::{code_inlines, kind, raw_element, Reader};
use super::{is_blank, next_line, template};
use crate::readers::common::builder::{self, attr, Inlines};
use crate::readers::common::chars::is_alpha;
use crate::readers::common::html::{self, Tag, TagKind};
use crate::readers::common::parse_error;
use crate::readers::common::smart::Quote;
use panoxide_core::ast::*;
use panoxide_core::uri::{decode_entities, decode_entity, escape_uri, scan_uri};
use panoxide_core::util::stringify;
use panoxide_core::{ext, Error};

/// Behavior switches, which become metadata.
const SWITCHES: [&str; 24] = [
    "ARCHIVEDTALK",
    "DISAMBIG",
    "EXPECTUNUSEDCATEGORY",
    "EXPECTUNUSEDTEMPLATE",
    "FORCETOC",
    "HIDDENCAT",
    "INDEX",
    "NEWSECTIONLINK",
    "NOCC",
    "NOCONTENTCONVERT",
    "NOEDITSECTION",
    "NOGALLERY",
    "NOGLOBAL",
    "NOINDEX",
    "NONEWSECTIONLINK",
    "NOTC",
    "NOTITLECONVERT",
    "NOTOC",
    "STATICREDIRECT",
    "TOC",
    "START",
    "END",
    "NOTALK",
    "NOSECTIONEDIT",
];

const FILE_NAMESPACES: [&str; 6] = ["file", "image", "archivo", "datei", "fichier", "bild"];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Until {
    End,
    /// The end of the line.
    Line,
    /// The end of a text that is not divided into paragraphs.
    Item,
    /// The end of a term.
    Colon,
    Heading(&'static str),
    Text(&'static str),
    Tag(&'static str),
}

pub struct InlineParser<'r, 'a, 's> {
    r: &'r Reader<'a>,
    s: &'s str,
    pub pos: usize,
    /// Whether spaces are kept.
    pub spaces: bool,
    /// The element around the paragraph.
    pub within: Option<&'s str>,
    /// Whether line breaks end the text.
    single: bool,
    quote: Quote,
    error: Option<usize>,
    /// Where closing texts occur last.
    last: Vec<(&'static str, Option<usize>)>,
}

/// Chinese characters, which do not belong to the word before them.
fn is_ideograph(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}')
}

fn is_special(c: char) -> bool {
    " \n'\"[]<=&*{}|:\\_".contains(c)
}

impl<'r, 'a, 's> InlineParser<'r, 'a, 's> {
    pub fn new(r: &'r Reader<'a>, s: &'s str, pos: usize) -> Self {
        InlineParser {
            r,
            s,
            pos,
            spaces: false,
            within: None,
            single: false,
            quote: Quote::None,
            error: None,
            last: Vec::new(),
        }
    }

    /// The error for markup that has to be closed but is not.
    pub fn result<T>(&self, out: T) -> Result<T, Error> {
        match self.error {
            Some(at) => Err(parse_error(self.s, at, "end of input")),
            None => Ok(out),
        }
    }

    pub fn rest(&self) -> &'s str {
        &self.s[self.pos..]
    }

    pub fn inlines(&mut self, until: Until) -> Inlines {
        if matches!(until, Until::Line | Until::Colon) {
            self.single = true;
        }
        let mut out = Inlines::new();
        // If the closing text is missing, it is also missing for every opener
        // of the same kind in this text.
        let closes = matches!(until, Until::Text(_) | Until::Tag(_));
        let mut seen = Vec::new();
        while let Some(c) = self.rest().chars().next() {
            if closes {
                let key = (self.s.as_ptr() as usize + self.pos, until, self.quote, self.single);
                if self.r.dead.borrow().contains(&key) {
                    break;
                }
                seen.push(key);
            }
            if self.ends(until, c) {
                // Strong text can start with the end of emphasis.
                if until == Until::Text("''") {
                    if let Some(strong) = self.strong() {
                        out.push(strong);
                        continue;
                    }
                }
                break;
            }
            match c {
                '=' if matches!(until, Until::Heading(_)) => break,
                ' ' => {
                    let rest = self.rest();
                    let n = rest.len() - rest.trim_start_matches(' ').len();
                    self.pos += n;
                    if self.spaces {
                        out.push_str(&"\u{a0}".repeat(n));
                    } else {
                        out.push(Inline::Space);
                    }
                }
                '<' if html::comment(self.rest()).is_some() => {
                    self.pos += html::comment(self.rest()).unwrap_or(0);
                    out.push(Inline::Space);
                }
                '\n' => {
                    if self.single {
                        break;
                    }
                    if until != Until::Item
                        && (self.pos + 1 >= self.s.len() || self.r.ends_paragraph(self.s, self.pos + 1))
                    {
                        break;
                    }
                    self.pos += 1;
                    // Skip lines that only have a comment.
                    while let Some(n) = html::comment(self.rest()).filter(|n| is_blank(&self.rest()[*n..])) {
                        self.pos = next_line(self.s, self.pos + n);
                    }
                    if until == Until::Item {
                        self.pos += self.rest().len() - self.rest().trim_start().len();
                    }
                    out.push(Inline::SoftBreak);
                }
                _ => {
                    if !self.inline(c, &mut out) {
                        break;
                    }
                }
            }
        }
        if closes && !self.rest().chars().next().is_some_and(|c| self.ends(until, c)) {
            self.r.dead.borrow_mut().extend(seen);
        }
        out
    }

    fn ends(&self, until: Until, c: char) -> bool {
        let rest = self.rest();
        match until {
            Until::End | Until::Line | Until::Item => false,
            Until::Colon => c == ':',
            Until::Heading(m) => rest.starts_with(m),
            Until::Text(s) => rest.starts_with(s),
            Until::Tag(name) => is_closing(rest, name),
        }
    }

    /// Reads one element. Returns `false` where a block starts.
    fn inline(&mut self, c: char, out: &mut Inlines) -> bool {
        let start = self.pos;
        let rest = self.rest();
        if !is_special(c) {
            if let Some((n, text)) = scan_uri(rest) {
                self.pos += n;
                out.push(builder::link(Inlines::str(text.clone()), escape_uri(&text), ""));
                return true;
            }
            let n = rest.find(is_special).unwrap_or(rest.len());
            self.pos += n;
            out.push_str(&rest[..n]);
            return true;
        }
        let found = match c {
            '\'' => self.marked(),
            '"' if self.r.opts.has(ext::SMART) => self.quoted(),
            '[' if rest.starts_with("[[") => {
                if let Some(done) = self.wiki_link(out) {
                    return done;
                }
                self.external_link()
            }
            '[' => self.external_link(),
            '{' if self.occurs(start, "}}") => template(rest).map(|n| {
                self.pos += n;
                Inline::RawInline("mediawiki".into(), rest[..n].to_string())
            }),
            '&' => {
                if let Some((s, n)) = decode_entity(rest) {
                    self.pos += n;
                    out.push_str(&s);
                    return true;
                }
                None
            }
            '_' => {
                let switch = SWITCHES.iter().find(|w| {
                    let r = rest.strip_prefix("__").and_then(|r| r.strip_prefix(**w));
                    r.is_some_and(|r| r.starts_with("__"))
                });
                if let Some(w) = switch {
                    self.pos += w.len() + 4;
                    self.r.switches.borrow_mut().push(w);
                    return true;
                }
                None
            }
            '<' => match self.element(out) {
                Element::Done => return true,
                Element::Block => return false,
                Element::None => None,
            },
            _ => None,
        };
        match found {
            Some(x) => out.push(x),
            None => {
                self.pos = start + c.len_utf8();
                out.push_str(&rest[..c.len_utf8()]);
            }
        }
        true
    }

    /// Whether `text` occurs at `from` or later.
    fn occurs(&mut self, from: usize, text: &'static str) -> bool {
        let found = self.last.iter().find(|(t, _)| *t == text).map(|(_, at)| *at);
        let at = found.unwrap_or_else(|| {
            let at = self.s.rfind(text);
            self.last.push((text, at));
            at
        });
        at.is_some_and(|at| at >= from)
    }

    /// Content up to the closing text, or `None` if it is not closed.
    fn enclosed(&mut self, from: usize, mark: &'static str, until: Until) -> Option<Inlines> {
        let start = self.pos;
        let closing = match until {
            Until::Text(s) => s,
            _ => "</",
        };
        if !self.occurs(from, closing) {
            return None;
        }
        let key = (self.s.as_ptr() as usize + from, mark, self.quote);
        if self.r.unclosed.borrow().contains(&key) {
            return None;
        }
        self.pos = from;
        let spaces = std::mem::replace(&mut self.spaces, false);
        let marks = (self.r.links.get(), self.r.categories.borrow().len(), self.r.switches.borrow().len());
        let content = self.inlines(until);
        self.spaces = spaces;
        if self.rest().chars().next().is_some_and(|c| self.ends(until, c)) {
            return Some(content);
        }
        self.pos = start;
        self.r.links.set(marks.0);
        self.r.categories.borrow_mut().truncate(marks.1);
        self.r.switches.borrow_mut().truncate(marks.2);
        self.r.unclosed.borrow_mut().insert(key);
        None
    }

    fn marked(&mut self) -> Option<Inline> {
        self.strong().or_else(|| {
            let start = self.pos;
            if !self.rest().starts_with("''")
                || self.rest()[2..].starts_with("''") && !self.rest()[2..].starts_with("'''")
            {
                return None;
            }
            let content = self.enclosed(start + 2, "''", Until::Text("''"))?;
            if self.pos == start + 2 {
                self.pos = start;
                return None;
            }
            self.pos += 2;
            Some(Inline::Emph(content.trimmed().0))
        })
    }

    fn strong(&mut self) -> Option<Inline> {
        if !self.rest().starts_with("'''") {
            return None;
        }
        let start = self.pos;
        let content = self.enclosed(start + 3, "'''", Until::Text("'''"))?;
        if self.pos == start + 3 {
            self.pos = start;
            return None;
        }
        self.pos += 3;
        Some(Inline::Strong(content.trimmed().0))
    }

    fn quoted(&mut self) -> Option<Inline> {
        let start = self.pos;
        let after = &self.rest()[1..];
        if self.quote == Quote::Double || after.starts_with(['"', ' ', '\n']) || after.is_empty() {
            return None;
        }
        let outer = std::mem::replace(&mut self.quote, Quote::Double);
        let content = self.enclosed(start + 1, "\"", Until::Text("\""));
        self.quote = outer;
        let content = content?;
        self.pos += 1;
        Some(Inline::Quoted(QuoteType::DoubleQuote, content.trimmed().0))
    }

    /// `[address label]`
    fn external_link(&mut self) -> Option<Inline> {
        let start = self.pos;
        let r = &self.rest()[1..];
        let (n, url) = match scan_uri(r) {
            Some((n, text)) => (n, escape_uri(&text).into_owned()),
            None => {
                let n = ["http://", "https://"].iter().find(|p| r.starts_with(**p))?.len();
                (n, r[..n].to_string())
            }
        };
        let after = &r[n..];
        if let Some(r) = after.strip_prefix(']') {
            self.pos = self.s.len() - r.len();
            self.r.links.set(self.r.links.get() + 1);
            return Some(builder::link(Inlines::str(self.r.links.get().to_string()), url, ""));
        }
        let label = after.strip_prefix(' ')?.trim_start_matches(' ');
        let content = self.enclosed(self.s.len() - label.len(), "[", Until::Text("]"));
        let Some(content) = content else {
            self.pos = start;
            return None;
        };
        self.pos += 1;
        Some(builder::link(content.trimmed(), url, ""))
    }

    /// `[[target|label]]`. `Some(true)` if something was read.
    fn wiki_link(&mut self, out: &mut Inlines) -> Option<bool> {
        let start = self.pos;
        if !self.occurs(start, "]]") {
            return None;
        }
        let r = &self.rest()[2..];
        let n = r.find(['|', ']'])?;
        let raw = &r[..n];
        if raw.contains("\n\n") {
            return None;
        }
        if let Some((namespace, name)) = raw.split_once(':') {
            if FILE_NAMESPACES.contains(&namespace.to_ascii_lowercase().as_str()) {
                self.pos += 2 + raw.len();
                if let Some(image) = self.image(name) {
                    out.push(image);
                    return Some(true);
                }
                self.pos = start;
            }
        }
        let words: Vec<&str> = raw.split_whitespace().collect();
        let page = words.join(" ");
        self.pos += 2 + n;
        let label = if self.rest().starts_with("]]") {
            Inlines::text(&page)
        } else if self.rest().starts_with("|]]") {
            self.pos += 1;
            let name = page.strip_prefix(':').unwrap_or(&page);
            if page.starts_with(':') {
                Inlines::text(name)
            } else {
                name.split_once(':').map(|(_, n)| Inlines::text(n)).unwrap_or_default()
            }
        } else if self.rest().starts_with('|') {
            let from = self.pos + 1;
            let found = self.enclosed(from, "[[", Until::Text("]"));
            if found.is_none() || !self.rest().starts_with("]]") {
                self.pos = start;
                return None;
            }
            found?
        } else {
            self.pos = start;
            return None;
        };
        self.pos += 2;
        let title = stringify(&label.0);
        let mut target = page.replace(' ', "_");
        while target.contains("__") {
            target = target.replace("__", "_");
        }
        let mut label = label;
        let rest = self.rest();
        let trail = rest.find(|c| !is_alpha(c) || is_ideograph(c)).unwrap_or(rest.len());
        if trail > 0 {
            label.push_str(&rest[..trail]);
            self.pos += trail;
        }
        let link = Inline::Link(attr("", &["wikilink"], &[]), label.0, Target(target, title));
        if raw.starts_with("Category:") {
            self.r.categories.borrow_mut().push(link);
        } else {
            out.push(link);
        }
        Some(true)
    }

    /// The rest of an image after its name, which ends at the first bar.
    fn image(&mut self, name: &str) -> Option<Inline> {
        let name = name.trim().replace(' ', "_");
        let mut a = Attr::empty();
        let mut content = None;
        while let Some(r) = self.rest().strip_prefix('|') {
            if let Some(n) = image_option(r, &mut a) {
                self.pos += 1 + n;
                if self.rest().starts_with('|') {
                    continue;
                }
                break;
            }
            content = Some(self.enclosed(self.pos + 1, "File", Until::Text("]]"))?);
            break;
        }
        if !self.rest().starts_with("]]") {
            return None;
        }
        self.pos += 2;
        let alt = content.unwrap_or_else(|| Inlines::str(name.clone()));
        let title = stringify(&alt.0);
        Some(Inline::Image(a, alt.0, Target(name, title)))
    }

    /// The content of an element that has to be closed.
    fn content(&mut self, n: usize, name: &'static str) -> Option<Inlines> {
        let single = self.single;
        let content = self.enclosed(self.pos + n, name, Until::Tag(name));
        self.single = single;
        let content = content?;
        self.pos += html::tag(self.rest())?.1;
        Some(content)
    }

    fn element(&mut self, out: &mut Inlines) -> Element {
        let rest = self.rest();
        let Some((mut tag, n)) = html::tag(rest) else { return Element::None };
        if matches!(tag.name.as_str(), "ref" | "nowiki" | "hask") && !tag.closing {
            // Slashes are only allowed at the end.
            let end = rest.find('>').unwrap_or(0);
            let empty = rest[..end].ends_with('/');
            if empty && tag.name == "nowiki" && self.spaces && raw_element(&rest[n..], "nowiki").is_some() {
                // In preformatted lines the slash is ignored.
                tag.self_closing = false;
            } else if empty != tag.self_closing || (empty && end + 1 != n) || (!empty && rest[..n].contains('/')) {
                return Element::None;
            }
        }
        let raw = |parser: &mut Self| {
            let (text, end) = raw_element(&rest[n..], &tag.name)?;
            parser.pos += n + end;
            Some(text)
        };
        if tag.closing {
            return match tag.name.as_str() {
                // These are errors.
                "nowiki" | "ref" | "hask" => Element::Block,
                _ => self.other_tag(&tag, n, out),
            };
        }
        if tag.self_closing {
            let code = |class: &str| Some(Inline::Code(attr("", &[class], &[]), String::new()));
            let empty = match tag.name.as_str() {
                "nowiki" | "hask" | "code" | "tt" => None,
                "ref" => Some(Inline::Note(Vec::new())),
                "math" => Some(Inline::Math(MathType::InlineMath, String::new())),
                "samp" => code("sample"),
                "var" => code("variable"),
                "sup" => Some(Inline::Superscript(Vec::new())),
                "sub" => Some(Inline::Subscript(Vec::new())),
                "del" | "strike" => Some(Inline::Strikeout(Vec::new())),
                "kbd" | "mark" => Some(Inline::Span(attr("", &[&tag.name], &[]), Vec::new())),
                _ => return self.other_tag(&tag, n, out),
            };
            self.pos += n;
            if let Some(i) = empty {
                out.push(i);
            }
            return Element::Done;
        }
        let found = match tag.name.as_str() {
            "nowiki" => match raw(self) {
                Some(text) => {
                    let text = decode_entities(text);
                    let mut pieces = Inlines::new();
                    for (i, line) in text.split('\n').enumerate() {
                        if i > 0 {
                            pieces.push(if self.spaces { Inline::LineBreak } else { Inline::SoftBreak });
                        }
                        if self.spaces {
                            pieces.push_str(&line.replace(' ', "\u{a0}"));
                        } else {
                            pieces.push_text(line);
                        }
                    }
                    out.append(pieces);
                    return Element::Done;
                }
                None => None,
            },
            "math" => raw(self).map(|t| Inline::Math(MathType::InlineMath, t.trim().to_string())),
            "hask" => raw(self).map(|t| Inline::Code(attr("", &["haskell"], &[]), t.to_string())),
            "samp" => raw(self).map(|t| Inline::Code(attr("", &["sample"], &[]), t.to_string())),
            "var" => raw(self).map(|t| Inline::Code(attr("", &["variable"], &[]), t.to_string())),
            "code" | "tt" => {
                let name = if tag.name == "code" { "code" } else { "tt" };
                // Quotation marks in code stay as they are.
                let quote = std::mem::replace(&mut self.quote, Quote::Double);
                let content = self.content(n, name);
                self.quote = quote;
                match content {
                    Some(ils) if ils.is_empty() => return Element::Done,
                    Some(ils) => {
                        out.append(code_inlines(ils.trimmed().0));
                        return Element::Done;
                    }
                    None => None,
                }
            }
            "sup" => self.content(n, "sup").map(|i| Inline::Superscript(i.0)),
            "sub" => self.content(n, "sub").map(|i| Inline::Subscript(i.0)),
            "del" => self.content(n, "del").map(|i| Inline::Strikeout(i.0)),
            "strike" => self.content(n, "strike").map(|i| Inline::Strikeout(i.trimmed().0)),
            "kbd" => self.content(n, "kbd").map(|i| Inline::Span(attr("", &["kbd"], &[]), i.0)),
            "mark" => self.content(n, "mark").map(|i| Inline::Span(attr("", &["mark"], &[]), i.0)),
            "ref" => self.note(n).map(Inline::Note),
            _ => None,
        };
        match found {
            Some(i) => {
                out.push(i);
                Element::Done
            }
            None if tag.name == "math" => Element::None,
            None => self.other_tag(&tag, n, out),
        }
    }

    /// The blocks of a note after its opening tag of length `n`.
    fn note(&mut self, n: usize) -> Option<Vec<Block>> {
        let start = self.pos + n;
        let address = self.s.as_ptr() as usize + start;
        let key = (address, "ref", self.quote);
        if !(self.occurs(start, "</ref") || self.occurs(start, "</REF")) || self.r.unclosed.borrow().contains(&key) {
            return None;
        }
        let mut inner = Reader::new(self.r.opts, self.r.root);
        inner.links.set(self.r.links.get());
        inner.unclosed.swap(&self.r.unclosed);
        inner.dead.swap(&self.r.dead);
        let mut pos = start;
        let blocks = inner.blocks(self.s, &mut pos, Some("ref"));
        inner.unclosed.swap(&self.r.unclosed);
        inner.dead.swap(&self.r.dead);
        let end = html::tag(&self.s[pos..]).filter(|(t, _)| t.closing && t.name == "ref").map(|(_, n)| pos + n);
        let (Ok(mut blocks), Some(end)) = (blocks, end) else {
            self.r.unclosed.borrow_mut().insert(key);
            return None;
        };
        if let [b @ Block::Para(_)] = blocks.as_mut_slice() {
            if let Block::Para(ils) = std::mem::replace(b, Block::HorizontalRule) {
                *b = Block::Plain(ils);
            }
        }
        self.r.links.set(inner.links.get());
        self.r.categories.borrow_mut().append(&mut inner.categories.borrow_mut());
        self.r.switches.borrow_mut().append(&mut inner.switches.borrow_mut());
        self.pos = end;
        Some(blocks)
    }

    fn other_tag(&mut self, tag: &Tag, n: usize, out: &mut Inlines) -> Element {
        if tag.name == "br" && !tag.closing {
            self.pos += n;
            let rest = self.rest().trim_start_matches(' ');
            if let Some(next) = rest.strip_prefix('\n') {
                let at = self.s.len() - next.len();
                if at < self.s.len() && !self.r.ends_paragraph(self.s, at) && !self.single {
                    self.pos = at;
                }
            }
            out.push(Inline::LineBreak);
            return Element::Done;
        }
        if self.within.is_some_and(|w| tag.closing && w == tag.name) {
            return Element::Block;
        }
        match kind(&tag.name) {
            Some(TagKind::Block) => Element::Block,
            Some(_) => {
                let rest = self.rest();
                self.pos += n;
                out.push(Inline::RawInline("html".into(), rest[..n].to_string()));
                Element::Done
            }
            None => Element::None,
        }
    }
}

enum Element {
    Done,
    /// A block starts here.
    Block,
    None,
}

fn is_closing(s: &str, name: &str) -> bool {
    s.starts_with("</") && html::tag(s).is_some_and(|(t, _)| t.closing && t.name == name)
}

/// Length of the image option at the start of `s`; sizes are added to `a`.
/// Text after the name of an option makes the whole image invalid.
fn image_option(s: &str, a: &mut Attr) -> Option<usize> {
    const NAMES: [&str; 18] = [
        "border",
        "frameless",
        "frame",
        "thumbnail",
        "thumb",
        "upright",
        "left",
        "right",
        "center",
        "none",
        "baseline",
        "middle",
        "sub",
        "super",
        "text-top",
        "text-bottom",
        "top",
        "bottom",
    ];
    if let Some(name) = NAMES.iter().find(|n| s.starts_with(**n)) {
        return Some(name.len());
    }
    if ["link=", "alt=", "page=", "class="].iter().any(|k| s.starts_with(k)) {
        return Some(s.find(['|', ']']).unwrap_or(s.len()));
    }
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let w = digits(s);
    let mut n = w;
    let mut h = None;
    if s[w..].starts_with('x') {
        let len = digits(&s[w + 1..]);
        h = Some(&s[w + 1..w + 1 + len]).filter(|h| !h.is_empty());
        h?;
        n += 1 + len;
    }
    if n == 0 || !s[n..].starts_with("px") {
        return None;
    }
    a.2.push(("width".into(), s[..w].to_string()));
    a.2.extend(h.map(|h| ("height".to_string(), h.to_string())));
    Some(n + 2)
}
