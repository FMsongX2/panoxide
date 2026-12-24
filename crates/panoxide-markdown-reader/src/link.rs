//! Links, images, spans, notes, citations, automatic links and raw HTML inlines.

use crate::attr::parse_attributes;
use crate::html::{self, Kind, Tag};
use crate::inline::ESCAPABLE;
use crate::parser::{blank_at, memchr, push_str, Context, Parser};
use crate::state::normalize_label;
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, text, trim_inlines};
use panoxide_core::ext::*;
use panoxide_core::uri::{decode_entities, escape_uri, is_known_scheme, scan_email, scan_uri};
use panoxide_core::util::is_alnum;
use std::ops::Range;

type Inlines = Vec<Inline>;

/// Prefix of the raw block standing for the contents of a footnote reference
/// until all notes are known. The label and the note number follow.
pub const NOTE_PLACEHOLDER: &str = "\u{0}note";

/// Note number of citations in a footnote definition, replaced by the number of the reference.
pub const NOTE_NUM_PLACEHOLDER: i64 = -1;

impl<'s> Parser<'s, '_, '_> {
    /// Removes backslashes before punctuation and decodes character references.
    pub fn unescape(&self, s: &str) -> String {
        let all = self.has(ALL_SYMBOLS_ESCAPABLE);
        let mut out = String::with_capacity(s.len());
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            match (c, chars.peek()) {
                ('\\', Some(&n)) if n.is_ascii_punctuation() && (all || ESCAPABLE.contains(n)) => {
                    // Keep an escaped ampersand from starting a reference.
                    out.push(n);
                    if n == '&' {
                        out.push_str("amp;");
                    }
                    chars.next();
                }
                _ => out.push(c),
            }
        }
        decode_entities(&out).into_owned()
    }

    // ------------------------------------------------------------ brackets

    /// End of the tag, comment or instruction at `pos`.
    pub fn tag_at(&mut self, pos: usize) -> Option<Tag<'s>> {
        let s = &self.src[pos..];
        if self.last_end(if s.starts_with("<!--") { "-->" } else { ">" }) < pos {
            return None;
        }
        html::tag(s)
    }

    /// Offset of the `]` matching the `[` at `open`, skipping code, math, raw
    /// HTML and TeX. The text between may not contain a blank line.
    pub fn bracket_end(&mut self, open: usize) -> Option<usize> {
        if let Some(r) = self.brackets.get(&open) {
            return *r;
        }
        let b = self.src.as_bytes();
        let mut stack = vec![open];
        let mut i = open + 1;
        while i < b.len() {
            match b[i] {
                b'\\' => {
                    if self.escaped_char(i).is_none() && self.has(RAW_TEX) {
                        if let Some(end) = self.tex_inline_end(i) {
                            i = end;
                            continue;
                        }
                    }
                    i += 1;
                    i += self.src[i..].chars().next().map_or(0, char::len_utf8);
                    continue;
                }
                b'`' => {
                    let n = b[i..].iter().take_while(|c| **c == b'`').count();
                    i = self.code_end(i + n, n).unwrap_or(i + 1);
                    continue;
                }
                b'$' if self.has(TEX_MATH_DOLLARS) => {
                    if let Some((end, ..)) = self.dollar_math_at(i) {
                        i = end;
                        continue;
                    }
                }
                b'<' if self.has(RAW_HTML) => {
                    if let Some(t) = self.tag_at(i) {
                        i += t.text.len();
                        continue;
                    }
                }
                b'\n' if self.ctx.single_line || i + 1 >= b.len() || self.inline_ends(i + 1) => break,
                b'[' => stack.push(i),
                b']' => {
                    let o = stack.pop().unwrap_or(open);
                    self.brackets.insert(o, Some(i));
                    if stack.is_empty() {
                        return Some(i);
                    }
                }
                _ => {}
            }
            i += 1;
        }
        self.brackets.extend(stack.into_iter().map(|o| (o, None)));
        None
    }

    pub fn bracketed(&mut self, out: &mut Inlines) -> bool {
        if self.note_reference(out) || self.wikilink(out, false) {
            return true;
        }
        if self.has(FOOTNOTES) {
            if let Some((_, end)) = self.note_marker(self.pos) {
                // An undefined note is neither a link nor a span.
                push_str(out, &self.src[self.pos..end]);
                self.pos = end;
                self.st.note_number += 1;
                return true;
            }
        }
        let Some(close) = self.bracket_end(self.pos) else { return false };
        let known_ref = self.src.as_bytes().get(close + 1) == Some(&b'[');
        if (!known_ref && self.link_or_span(out, close, false, false)) || self.citation(out) {
            return true;
        }
        if self.link_or_span(out, close, false, true) {
            return true;
        }
        if !self.has(SHORTCUT_REFERENCE_LINKS) && self.reference_key(close + 1).is_none() {
            return false;
        }
        // Not a link: the brackets are literal, their content is parsed apart.
        self.literal_brackets(out, self.pos + 1..close);
        self.pos = close + 1;
        if let Some((open, close)) = self.reference_key(self.pos) {
            if self.byte(0) == b' ' {
                push_inline(out, Inline::Space);
            } else if open > self.pos && self.src[open..close].contains('@') {
                push_inline(out, Inline::SoftBreak);
            }
            self.pos = open;
            if self.byte(1) == b'[' && (self.has(WIKILINKS_TITLE_AFTER_PIPE) || self.has(WIKILINKS_TITLE_BEFORE_PIPE)) {
                return true;
            }
            if self.src[open..close].contains('@') && self.citation(out) {
                return true;
            }
            self.literal_brackets(out, open + 1..close);
            self.pos = close + 1;
        }
        self.optional_attributes(LINK_ATTRIBUTES);
        true
    }

    fn literal_brackets(&mut self, out: &mut Inlines, content: Range<usize>) {
        let inner = self.nested_inlines(content, self.ctx.in_link);
        push_str(out, "[");
        append_inlines(out, inner);
        push_str(out, "]");
    }

    /// The brackets of the `[key]` after link text that ends at `after`.
    fn reference_key(&mut self, after: usize) -> Option<(usize, usize)> {
        let open = if self.has(SPACED_REFERENCE_LINKS) { self.skip_ws_from(after) } else { after };
        let b = self.src.as_bytes();
        if b.get(open) != Some(&b'[') || b.get(open + 1) == Some(&b'^') && self.has(FOOTNOTES) {
            return None;
        }
        Some((open, self.bracket_end(open)?))
    }

    pub fn image(&mut self, out: &mut Inlines) -> bool {
        if self.byte(1) != b'[' || self.has(FOOTNOTES) && self.note_marker(self.pos + 1).is_some() {
            return false;
        }
        self.pos += 1;
        if self.wikilink(out, true) {
            return true;
        }
        if let Some(close) = self.bracket_end(self.pos) {
            if self.link_or_span(out, close, true, true) {
                return true;
            }
            // The notes and citations in the text have been numbered already.
            let range = self.pos + 1..close;
            if self.src[range.clone()].contains(['@', '^']) {
                self.nested_inlines(range, true);
            }
            if self.src.as_bytes().get(close + 1) == Some(&b'{') && self.has(LINK_ATTRIBUTES) {
                if let Some((_, n)) = parse_attributes(&self.src[close + 1..]) {
                    push_str(out, "!");
                    self.literal_brackets(out, self.pos + 1..close);
                    self.pos = close + 1 + n;
                    return true;
                }
            }
        }
        self.pos -= 1;
        false
    }

    /// What follows the bracketed text ending at `close`: a target,
    /// attributes or, if `refs` is set, a reference.
    fn link_or_span(&mut self, out: &mut Inlines, close: usize, image: bool, refs: bool) -> bool {
        let label = self.pos + 1..close;
        let after = close + 1;
        let target = self.src.as_bytes().get(after) == Some(&b'(') && self.closer_ahead(")", after - self.pos);
        match self.src.as_bytes().get(after) {
            Some(b'(') if target && (image || !self.ctx.in_link) => {
                if let Some((url, title, end)) = self.target(after) {
                    let url = self.rebase(url, after);
                    self.pos = end;
                    let attr = self.optional_attributes(LINK_ATTRIBUTES);
                    self.push_link(out, image, label, url, title, attr);
                    return true;
                }
            }
            Some(b'{') if !image && self.has(BRACKETED_SPANS) => {
                if let Some((attr, len)) = parse_attributes(&self.src[after..]) {
                    let inner = self.span_content(label);
                    self.pos = after + len;
                    push_inline(out, span(attr, inner));
                    return true;
                }
            }
            _ => {}
        }
        refs && self.reference_link(out, label, after, image)
    }

    fn span_content(&mut self, range: Range<usize>) -> Inlines {
        let in_link = self.ctx.in_link;
        self.nested_inlines(range, in_link)
    }

    fn nested_inlines(&mut self, range: Range<usize>, in_link: bool) -> Inlines {
        let ctx = Context {
            inline_only: true,
            in_link,
            in_double: self.ctx.in_double,
            in_single: self.ctx.in_single,
            outer_tag: self.ctx.html.last().map(|e| e.name.clone()).or_else(|| self.ctx.outer_tag.clone()),
            ..Context::default()
        };
        let line = if self.has(REBASE_RELATIVE_PATHS) { self.line_number(range.start) } else { 1 };
        let mut p = Parser::new(&self.src[range], self.st, ctx);
        p.base_line = line;
        p.inlines()
    }

    /// Makes a relative path found at `pos` relative to the working directory.
    pub fn rebase(&mut self, url: String, pos: usize) -> String {
        if !self.has(REBASE_RELATIVE_PATHS) || url.is_empty() || url.starts_with(['/', '#']) {
            return url;
        }
        let scheme = url.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')));
        if scheme.is_some_and(|n| n > 0 && url[n..].starts_with(':')) {
            return url;
        }
        let line = self.line_number(pos);
        match self.st.source_of(line).0.as_deref().and_then(|n| n.rsplit_once('/')) {
            Some((dir, _)) => format!("{dir}/{url}"),
            None => url,
        }
    }

    fn push_link(
        &mut self,
        out: &mut Inlines,
        image: bool,
        label: Range<usize>,
        mut url: String,
        title: String,
        attr: Attr,
    ) {
        let number = self.st.note_number;
        let mut inner = self.nested_inlines(label, !image || self.ctx.in_link);
        if !image {
            self.st.note_number = number;
        }
        trim_inlines(&mut inner);
        if image {
            let ext = &self.st.opts.default_image_extension;
            let file = url.rsplit('/').next().unwrap_or("");
            if !ext.is_empty() && !file.contains('.') && !url.starts_with("data:") {
                url.push('.');
                url.push_str(ext.trim_start_matches('.'));
            }
            push_inline(out, Inline::Image(attr, inner, Target(url, title)));
        } else {
            push_inline(out, Inline::Link(attr, inner, Target(url, title)));
        }
    }

    /// Skips whitespace containing at most one newline.
    fn skip_ws_from(&self, mut i: usize) -> usize {
        let b = self.src.as_bytes();
        let mut newline = false;
        loop {
            match b.get(i) {
                Some(b' ' | b'\t') => i += 1,
                Some(b'\n') if !newline => {
                    newline = true;
                    i += 1;
                }
                _ => return i,
            }
        }
    }

    /// `(url "title")` at `pos`; returns URL, title and end.
    fn target(&self, pos: usize) -> Option<(String, String, usize)> {
        let b = self.src.as_bytes();
        let mut i = self.skip_ws_from(pos + 1);
        let start = i;
        let url;
        if b.get(i) == Some(&b'<') {
            let end = i + 1 + self.src[i + 1..].find(['>', '\n'])?;
            if b[end] != b'>' {
                return None;
            }
            url = self.src[i + 1..end].to_string();
            i = end + 1;
        } else {
            let mut depth = 0;
            loop {
                match b.get(i)? {
                    b'\\' => i += 1,
                    b'(' => depth += 1,
                    b')' if depth == 0 => break,
                    b')' => depth -= 1,
                    b' ' | b'\t' | b'\n' => {
                        let j = self.skip_ws_from(i);
                        match b.get(j)? {
                            b'\n' => return None,
                            b'"' | b'\'' if b[i] != b'\t' && depth == 0 => break,
                            b')' if depth == 0 => break,
                            _ => {}
                        }
                        i = j;
                        continue;
                    }
                    _ => {}
                }
                i += self.src.get(i..)?.chars().next().map_or(1, char::len_utf8);
            }
            url = self.src[start..i].split_whitespace().collect::<Vec<_>>().join(" ");
        }
        i = self.skip_ws_from(i);
        let mut title = String::new();
        if let Some(&q @ (b'"' | b'\'')) = b.get(i) {
            let (t, end) = self.quoted_title(i, q)?;
            title = t;
            i = self.skip_ws_from(end);
        }
        (b.get(i) == Some(&b')')).then(|| (escape_uri(&self.unescape(&url)).into_owned(), title, i + 1))
    }

    /// A title between `q` characters at `pos`; returns it and its end. The
    /// title may contain words in the same quotes.
    pub fn quoted_title(&self, pos: usize, q: u8) -> Option<(String, usize)> {
        let b = self.src.as_bytes();
        let mut i = pos + 1;
        let mut inner = false;
        let mut depth = 0;
        loop {
            match b.get(i)? {
                b'\\' => i += 1,
                b'\n' if i + 1 >= b.len() || blank_at(self.src, i + 1) => return None,
                b'(' if q == b')' => depth += 1,
                b')' if depth > 0 => depth -= 1,
                c if *c == q => {
                    if inner {
                        inner = false;
                    } else if q != b')' && self.src[i + 1..].starts_with(is_alnum) {
                        if self.src[pos + 1..i].ends_with(is_alnum) {
                            return None;
                        }
                        inner = true;
                    } else {
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        let words: Vec<&str> = self.src[pos + 1..i].split(['\n', ' ', '\t']).filter(|w| !w.is_empty()).collect();
        Some((self.unescape(&words.join(" ")), i + 1))
    }

    /// `[label][key]`, `[label][]` and `[label]`.
    fn reference_link(&mut self, out: &mut Inlines, label: Range<usize>, after: usize, image: bool) -> bool {
        if self.ctx.in_link && !image {
            return false;
        }
        let mut key = label.clone();
        let mut end = after;
        let brackets = self.reference_key(after);
        let explicit = brackets.is_some();
        if let Some((open, close)) = brackets {
            end = close + 1;
            if !self.src[open + 1..close].trim().is_empty() {
                key = open + 1..close;
            }
        }
        if self.src[key.clone()].trim().is_empty() || !explicit && !self.has(SHORTCUT_REFERENCE_LINKS) {
            return false;
        }
        let known = self.st.known.clone();
        let label_key = normalize_label(&self.src[key]);
        let (url, title, attr) = match known.links.get(&label_key) {
            Some(l) => (l.url.clone(), l.title.clone(), l.attr.clone()),
            None => {
                if !self.has(IMPLICIT_HEADER_REFERENCES) {
                    return false;
                }
                match known.headings.get(&label_key) {
                    Some(id) => (format!("#{id}"), String::new(), Attr::empty()),
                    None => return false,
                }
            }
        };
        self.pos = end;
        let own = self.optional_attributes(LINK_ATTRIBUTES);
        let attr = combine_attr(attr, own);
        self.push_link(out, image, label, url, title, attr);
        true
    }

    fn wikilink(&mut self, out: &mut Inlines, image: bool) -> bool {
        let title_after = self.has(WIKILINKS_TITLE_AFTER_PIPE);
        if !(title_after || self.has(WIKILINKS_TITLE_BEFORE_PIPE)) || !self.looking_at("[[") {
            return false;
        }
        let rest = &self.rest()[2..];
        let Some(end) = rest.find("]]") else { return false };
        let body = &rest[..end];
        if body.is_empty() || body.contains('\n') {
            return false;
        }
        let (url, title) = match body.split_once('|') {
            None => (body, body),
            Some((a, b)) if title_after => (a, b),
            Some((a, b)) => (b, a),
        };
        self.pos += end + 4;
        let attr = Attr(String::new(), vec!["wikilink".into()], vec![]);
        let target = Target(url.to_string(), String::new());
        let inner = text(title);
        push_inline(out, if image { Inline::Image(attr, inner, target) } else { Inline::Link(attr, inner, target) });
        true
    }

    // ------------------------------------------------------------ notes

    /// Label and end of a `[^label]` marker at `pos`.
    pub fn note_marker(&self, pos: usize) -> Option<(&'s str, usize)> {
        let rest = self.src[pos..].strip_prefix("[^")?;
        let n = rest.find(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '^'))?;
        (n > 0 && rest.as_bytes()[n] == b']').then(|| (&rest[..n], pos + 2 + n + 1))
    }

    fn note_reference(&mut self, out: &mut Inlines) -> bool {
        if !self.has(FOOTNOTES) {
            return false;
        }
        let Some((label, end)) = self.note_marker(self.pos) else { return false };
        if !self.st.known.notes.contains(label) {
            return false;
        }
        self.st.used_notes.insert(label.to_string());
        if self.st.in_definition {
            return false;
        }
        self.pos = end;
        self.st.note_number += 1;
        let id = format!("{NOTE_PLACEHOLDER}{}", self.st.note_number);
        push_inline(out, Inline::Note(vec![Block::RawBlock(id, label.to_string())]));
        true
    }

    pub fn inline_note(&mut self, out: &mut Inlines) -> bool {
        if !self.has(INLINE_NOTES) || self.byte(1) != b'[' {
            return false;
        }
        let Some(close) = self.bracket_end(self.pos + 1) else { return false };
        // `^[a](b)^` and the like are superscripts.
        let not_note = match self.src.as_bytes().get(close + 1) {
            Some(b'{') => parse_attributes(&self.src[close + 1..]).is_some(),
            Some(b'(' | b'[') => true,
            _ => false,
        };
        if not_note {
            return false;
        }
        let range = self.pos + 2..close;
        self.st.note_number += 1;
        let outer = std::mem::replace(&mut self.st.in_note, true);
        let inner = self.nested_inlines(range, false);
        self.st.in_note = outer;
        self.pos = close + 1;
        push_inline(out, Inline::Note(vec![Block::Para(inner)]));
        true
    }

    // ------------------------------------------------------------ citations

    /// Citation key after the `@` at `pos`; returns it and its end.
    pub fn citation_key(&self, pos: usize) -> Option<(&'s str, usize)> {
        let rest = self.src[pos..].strip_prefix('@')?;
        let start = pos + 1;
        if let Some(body) = rest.strip_prefix('{') {
            let mut depth = 1;
            for (i, c) in body.char_indices() {
                match c {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some((&body[..i], start + 1 + i + 1));
                        }
                    }
                    c if c.is_whitespace() => return None,
                    _ => {}
                }
            }
            return None;
        }
        let mut end = match rest.chars().next()? {
            c if is_alnum(c) || matches!(c, '_' | '*') => c.len_utf8(),
            _ => return None,
        };
        loop {
            let tail = &rest[end..];
            let Some(c) = tail.chars().next() else { break };
            if is_alnum(c) || c == '_' {
                end += c.len_utf8();
                continue;
            }
            // Punctuation must be followed by a letter, digit or `_`, except
            // for the `://` of URLs.
            let inside = tail[c.len_utf8()..].starts_with(|d| is_alnum(d) || d == '_')
                || tail.starts_with(":/")
                || tail.starts_with("//");
            if !(":.#$%&-+?<>~/".contains(c) && inside) {
                break;
            }
            end += 1;
        }
        Some((&rest[..end], start + end))
    }

    /// `@key` or `-@key` at the current position: key, whether the author is
    /// suppressed, end.
    fn key_here(&self) -> Option<(&'s str, bool, usize)> {
        if self.word_end == self.pos {
            return None;
        }
        let suppress = self.byte(0) == b'-';
        let (key, end) = self.citation_key(self.pos + usize::from(suppress))?;
        Some((key, suppress, end))
    }

    fn cite_number(&self) -> i64 {
        if self.st.in_definition {
            NOTE_NUM_PLACEHOLDER
        } else {
            self.st.note_number
        }
    }

    fn citation_of(&self, id: &str, mode: CitationMode, prefix: Inlines, suffix: Inlines) -> Citation {
        Citation { id: id.to_string(), prefix, suffix, mode, note_num: 0, hash: 0 }
    }

    /// `prefix @key suffix` items separated by semicolons, up to a `]`.
    fn citation_list(&mut self) -> Option<Vec<Citation>> {
        let mut cites = Vec::new();
        loop {
            self.pos = self.skip_ws_from(self.pos);
            let mut prefix = Vec::new();
            if !self.inlines_until(&mut prefix, |p| p.key_here().is_some() || matches!(p.byte(0), b';' | b']')) {
                return None;
            }
            let (key, suppress, end) = self.key_here()?;
            self.pos = end;
            trim_inlines(&mut prefix);
            let suffix = self.citation_suffix()?;
            let mode = if suppress { CitationMode::SuppressAuthor } else { CitationMode::NormalCitation };
            cites.push(self.citation_of(key, mode, prefix, suffix));
            if self.byte(0) == b']' {
                return Some(cites);
            }
            self.pos += 1;
        }
    }

    /// Text up to `;` or `]`; a leading space is kept.
    fn citation_suffix(&mut self) -> Option<Inlines> {
        let mut suffix = Vec::new();
        if !self.inlines_until(&mut suffix, |p| matches!(p.byte(0), b';' | b']')) {
            return None;
        }
        while matches!(suffix.last(), Some(Inline::Space | Inline::SoftBreak)) {
            suffix.pop();
        }
        if let Some(first @ Inline::SoftBreak) = suffix.first_mut() {
            *first = Inline::Space;
        }
        Some(suffix)
    }

    fn push_cite(&mut self, out: &mut Inlines, mut cites: Vec<Citation>, start: usize) {
        let n = self.cite_number();
        for c in &mut cites {
            c.note_num = n;
        }
        let mut shown = &self.src[start..self.pos];
        let mut owned = String::new();
        if matches!(cites.first(), Some(c) if c.mode != CitationMode::NormalCitation) && !shown.starts_with('[') {
            // A textual citation is shown without `-` and braces.
            let after = self.citation_key(start + usize::from(shown.starts_with('-'))).map_or(self.pos, |k| k.1);
            owned.push('@');
            owned.push_str(&cites[0].id);
            let tail = &self.src[after..self.pos];
            if tail.starts_with('[') {
                owned.push(' ');
            }
            owned.push_str(tail);
            shown = &owned;
        }
        push_inline(out, Inline::Cite(cites, text(shown)));
    }

    /// Whether a citation starts at `pos`.
    pub fn citation_starts(&mut self, pos: usize) -> bool {
        if !self.has(CITATIONS) || !matches!(self.src.as_bytes().get(pos), Some(b'@' | b'-' | b'[')) {
            return false;
        }
        let save = self.save();
        self.pos = pos;
        let found = if self.byte(0) == b'[' { self.citation(&mut Vec::new()) } else { self.key_here().is_some() };
        self.restore(save);
        found
    }

    /// `[see @key, p. 3; @key2]`.
    fn citation(&mut self, out: &mut Inlines) -> bool {
        if !self.has(CITATIONS) {
            return false;
        }
        let Some(close) = self.bracket_end(self.pos) else { return false };
        if !self.src[self.pos..close].contains('@')
            || self.src.as_bytes().get(close + 1) == Some(&b'[') && self.bracket_end(close + 1).is_some()
        {
            return false;
        }
        let start = self.pos;
        let cites = self.attempt(|p| {
            if !p.st.in_note {
                p.st.note_number += 1;
            }
            p.pos += 1;
            let cites = p.citation_list()?;
            p.pos += 1;
            Some(cites)
        });
        match cites {
            Some(c) => {
                self.push_cite(out, c, start);
                true
            }
            None => false,
        }
    }

    /// `@key`, `-@key` and `@key [locator; @key2]`.
    pub fn textual_citation(&mut self, out: &mut Inlines) -> bool {
        if !self.has(CITATIONS) {
            return false;
        }
        let Some((key, suppress, end)) = self.key_here() else {
            if self.byte(0) == b'@' && self.word_end == self.pos {
                // An address or handle inside a word.
                if let Some((key, _)) = self.citation_key(self.pos) {
                    if !self.st.known.examples.contains_key(key) {
                        let rest = &self.src[self.pos + 1..];
                        let name = &rest[..rest.find(|c| !(is_alnum(c) || c == '_')).unwrap_or(rest.len())];
                        let n = name.trim_end_matches('_').len();
                        push_str(out, &self.src[self.pos..self.pos + 1 + n]);
                        self.pos += 1 + n;
                        return true;
                    }
                }
            }
            return false;
        };
        if self.st.found.examples.contains_key(key) {
            return false;
        }
        let start = self.pos;
        self.pos = end;
        if self.st.known.examples.contains_key(key) {
            let locator = self.attempt(|p| p.locator().map(|_| ())).is_some();
            if !locator {
                self.pos = start;
                return false;
            }
        }
        if !self.has(SHORTCUT_REFERENCE_LINKS) {
            // Without a link of this form, the brackets do not belong to anything.
            let number = self.st.note_number;
            let locator = self.attempt(|p| p.locator().map(|_| ())).is_some();
            self.st.note_number = number;
            if locator {
                self.pos = start;
                return false;
            }
        }
        if !self.st.in_note {
            self.st.note_number += 1;
        }
        let mode = if suppress { CitationMode::SuppressAuthor } else { CitationMode::AuthorInText };
        let mut cites = vec![self.citation_of(key, mode, Vec::new(), Vec::new())];
        let number = self.st.note_number;
        if let Some((suffix, more)) = self.locator() {
            cites[0].suffix = suffix;
            cites.extend(more);
        }
        self.st.note_number = number;
        self.push_cite(out, cites, start);
        true
    }

    /// The bracketed text after a textual citation, unless it is a link or span.
    fn locator(&mut self) -> Option<(Inlines, Vec<Citation>)> {
        let open = self.skip_ws_from(self.pos);
        let b = self.src.as_bytes();
        if b.get(open) != Some(&b'[') || b.get(open + 1) == Some(&b'^') {
            return None;
        }
        let close = self.bracket_end(open)?;
        if matches!(b.get(close + 1), Some(b'(' | b'[' | b'{')) {
            return None;
        }
        let key = normalize_label(&self.src[open + 1..close]);
        let known = &self.st.known;
        if self.has(SHORTCUT_REFERENCE_LINKS) && (known.links.contains_key(&key) || known.headings.contains_key(&key)) {
            return None;
        }
        self.attempt(|p| {
            p.pos = open + 1;
            if let Some(more) = p.attempt(|p| p.citation_list()) {
                p.pos += 1;
                return Some((Vec::new(), more));
            }
            let suffix = p.citation_suffix()?;
            let mut more = Vec::new();
            if p.byte(0) == b';' {
                p.pos += 1;
                more = p.citation_list()?;
            }
            p.pos += 1;
            Some((suffix, more))
        })
    }

    /// `@label` of an example list item.
    pub fn example_ref(&mut self, out: &mut Inlines) -> bool {
        if self.byte(0) != b'@' || !self.has(EXAMPLE_LISTS) {
            return false;
        }
        let rest = &self.rest()[1..];
        let n = example_label_len(rest);
        let label = &rest[..n];
        let Some(&number) = self.st.known.examples.get(label) else { return false };
        if n == 0 {
            return false;
        }
        if !self.st.found.examples.contains_key(label) {
            // A list item further down; with a locator this is a citation.
            let pos = self.pos;
            self.pos += 1 + n;
            let locator = self.attempt(|p| p.locator().map(|_| ())).is_some();
            self.pos = pos;
            if locator {
                return false;
            }
            self.st.note_number += 1;
        }
        self.pos += 1 + n;
        push_str(out, &number.to_string());
        true
    }

    // ------------------------------------------------------------ automatic links

    pub fn bare_uri(&mut self, out: &mut Inlines) -> bool {
        if self.word_end == self.pos || self.ctx.in_link {
            return false;
        }
        let rest = self.rest();
        let (len, shown, class, url) = if let Some((len, t)) = scan_uri(rest) {
            let url = escape_uri(&t).into_owned();
            (len, t, "uri", url)
        } else if let Some((len, t)) = scan_email(rest) {
            let url = format!("mailto:{}", escape_uri(&t));
            (len, t, "email", url)
        } else {
            return false;
        };
        // Probably the text of an HTML link.
        let after = rest[len..].trim_start();
        if after.get(..4).is_some_and(|t| t.eq_ignore_ascii_case("</a>")) {
            return false;
        }
        self.pos += len;
        let attr = Attr(String::new(), vec![class.into()], vec![]);
        push_inline(out, Inline::Link(attr, vec![Inline::Str(shown.into_owned())], Target(url, String::new())));
        true
    }

    /// `<http://example.com>` and `<me@example.com>`.
    fn autolink(&mut self, out: &mut Inlines) -> bool {
        let rest = &self.rest()[1..];
        let Some(n) = rest.find(|c: char| c == '>' || c.is_whitespace()) else { return false };
        if n == 0 || rest.as_bytes()[n] != b'>' {
            return false;
        }
        let body = &rest[..n];
        let scheme = memchr(b':', body.as_bytes()).filter(|&i| is_known_scheme(&body[..i]) && i + 1 < n);
        let shown = decode_entities(body);
        let (class, url) = if scheme.is_some() {
            ("uri", escape_uri(&shown).into_owned())
        } else if scan_email(&shown).is_some() {
            ("email", format!("mailto:{}", escape_uri(&shown)))
        } else {
            return false;
        };
        self.pos += n + 2;
        let own = self.optional_attributes(LINK_ATTRIBUTES);
        let attr = if own.is_empty() { Attr(String::new(), vec![class.into()], vec![]) } else { own };
        push_inline(out, Inline::Link(attr, vec![Inline::Str(shown.into_owned())], Target(url, String::new())));
        true
    }

    // ------------------------------------------------------------ HTML

    /// Something starting with `<`. `None` means that a block starts here.
    pub fn angle(&mut self, out: &mut Inlines) -> Option<bool> {
        if self.autolink(out) {
            return Some(true);
        }
        let Some(tag) = self.tag_at(self.pos) else { return Some(false) };
        if tag.name == "span" && tag.kind == Kind::Open && self.has(NATIVE_SPANS) && self.native_span(out, &tag) {
            return Some(true);
        }
        if self.html_block_tag(&tag, false) {
            return None;
        }
        if !self.has(RAW_HTML) {
            return Some(false);
        }
        self.pos += tag.text.len();
        if !self.dropped_comment(&tag) {
            push_inline(out, Inline::RawInline("html".into(), tag.text.to_string()));
        }
        Some(true)
    }

    fn native_span(&mut self, out: &mut Inlines, tag: &Tag) -> bool {
        if !self.closer_ahead_tag("</span") {
            return false;
        }
        let inner = self.attempt(|p| {
            p.pos += tag.text.len();
            let mut inner = Vec::new();
            let closes = |p: &Self| {
                p.looking_at("</") && html::tag(p.rest()).is_some_and(|t| t.kind == Kind::Close && t.name == "span")
            };
            if !p.inlines_until(&mut inner, closes) {
                return None;
            }
            p.pos += html::tag(p.rest())?.text.len();
            Some(inner)
        });
        let Some(inner) = inner else { return false };
        push_inline(out, span(tag.attr(), inner));
        true
    }

    fn closer_ahead_tag(&mut self, delim: &'static str) -> bool {
        self.closer_ahead(delim, 1)
    }
}

