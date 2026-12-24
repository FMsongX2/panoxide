//! Inline elements other than links, citations and spans.

use crate::abbrev::is_abbreviation;
use crate::attr::{parse_attributes, parse_raw_attribute};
use crate::parser::{blank_at, is_blank, line_at, push_str, Context, Parser};
use crate::state::MAX_DEPTH;
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline};
use panoxide_core::ext::*;
use panoxide_core::uri::decode_entity;
use panoxide_core::util::is_alnum;

type Inlines = Vec<Inline>;

/// Characters `\` can escape without `all_symbols_escapable`.
pub const ESCAPABLE: &str = "\\`*_{}[]()>#+-.!";

impl<'s> Parser<'s, '_, '_> {
    /// Parses a separate piece of text as inlines, in the same quote context.
    pub fn sub_inlines(&mut self, text: &str) -> Inlines {
        let ctx = Context {
            inline_only: true,
            in_double: self.ctx.in_double,
            in_single: self.ctx.in_single,
            ..Context::default()
        };
        let line = if self.has(REBASE_RELATIVE_PATHS) { self.line_number(self.pos) } else { 1 };
        let mut p = Parser::new(text, self.st, ctx);
        p.base_line = line;
        p.inlines()
    }

    /// Parses inlines until nothing more can be parsed (end of the paragraph).
    pub fn inlines(&mut self) -> Inlines {
        let mut out = Vec::new();
        while self.inline(&mut out) {}
        out
    }

    /// Parses inlines until `stop` holds or nothing more can be parsed;
    /// returns whether `stop` was reached.
    pub fn inlines_until(&mut self, out: &mut Inlines, stop: impl Fn(&Self) -> bool) -> bool {
        loop {
            if stop(self) {
                return true;
            }
            if !self.inline(out) {
                return false;
            }
        }
    }

    /// Parses one inline element into `out`. Fails at the end of a paragraph.
    pub fn inline(&mut self, out: &mut Inlines) -> bool {
        if self.at_end() || self.st.depth > MAX_DEPTH {
            if !self.at_end() {
                return self.literal_char(out);
            }
            return false;
        }
        self.st.depth += 1;
        let r = self.inline_inner(out);
        self.st.depth -= 1;
        r
    }

    fn inline_inner(&mut self, out: &mut Inlines) -> bool {
        let c = self.byte(0);
        if matches!(c, b' ' | b'\t' | b'\n') {
            return self.whitespace(out);
        }
        if self.has(AUTOLINK_BARE_URIS) && self.bare_uri(out) {
            return true;
        }
        let done = match c {
            b'`' => self.code(out),
            b'*' | b'_' => self.emphasis(out, c),
            b'[' => self.bracketed(out),
            b'!' => self.image(out),
            b'^' => self.inline_note(out) || self.superscript(out),
            b'~' => self.strikeout(out) || self.subscript(out),
            b'=' => self.mark(out),
            b'$' => self.dollar_math(out),
            b'<' => match self.angle(out) {
                Some(done) => done,
                None => return false,
            },
            b'\\' => {
                self.backslash_math(out) || self.escaped(out) || {
                    match self.raw_tex_inline(out) {
                        Some(done) => done,
                        None => return false,
                    }
                }
            }
            b'@' | b'-' if self.example_ref(out) || self.textual_citation(out) => true,
            b'&' => self.entity(out),
            b':' => self.emoji(out),
            _ => false,
        };
        if done || (self.has(SMART) && self.smart(out, c)) {
            return true;
        }
        self.word(out) || self.literal_char(out)
    }

    fn literal_char(&mut self, out: &mut Inlines) -> bool {
        let Some(c) = self.rest().chars().next() else { return false };
        self.pos += c.len_utf8();
        push_str(out, c.encode_utf8(&mut [0; 4]));
        true
    }