/// A span, using the dedicated elements for small caps and underlining.
fn span(mut attr: Attr, inner: Inlines) -> Inline {
    let mut wrap: Option<fn(Inlines) -> Inline> = None;
    let mut inner = inner;
    let has = |attr: &mut Attr, names: &[&str]| {
        let n = attr.1.len();
        attr.1.retain(|c| !names.contains(&c.as_str()));
        attr.1.len() < n
    };
    let styled = attr.2.iter().position(|(k, v)| {
        k == "style" && v.replace(' ', "").trim_end_matches(';').eq_ignore_ascii_case("font-variant:small-caps")
    });
    if let Some(i) = styled {
        attr.2.remove(i);
    }
    if has(&mut attr, &["smallcaps"]) || styled.is_some() {
        wrap = Some(Inline::SmallCaps);
    }
    if has(&mut attr, &["ul", "underline"]) {
        if let Some(w) = wrap {
            inner = vec![w(inner)];
        }
        wrap = Some(Inline::Underline);
    }
    match wrap {
        Some(w) if attr.is_empty() => w(inner),
        Some(w) => Inline::Span(attr, vec![w(inner)]),
        None => Inline::Span(attr, inner),
    }
}

/// Length of an example label: alphanumerics with single `_` or `-` between them.
pub fn example_label_len(s: &str) -> usize {
    let mut end = 0;
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let inner = matches!(c, '_' | '-') && chars.peek().is_some_and(|n| is_alnum(n.1));
        if !(is_alnum(c) || inner) {
            break;
        }
        end = i + c.len_utf8();
    }
    end
}

/// Attributes of a reference definition combined with those written at the link.
fn combine_attr(def: Attr, own: Attr) -> Attr {
    if own.is_empty() {
        return def;
    }
    if def.is_empty() {
        return own;
    }
    let id = if own.0.is_empty() { def.0 } else { own.0 };
    let mut classes = own.1;
    classes.extend(def.1);
    let mut pairs = def.2;
    pairs.retain(|(k, _)| !own.2.iter().any(|(o, _)| o == k));
    pairs.extend(own.2);
    Attr(id, classes, pairs)
}