    /// A run of alphanumerics and single periods; known abbreviations bind the
    /// following space.
    fn word(&mut self, out: &mut Inlines) -> bool {
        let rest = self.rest();
        let mut end = 0;
        let mut chars = rest.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            let ok = is_alnum(c) || (c == '.' && !matches!(chars.peek(), Some((_, '.'))));
            if !ok {
                break;
            }
            end = i + c.len_utf8();
        }
        if end == 0 {
            return false;
        }
        let w = &rest[..end];
        push_str(out, w);
        self.pos += end;
        self.word_end = self.pos;
        if self.has(SMART) && w.ends_with('.') && is_abbreviation(w, &self.st.opts.abbreviations) {
            let after = rest[end..].trim_start_matches([' ', '\t']);
            let at = self.src.len() - after.len();
            if after.len() < rest.len() - end
                && !after.is_empty()
                && !(after.starts_with('\n') && after.len() + 1 < rest.len() - end && !is_blank(line_at(after, 1)))
                && !self.citation_starts(at)
            {
                self.pos = at;
                push_str(out, "\u{a0}");
            }
        }
        true
    }

    // ------------------------------------------------------------ whitespace

    /// Spaces, soft and hard line breaks.
    fn whitespace(&mut self, out: &mut Inlines) -> bool {
        let start = self.pos;
        let n = self.skip_spaces();
        if self.byte(0) != b'\n' {
            push_inline(out, Inline::Space);
            self.space_end = self.pos;
            return true;
        }
        if n >= 2 && self.pos + 1 == self.src.len() && !self.ctx.inline_only && !self.ctx.single_line {
            self.pos += 1;
            push_inline(out, Inline::LineBreak);
            return true;
        }
        if self.ctx.single_line || !self.end_line() {
            // Trailing spaces belong to the end of the paragraph.
            if n > 0 {
                push_inline(out, Inline::Space);
                return true;
            }
            self.pos = start;
            return false;
        }
        if n >= 2 || self.has(HARD_LINE_BREAKS) {
            push_inline(out, Inline::LineBreak);
        } else if !self.has(IGNORE_LINE_BREAKS) {
            push_inline(out, Inline::SoftBreak);
        } else if n > 0 || self.src[..self.pos].ends_with([' ', '\t']) {
            push_inline(out, Inline::Space);
        }
        true
    }

    /// Crosses a newline inside a paragraph. Fails without moving when the
    /// paragraph ends there.
    pub fn end_line(&mut self) -> bool {
        if self.byte(0) != b'\n' {
            return false;
        }
        let next = self.pos + 1;
        let line = line_at(self.src, next);
        // The last line of a piece of inline text has no newline of its own.
        let last = self.ctx.inline_only && next + line.len() == self.src.len();
        if next >= self.src.len() {
            return false;
        }
        if !last && (next >= self.src.len() || is_blank(line)) || self.interrupts_paragraph(next) {
            return false;
        }
        self.pos = next;
        self.skip_spaces();
        true
    }

    // ------------------------------------------------------------ code

    /// The end of the backtick run closing one of length `n`, searching from `from`.
    pub fn code_end(&mut self, from: usize, n: usize) -> Option<usize> {
        // The search failed from an earlier position in the same paragraph.
        if self.no_code_end.get(&n).is_some_and(|r| r.contains(&from)) {
            return None;
        }
        let b = self.src.as_bytes();
        let mut i = from;
        while i < b.len() {
            match b[i] {
                b'`' => {
                    let m = b[i..].iter().take_while(|c| **c == b'`').count();
                    i += m;
                    if m == n {
                        return Some(i);
                    }
                }
                b'\n' => {
                    i += 1;
                    if i < b.len() && self.inline_ends(i) {
                        break;
                    }
                }
                _ => i += 1,
            }
        }
        self.no_code_end.insert(n, from..i);
        None
    }

    /// Whether code spans and link texts cannot go on in the line at `pos`:
    /// it is blank or starts a list item inside of a list.
    pub fn inline_ends(&self, pos: usize) -> bool {
        blank_at(self.src, pos) || self.ctx.in_list && self.item_starts(pos)
    }

    fn code(&mut self, out: &mut Inlines) -> bool {
        let n = self.run(b'`');
        let start = self.pos + n;
        let Some(end) = self.code_end(start, n) else { return false };
        let text = self.src[start..end - n].replace('\n', " ");
        let text = text.trim_matches([' ', '\t']);
        self.pos = end;
        if self.has(RAW_ATTRIBUTE) {
            if let Some((format, len)) = parse_raw_attribute(self.rest()) {
                self.pos += len;
                push_inline(out, Inline::RawInline(format, text.to_string()));
                return true;
            }
        }
        let attr = self.optional_attributes(INLINE_CODE_ATTRIBUTES);
        push_inline(out, Inline::Code(attr, text.to_string()));
        true
    }

    /// Attributes at the current position when `ext` allows them.
    pub fn optional_attributes(&mut self, ext: Extension) -> Attr {
        if self.byte(0) == b'{' && self.has(ext) {
            if let Some((attr, len)) = parse_attributes(self.rest()) {
                self.pos += len;
                return attr;
            }
        }
        Attr::empty()
    }

    // ------------------------------------------------------------ emphasis

    /// Whether `n` closing delimiters start here.
    fn closes(&self, c: u8, n: usize) -> bool {
        self.run(c) >= n
            && !(c == b'_' && self.has(INTRAWORD_UNDERSCORES) && self.src[self.pos + n..].starts_with(is_alnum))
    }

    fn emphasis(&mut self, out: &mut Inlines, c: u8) -> bool {
        if c == b'_' && self.word_end == self.pos && self.has(INTRAWORD_UNDERSCORES) {
            return false;
        }
        let n = self.run(c);
        let start = self.pos;
        self.pos += n;
        let spaced = matches!(self.byte(0), b' ' | b'\t');
        if n > 3 || spaced {
            push_str(out, &self.src[start..self.pos]);
            if spaced {
                self.whitespace(out);
                self.space_end = crate::parser::NOWHERE;
            }
            return true;
        }
        match n {
            1 => self.emph(out, c, Vec::new()),
            2 => self.strong(out, c, Vec::new()),
            _ => self.strong_emph(out, c),
        }
        true
    }

    fn close(&mut self, n: usize) {
        self.pos += n;
        self.word_end = self.pos;
    }

    fn strong_emph(&mut self, out: &mut Inlines, c: u8) {
        let mut inner = Vec::new();
        if self.inlines_until(&mut inner, |p| p.closes(c, 1)) {
            if self.closes(c, 3) {
                self.close(3);
                return push_inline(out, Inline::Strong(vec![Inline::Emph(inner)]));
            }
            if self.closes(c, 2) {
                self.close(2);
                return self.emph(out, c, vec![Inline::Strong(inner)]);
            }
            self.close(1);
            return self.strong(out, c, vec![Inline::Emph(inner)]);
        }
        push_str(out, if c == b'*' { "***" } else { "___" });
        append_inlines(out, inner);
    }

    /// Text after `**`, up to a closing `**`. `inner` was already parsed.
    fn strong(&mut self, out: &mut Inlines, c: u8, mut inner: Inlines) {
        if self.inlines_until(&mut inner, |p| p.closes(c, 2)) {
            self.close(2);
            return push_inline(out, Inline::Strong(inner));
        }
        push_str(out, if c == b'*' { "**" } else { "__" });
        append_inlines(out, inner);
    }

    /// Text after `*`, up to a closing `*`; `**` inside opens strong emphasis.
    fn emph(&mut self, out: &mut Inlines, c: u8, mut inner: Inlines) {
        loop {
            if !self.inlines_until(&mut inner, |p| p.closes(c, 1)) {
                push_str(out, if c == b'*' { "*" } else { "_" });
                return append_inlines(out, inner);
            }
            if self.byte(1) == c && self.st.depth <= MAX_DEPTH {
                self.pos += 2;
                if !self.closes(c, 1) {
                    self.st.depth += 1;
                    self.strong(&mut inner, c, Vec::new());
                    self.st.depth -= 1;
                    continue;
                }
                self.pos -= 2;
            }
            self.close(1);
            return push_inline(out, Inline::Emph(inner));
        }
    }

    // ------------------------------------------------------------ delimited spans

    /// Whether `delim` occurs between the current position and the end of the
    /// paragraph text; remembers failures so repeated searches stay linear.
    pub fn closer_ahead(&mut self, delim: &'static str, skip: usize) -> bool {
        self.closer_where(delim, delim, skip, |_, _| true)
    }

    /// Like [`Self::closer_ahead`] for delimiters that `ok` accepts, given the
    /// text and the offset in it; `key` tells different conditions apart.
    fn closer_where(
        &mut self,
        key: &'static str,
        delim: &'static str,
        skip: usize,
        ok: impl Fn(&str, usize) -> bool,
    ) -> bool {
        let from = self.pos + skip;
        if let Some(&(a, b)) = self.no_closer.get(key) {
            if a <= from && from < b {
                return false;
            }
        }
        let mut i = from.min(self.src.len());
        while let Some(n) = self.src[i..].find(|c| c == '\n' || delim.starts_with(c)) {
            i += n;
            if self.src.as_bytes()[i] == b'\n' {
                i += 1;
                if blank_at(self.src, i) {
                    break;
                }
            } else if self.src[i..].starts_with(delim) && ok(self.src, i) {
                return true;
            } else {
                i += 1;
            }
        }
        self.no_closer.insert(key, (from, i));
        false
    }

    /// `delim` content `delim`, where the content starts with a non-space.
    fn delimited(&mut self, delim: &'static str) -> Option<Inlines> {
        let n = delim.len();
        if !self.looking_at(delim)
            || self.src[self.pos + n..].starts_with(&delim[..1])
            || self.src[self.pos + n..].chars().next().is_none_or(char::is_whitespace)
            || !self.closer_where(delim, delim, n, |l, i| !l[..i].ends_with([' ', '\t']))
            || self.st.depth >= MAX_DEPTH
            || self.unclosed.contains(&self.pos)
        {
            return None;
        }
        let start = self.pos;
        self.st.depth += 1;
        let inner = self.attempt(|p| {
            p.pos += n;
            let mut inner = Vec::new();
            // A delimiter after a space neither closes nor is part of the content.
            let closed = p.inlines_until(&mut inner, |p| p.looking_at(delim)) && p.space_end != p.pos;
            panoxide_core::builder::trim_inlines(&mut inner);
            if !closed || inner.is_empty() {
                return None;
            }
            p.pos += n;
            Some(inner)
        });
        self.st.depth -= 1;
        if inner.is_none() {
            self.unclosed.insert(start);
        }
        inner
    }

    fn strikeout(&mut self, out: &mut Inlines) -> bool {
        if !self.has(STRIKEOUT) {
            return false;
        }
        if self.looking_at("~~~") && !self.has(SUBSCRIPT) && !self.has(SHORT_SUBSUPERSCRIPTS) {
            let n = self.run(b'~');
            push_str(out, &self.rest()[..n]);
            self.pos += n;
            return true;
        }
        let Some(inner) = self.delimited("~~") else { return false };
        push_inline(out, Inline::Strikeout(inner));
        true
    }

    fn mark(&mut self, out: &mut Inlines) -> bool {
        if !self.has(MARK) {
            return false;
        }
        let Some(inner) = self.delimited("==") else { return false };
        push_inline(out, Inline::Span(Attr(String::new(), vec!["mark".into()], vec![]), inner));
        true
    }

    fn superscript(&mut self, out: &mut Inlines) -> bool {
        self.script(out, "^", SUPERSCRIPT, Inline::Superscript)
    }

    fn subscript(&mut self, out: &mut Inlines) -> bool {
        self.script(out, "~", SUBSCRIPT, Inline::Subscript)
    }

    /// `~sub~` and `^sup^`; the content cannot contain spaces.
    fn script(&mut self, out: &mut Inlines, delim: &'static str, ext: Extension, make: fn(Inlines) -> Inline) -> bool {
        let long =
            if self.has(ext) && self.closer_ahead(delim, 1) { self.script_text(delim.as_bytes()[0]) } else { None };
        if let Some(inner) = long {
            push_inline(out, make(inner));
            return true;
        }
        if self.has(SHORT_SUBSUPERSCRIPTS) {
            let rest = &self.rest()[1..];
            let n = rest.find(|c| !is_alnum(c)).unwrap_or(rest.len());
            if n > 0 {
                self.pos += 1 + n;
                push_inline(out, make(vec![Inline::Str(rest[..n].to_string())]));
                return true;
            }
        }
        false
    }

    /// Script content is delimited first and parsed afterwards. Spaces are
    /// only allowed inside attributes and when escaped.
    fn script_text(&mut self, delim: u8) -> Option<Inlines> {
        let mut text = String::new();
        let mut i = self.pos + 1;
        loop {
            let c = self.src[i..].chars().next()?;
            match c {
                _ if c == delim as char => break,
                ' ' | '\t' | '\n' => return None,
                '\\' => {
                    if let Some(e) = self.escaped_char(i) {
                        text.push(if e == ' ' { '\u{a0}' } else { e });
                        i += 1 + e.len_utf8();
                        continue;
                    }
                    if self.src.as_bytes().get(i + 1) == Some(&b'\n') {
                        return None;
                    }
                }
                '&' => {
                    if let Some((e, n)) = decode_entity(&self.src[i..]) {
                        text.push_str(&e);
                        i += n;
                        continue;
                    }
                }
                '{' => {
                    if let Some((_, n)) = parse_attributes(&self.src[i..]) {
                        text.push_str(&self.src[i..i + n]);
                        i += n;
                        continue;
                    }
                }
                _ => {}
            }
            text.push(c);
            i += c.len_utf8();
        }
        let inner = self.sub_inlines(&text);
        self.pos = i + 1;
        Some(inner)
    }

    // ------------------------------------------------------------ math

    /// End of the math text starting at `from` and closed by `close`.
    fn math_end(&self, from: usize, close: &str, inline: bool) -> Option<usize> {
        let b = self.src.as_bytes();
        let mut i = from;
        let mut prev_space = false;
        let mut depth = 0u32;
        while i < b.len() {
            if depth == 0 && b[i..].starts_with(close.as_bytes()) && !(inline && prev_space) {
                return Some(i);
            }
            prev_space = matches!(b[i], b' ' | b'\t' | b'\n');
            match b[i] {
                b'\\' if inline && self.src[i..].starts_with("\\text{") => {
                    i = self.balanced_braces(i + 5)?;
                }
                b'\\' => {
                    i += 1;
                    i += self.src[i..].chars().next().map_or(0, char::len_utf8);
                }
                b'%' => i += line_at(self.src, i).len(),
                b'\n' if i + 1 >= b.len() || blank_at(self.src, i + 1) => return None,
                b'$' if depth == 0 && inline && close == "$" => return None,
                c => {
                    match c {
                        b'{' => depth += 1,
                        b'}' => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                    i += 1;
                }
            }
        }
        None
    }

    /// End of the `{...}` group at `i`, which may contain nested groups.
    fn balanced_braces(&self, mut i: usize) -> Option<usize> {
        let b = self.src.as_bytes();
        let mut depth = 0;
        while i < b.len() {
            match b[i] {
                b'\\' => i += 1,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i + 1);
                    }
                }
                b'\n' if i + 1 >= b.len() || blank_at(self.src, i + 1) => return None,
                _ => {}
            }
            i += 1;
        }
        None
    }

    fn push_math(&mut self, out: &mut Inlines, kind: MathType, text: &str) {
        let trimmed = text.trim_matches([' ', '\t', '\n']);
        // Keep the space of a final `\ `.
        let end = trimmed.as_ptr() as usize - text.as_ptr() as usize + trimmed.len();
        let trimmed =
            if trimmed.ends_with('\\') && end < text.len() { &text[end - trimmed.len()..end + 1] } else { trimmed };
        let text = self.st.expand_macros(trimmed, false);
        push_inline(out, Inline::Math(kind, text));
    }

    /// `$inline$` and `$$display$$` math; returns its end, kind and text range.
    pub fn dollar_math_at(&self, pos: usize) -> Option<(usize, MathType, std::ops::Range<usize>)> {
        let b = self.src.as_bytes();
        if b.get(pos + 1) == Some(&b'$') {
            if let Some(end) = self.math_end(pos + 2, "$$", false) {
                if end > pos + 2 {
                    return Some((end + 2, MathType::DisplayMath, pos + 2..end));
                }
            }
            return None;
        }
        if b.get(pos + 1).is_none_or(|c| matches!(c, b' ' | b'\t' | b'\n')) {
            return None;
        }
        let end = self.math_end(pos + 1, "$", true)?;
        if b.get(end + 1).is_some_and(u8::is_ascii_digit) {
            return None;
        }
        Some((end + 1, MathType::InlineMath, pos + 1..end))
    }

    fn dollar_math(&mut self, out: &mut Inlines) -> bool {
        if !self.has(TEX_MATH_DOLLARS) {
            return false;
        }
        let Some((end, kind, range)) = self.dollar_math_at(self.pos) else { return false };
        self.pos = end;
        self.push_math(out, kind, &self.src[range]);
        if kind == MathType::InlineMath
            && self.byte(0) == b'\''
            && (self.src[self.pos + 1..].starts_with(is_alnum) || self.pos + 1 == self.src.len())
            && self.has(SMART)
        {
            self.pos += 1;
            push_str(out, "\u{2019}");
        }
        true
    }

    /// `\(..\)`, `\[..\]` and the variants with double backslashes.
    fn backslash_math(&mut self, out: &mut Inlines) -> bool {
        for (ext, delims) in [
            (TEX_MATH_SINGLE_BACKSLASH, [("\\(", "\\)"), ("\\[", "\\]")]),
            (TEX_MATH_DOUBLE_BACKSLASH, [("\\\\(", "\\\\)"), ("\\\\[", "\\\\]")]),
        ] {
            if !self.has(ext) {
                continue;
            }
            for (i, (open, close)) in delims.into_iter().enumerate() {
                if !self.looking_at(open) {
                    continue;
                }
                let from = self.pos + open.len();
                let Some(end) = self.backslash_math_end(from, close) else { continue };
                let kind = if i == 0 { MathType::InlineMath } else { MathType::DisplayMath };
                self.pos = end + close.len();
                self.push_math(out, kind, &self.src[from..end]);
                return true;
            }
        }
        false
    }

    fn backslash_math_end(&self, from: usize, close: &str) -> Option<usize> {
        let mut i = from;
        while i < self.src.len() {
            let line = line_at(self.src, i);
            if i > from && is_blank(line) {
                return None;
            }
            if let Some(k) = line.find(close) {
                return Some(i + k);
            }
            i += line.len() + 1;
        }
        None
    }

    // ------------------------------------------------------------ escapes and references

    /// The character escaped by the backslash at `pos`.
    pub fn escaped_char(&self, pos: usize) -> Option<char> {
        let c = self.src[pos + 1..].chars().next()?;
        let ok = if self.has(ALL_SYMBOLS_ESCAPABLE) {
            !is_alnum(c) && c != '\n'
        } else {
            ESCAPABLE.contains(c) || (self.has(ANGLE_BRACKETS_ESCAPABLE) && c == '<')
        };
        ok.then_some(c)
    }

    fn escaped(&mut self, out: &mut Inlines) -> bool {
        if self.byte(1) == b'\n' {
            if !self.has(ESCAPED_LINE_BREAKS) {
                return false;
            }
            self.pos += 1;
            if !self.ctx.single_line && !self.has(HARD_LINE_BREAKS) {
                self.end_line();
            }
            push_inline(out, Inline::LineBreak);
            return true;
        }
        let Some(c) = self.escaped_char(self.pos) else { return false };
        self.pos += 1 + c.len_utf8();
        let c = if c == ' ' { '\u{a0}' } else { c };
        push_str(out, c.encode_utf8(&mut [0; 4]));
        true
    }

    fn entity(&mut self, out: &mut Inlines) -> bool {
        let Some((text, n)) = decode_entity(self.rest()) else { return false };
        self.pos += n;
        push_str(out, &text);
        true
    }

    fn emoji(&mut self, out: &mut Inlines) -> bool {
        if !self.has(EMOJI) {
            return false;
        }
        let rest = &self.rest()[1..];
        let n = rest.bytes().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'+' | b'-')).count();
        if n == 0 || rest.as_bytes().get(n) != Some(&b':') {
            return false;
        }
        let name = &rest[..n];
        let Some(emoji) = panoxide_core::emoji::from_alias(name) else { return false };
        self.pos += n + 2;
        let attr = Attr(String::new(), vec!["emoji".into()], vec![("data-emoji".into(), name.into())]);
        push_inline(out, Inline::Span(attr, vec![Inline::Str(emoji.into())]));
        true
    }

    // ------------------------------------------------------------ smart punctuation

    fn smart(&mut self, out: &mut Inlines, c: u8) -> bool {
        let (text, n) = match c {
            b'\'' => return self.single_quote(out),
            b'"' => return self.double_quote(out),
            b'.' if self.looking_at("...") => ("\u{2026}", 3),
            b'-' if self.has(OLD_DASHES) => match self.byte(1) {
                b'-' => ("\u{2014}", 2),
                b'0'..=b'9' => ("\u{2013}", 1),
                _ => return false,
            },
            b'-' if self.looking_at("---") => ("\u{2014}", 3),
            b'-' if self.looking_at("--") => ("\u{2013}", 2),
            _ => return false,
        };
        self.pos += n;
        push_str(out, text);
        true
    }

    fn quote_opens(&self) -> bool {
        self.word_end != self.pos && !matches!(self.byte(1), b' ' | b'\t' | b'\n' | 0)
    }

    fn double_quote(&mut self, out: &mut Inlines) -> bool {
        let opens = self.quote_opens();
        if opens && !self.ctx.in_double && self.closer_ahead("\"", 1) && !self.unclosed.contains(&self.pos) {
            let inner = self.attempt(|p| {
                p.pos += 1;
                let single = std::mem::replace(&mut p.ctx.in_single, false);
                p.ctx.in_double = true;
                let mut inner = Vec::new();
                let closed = p.inlines_until(&mut inner, |p| p.byte(0) == b'"');
                p.ctx.in_double = false;
                p.ctx.in_single = single;
                if !closed || inner.is_empty() {
                    return None;
                }
                p.pos += 1;
                Some(inner)
            });
            if let Some(mut inner) = inner {
                panoxide_core::builder::trim_inlines(&mut inner);
                push_inline(out, Inline::Quoted(QuoteType::DoubleQuote, inner));
                return true;
            }
            self.unclosed.insert(self.pos);
        }
        self.pos += 1;
        push_str(out, if opens && !self.ctx.in_double { "\u{201c}" } else { "\u{201d}" });
        true
    }

    /// Whether the `'` here can end a quotation.
    fn single_closes(&self) -> bool {
        self.byte(0) == b'\'' && !self.src[self.pos + 1..].starts_with(is_alnum)
    }

    fn single_quote(&mut self, out: &mut Inlines) -> bool {
        if self.quote_opens()
            && !self.ctx.in_single
            && self.closer_where("' ", "'", 1, |l, i| !l[i + 1..].starts_with(is_alnum))
            && !self.unclosed.contains(&self.pos)
        {
            let inner = self.attempt(|p| {
                p.pos += 1;
                let double = std::mem::replace(&mut p.ctx.in_double, false);
                p.ctx.in_single = true;
                let mut inner = Vec::new();
                let closed = p.inlines_until(&mut inner, |p| p.single_closes());
                p.ctx.in_single = false;
                p.ctx.in_double = double;
                if !closed || inner.is_empty() {
                    return None;
                }
                p.pos += 1;
                Some(inner)
            });
            if let Some(mut inner) = inner {
                panoxide_core::builder::trim_inlines(&mut inner);
                push_inline(out, Inline::Quoted(QuoteType::SingleQuote, inner));
                return true;
            }
            self.unclosed.insert(self.pos);
        }
        self.pos += 1;
        push_str(out, "\u{2019}");
        true
    }
}
