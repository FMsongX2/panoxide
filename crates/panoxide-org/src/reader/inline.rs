//! Inline markup.

use super::block::source_language;
use super::source::is_blank;
use super::{latex, Reader, SubSuperscripts, Tex};
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, trim_inlines};
use panoxide_core::uri;
use panoxide_core::util::is_alnum;
use std::borrow::Cow;
use std::collections::HashSet;

/// The position where emphasis may start even without whitespace before it.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Pre {
    /// Nothing that restricts emphasis was seen since the start of the text.
    #[default]
    Anything,
    /// The address right after whitespace or a character such as `(`.
    At(usize),
}

/// State that outlives a single run of inlines.
#[derive(Default)]
pub(super) struct State {
    pub pre: Pre,
    /// Whether the text is inside single quotes, where no others start.
    single_quoted: bool,
    /// Amount of text that may still be read in vain. Markup that is not
    /// closed could make parsing take quadratic time or worse otherwise.
    pub allowance: usize,
}

/// How much faster text is searched than parsed.
const FAST: usize = 16;

/// Text that an unknown LaTeX command is usually rejected in.
const LATEX_WINDOW: usize = 4096;

/// Line breaks allowed inside emphasis and verbatim text.
const EMPHASIS_NEWLINES: usize = 1;

pub(super) struct Cursor<'t> {
    /// Text that may be read, up to the end of the container.
    pub text: &'t str,
    pub at: usize,
    /// End of the paragraph; formulas and the like may extend beyond it.
    stop: usize,
    /// End of the last word.
    word_end: Option<usize>,
    /// End of the last quotation, where emphasis cannot end.
    quote_end: Option<usize>,
    /// Emphasis markers open at the cursor.
    markers: Vec<u8>,
    newlines: usize,
    /// Positions where emphasis or a quotation is known not to start, with
    /// the number of line breaks that were left.
    failed: HashSet<(usize, usize)>,
    /// Number of emphasis and quotation elements around the cursor.
    depth: usize,
}

/// Emphasis and quotations nested deeper than this are not recognized.
const MAX_NESTING: usize = 40;

#[derive(Clone, Copy, PartialEq)]
enum End {
    Text,
    Emphasis(u8),
    Bracket,
    SingleQuote,
    DoubleQuote,
    /// The end of a table cell, or of the row.
    Cell,
}

pub(super) fn space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n')
}

/// Allows markup next to letters.
const ZERO_WIDTH_SPACE: char = '\u{200b}';

/// Whether `c` separates markup from its contents.
fn border(c: char) -> bool {
    space(c) || c == ZERO_WIDTH_SPACE
}

/// Whether `c` is part of a word. Only at the start of a word can it be
/// anything else, such as a URL.
fn in_word(c: char) -> bool {
    !space(c) && !(c.is_ascii_punctuation() && !matches!(c, '!' | '#' | '%' | '&' | '?' | '`'))
}

/// Whether emphasis may end before `c`.
fn may_follow_emphasis(c: Option<char>) -> bool {
    c.is_none_or(|c| border(c) || "-.,:!?;'\")}[\\".contains(c) && c != '\\')
}

impl<'t> Cursor<'t> {
    fn new(text: &'t str, at: usize, stop: usize) -> Self {
        Cursor {
            text,
            at,
            stop,
            word_end: None,
            quote_end: None,
            markers: Vec::new(),
            newlines: usize::MAX,
            failed: HashSet::new(),
            depth: 0,
        }
    }

    pub fn rest(&self) -> &'t str {
        &self.text[self.at..]
    }

    /// Text up to the next blank line.
    pub fn rest_of_block(&self) -> &'t str {
        let rest = self.rest();
        let mut at = 0;
        for line in rest.split_inclusive('\n') {
            if at > 0 && is_blank(line.trim_end_matches('\n')) {
                break;
            }
            at += line.len();
        }
        &rest[..at]
    }

    fn address(&self, at: usize) -> usize {
        self.text.as_ptr() as usize + at
    }

    fn after_word(&self) -> bool {
        self.word_end == Some(self.at)
    }

    fn after_space(&self) -> bool {
        self.text[..self.at].ends_with(border)
    }
}

impl Reader<'_> {
    /// Parses a separate piece of text, dropping spaces at both ends.
    pub(super) fn inlines_of(&mut self, text: &str) -> Vec<Inline> {
        self.inline.pre = Pre::At(text.as_ptr() as usize);
        self.inlines_in(text, 0, text.len(), text.len()).0
    }

    /// Parses `text[from..stop]`. Some elements may extend up to `end`; the
    /// position that was reached is returned.
    pub(super) fn inlines_in(
        &mut self,
        text: &str,
        from: usize,
        stop: usize,
        end: usize,
    ) -> (Vec<Inline>, usize) {
        let mut c = Cursor::new(&text[..end], from, stop);
        let mut out = self.sequence(&mut c, End::Text).unwrap_or_default();
        trim_inlines(&mut out);
        (out, c.at)
    }

    /// The contents of the cells in the table row that starts at `from`, after
    /// its first `|`, and the position of its end. Verbatim text and the like
    /// may continue the row on the next lines.
    pub(super) fn table_cells(&mut self, text: &str, from: usize) -> (Vec<Vec<Inline>>, usize) {
        let mut c = Cursor::new(text, from, line_end(text, from));
        let mut out = Vec::new();
        while !is_blank(&text[c.at..c.stop]) {
            let mut cell = self.sequence(&mut c, End::Cell).unwrap_or_default();
            trim_inlines(&mut cell);
            out.push(cell);
        }
        (out, c.stop)
    }

    /// Text inside another element, which starts without restrictions.
    pub(super) fn nested_inlines(&mut self, text: &str) -> Vec<Inline> {
        self.nested(|r| {
            r.inline.pre = Pre::Anything;
            let mut c = Cursor::new(text, 0, text.len());
            let out = r.sequence(&mut c, End::Text).unwrap_or_default();
            if r.inline.pre != Pre::Anything {
                r.inline.pre = Pre::At(0);
            }
            out
        })
    }

    /// Reads inlines up to `end`, which is consumed. `None` if it is missing.
    fn sequence(&mut self, c: &mut Cursor, end: End) -> Option<Vec<Inline>> {
        let mut out = Vec::new();
        while c.at < c.stop {
            let ch = c.rest().chars().next()?;
            if self.closes(c, ch, end) {
                if out.is_empty()
                    && matches!(end, End::Emphasis(_) | End::Bracket | End::SingleQuote)
                {
                    return None;
                }
                c.at += 1;
                return Some(out);
            }
            if ch == '\n' && matches!(end, End::Emphasis(_)) {
                c.newlines = c.newlines.checked_sub(1)?;
            }
            self.step(c, ch, &mut out);
            if end == End::Cell && c.at > c.stop {
                c.stop = line_end(c.text, c.at);
            }
        }
        matches!(end, End::Text | End::Cell).then_some(out)
    }

    fn closes(&self, c: &Cursor, ch: char, end: End) -> bool {
        let next = c.text[c.at + ch.len_utf8()..c.stop.max(c.at + ch.len_utf8())]
            .chars()
            .next();
        match end {
            End::Text => false,
            End::Emphasis(m) => {
                let outer =
                    |n: char| n.is_ascii() && c.markers[..c.markers.len() - 1].contains(&(n as u8));
                ch == m as char
                    && !c.after_space()
                    && c.quote_end != Some(c.at)
                    && (may_follow_emphasis(next) || next.is_some_and(outer))
            }
            End::Bracket => ch == ']',
            End::SingleQuote => ch == '\'' && !next.is_some_and(is_alnum),
            End::DoubleQuote => ch == '"',
            End::Cell => ch == '|',
        }
    }

    fn step(&mut self, c: &mut Cursor, ch: char, out: &mut Vec<Inline>) {
        let rest = c.rest();
        if space(ch) {
            let n = rest.find(|c| !space(c)).unwrap_or(rest.len()).min(c.stop - c.at);
            // A line break ends the whitespace; blank lines are never crossed here.
            let n = rest[..n].find('\n').map_or(n, |nl| {
                nl + 1
                    + rest[nl + 1..]
                        .find(|c| !matches!(c, ' ' | '\t'))
                        .unwrap_or(rest.len() - nl - 1)
            });
            let broken = rest[..n].contains('\n');
            push_inline(
                out,
                match broken {
                    true if self.settings.preserve_breaks => Inline::LineBreak,
                    true => Inline::SoftBreak,
                    false => Inline::Space,
                },
            );
            c.at += n;
            self.inline.pre = Pre::At(c.address(c.at));
            return;
        }
        if let Some((n, inlines)) = self.markup(c, ch, rest) {
            c.at += n;
            append_inlines(out, inlines);
            return;
        }
        if self.punctuation(c, ch, out) {
            return;
        }
        if in_word(ch) {
            let mut n = rest
                .find(|c| !in_word(c) || c == ZERO_WIDTH_SPACE)
                .unwrap_or(rest.len());
            let split = rest[n..].starts_with(ZERO_WIDTH_SPACE);
            if split {
                n += ZERO_WIDTH_SPACE.len_utf8();
            }
            c.at += n;
            c.word_end = Some(c.at);
            if split {
                self.inline.pre = Pre::At(c.address(c.at));
            }
            push_text(out, &rest[..n]);
        } else {
            c.at += ch.len_utf8();
            if matches!(ch, '-' | '(' | '{' | '\'' | '"') {
                self.inline.pre = Pre::At(c.address(c.at));
            }
            push_text(out, &rest[..ch.len_utf8()]);
        }
    }

    /// Dashes, ellipses and quotes.
    fn punctuation(&mut self, c: &mut Cursor, ch: char, out: &mut Vec<Inline>) -> bool {
        let rest = c.rest();
        if self.settings.special_strings {
            let found = [
                ("---", "\u{2014}"),
                ("--", "\u{2013}"),
                ("...", "\u{2026}"),
                ("\\-", "\u{ad}"),
            ]
            .into_iter()
            .find(|(s, _)| rest.starts_with(s));
            if let Some((s, replacement)) = found {
                c.at += s.len();
                if s.ends_with('-') {
                    self.inline.pre = Pre::At(c.address(c.at));
                }
                push_text(out, replacement);
                return true;
            }
        }
        if !self.settings.smart_quotes || !matches!(ch, '"' | '\'') {
            return false;
        }
        let single = ch == '\'';
        let next = rest[1..].chars().next();
        let opens = !c.after_word() && next.is_some_and(|n| !space(n));
        if opens && self.quotation(c, out, single) {
            return true;
        }
        c.at += 1;
        self.inline.pre = Pre::At(c.address(c.at));
        if single || opens {
            c.quote_end = Some(c.at);
        }
        push_text(
            out,
            match single {
                true => "\u{2019}",
                false if opens => "\u{201c}",
                false => "\"",
            },
        );
        true
    }

    fn quotation(&mut self, c: &mut Cursor, out: &mut Vec<Inline>, single: bool) -> bool {
        let key = (c.at, c.newlines);
        if self.inline.allowance == 0
            || single && self.inline.single_quoted
            || c.depth >= MAX_NESTING
            || c.failed.contains(&key)
        {
            return false;
        }
        let saved = (self.inline.pre, c.word_end, c.quote_end);
        c.at += 1;
        c.depth += 1;
        self.inline.pre = Pre::At(c.address(c.at));
        self.inline.single_quoted |= single;
        let content = self.sequence(
            c,
            if single {
                End::SingleQuote
            } else {
                End::DoubleQuote
            },
        );
        if single {
            self.inline.single_quoted = false;
        }
        c.depth -= 1;
        let Some(mut content) = content else {
            self.waste(c.at - key.0);
            (c.at, c.newlines) = key;
            (self.inline.pre, c.word_end, c.quote_end) = saved;
            c.failed.insert(key);
            return false;
        };
        trim_inlines(&mut content);
        if !single {
            c.quote_end = Some(c.at);
        }
        let kind = if single {
            QuoteType::SingleQuote
        } else {
            QuoteType::DoubleQuote
        };
        push_inline(out, Inline::Quoted(kind, content));
        true
    }

    /// Markup at the cursor: its length and what it stands for.
    fn markup(&mut self, c: &mut Cursor, ch: char, rest: &str) -> Option<(usize, Vec<Inline>)> {
        let one = |(n, i): (usize, Inline)| (n, vec![i]);
        if self.inline.allowance == 0 {
            return None;
        }
        match ch {
            '\\' => self.backslash(c, rest),
            '$' => {
                let found = math_dollars(rest);
                if found.is_none() {
                    self.waste(rest.len() / FAST);
                }
                found.map(one)
            }
            '*' | '/' | '_' | '+' | '=' | '~' => {
                if ch == '_' && c.after_word() {
                    return self.sub_superscript(rest).map(one);
                }
                self.emphasis(c, ch as u8)
            }
            '^' if c.after_word() => self.sub_superscript(rest).map(one),
            '[' => self.bracket(c, rest),
            '<' => self.angle(rest),
            '@' if rest.starts_with("@@") => {
                let (format, text) = rest[2..].split_once(':')?;
                if format.is_empty()
                    || !format
                        .chars()
                        .all(|c| is_alnum(c) || matches!(c, '-' | '_'))
                {
                    return None;
                }
                let Some(n) = text.find("@@") else {
                    self.waste(text.len() / FAST);
                    return None;
                };
                let raw = Inline::RawInline(format.into(), text[..n].into());
                Some((2 + format.len() + 1 + n + 2, vec![raw]))
            }
            '{' if rest.starts_with("{{{") => self.macro_call(c),
            _ if is_alnum(ch) && !c.after_word() => {
                if rest.starts_with("src_") {
                    if let Some(found) = inline_source(rest) {
                        return Some(found);
                    }
                    self.waste(rest.find('\n').unwrap_or(rest.len()));
                }
                if self.citations {
                    if let Some(found) = super::cite::org_ref(rest) {
                        return Some(one(found));
                    }
                }
                let (n, shown) = uri::scan_uri(rest)?;
                let target = Target(uri::escape_uri(&shown).into_owned(), String::new());
                Some((
                    n,
                    vec![Inline::Link(
                        Attr::empty(),
                        vec![Inline::Str(shown.into_owned())],
                        target,
                    )],
                ))
            }
            _ => None,
        }
    }

    /// Line breaks, formulas, entities and LaTeX commands.
    fn backslash(&mut self, c: &mut Cursor, rest: &str) -> Option<(usize, Vec<Inline>)> {
        if let Some(after) = rest.strip_prefix("\\\\") {
            let n = after.len() - after.trim_start_matches([' ', '\t']).len();
            if after[n..].starts_with('\n') {
                let end = 2 + n + 1;
                let indent = rest[end..].len() - rest[end..].trim_start_matches([' ', '\t']).len();
                self.inline.pre = Pre::At(c.address(c.at + end + indent));
                return Some((end + indent, vec![Inline::LineBreak]));
            }
        }
        for (open, close, kind) in [
            ("\\(", "\\)", MathType::InlineMath),
            ("\\[", "\\]", MathType::DisplayMath),
        ] {
            if let Some(n) = rest.strip_prefix(open).and_then(|r| r.find(close)) {
                return Some((n + 4, vec![Inline::Math(kind, rest[2..2 + n].into())]));
            }
        }
        if rest[1..].starts_with(['(', '[']) {
            self.waste(rest.len() / FAST);
            return None;
        }
        let found = latex::inline(self, rest);
        if found.is_none() {
            self.waste(rest.len().min(LATEX_WINDOW));
        }
        found
    }

    fn waste(&mut self, n: usize) {
        self.inline.allowance = self.inline.allowance.saturating_sub(n);
    }

    fn emphasis(&mut self, c: &mut Cursor, marker: u8) -> Option<(usize, Vec<Inline>)> {
        let verbatim = matches!(marker, b'=' | b'~');
        let start = c.at;
        let allowed = match self.inline.pre {
            Pre::Anything => true,
            Pre::At(at) => at == c.address(start),
        };
        if !allowed || c.depth >= MAX_NESTING || !verbatim && !self.settings.emphasis {
            return None;
        }
        let first = c.text[start + 1..].chars().next()?;
        if border(first) || start + 1 >= c.stop {
            return None;
        }
        let nested = !c.markers.is_empty();
        if verbatim {
            let Some(n) = verbatim_text(c, marker) else {
                self.waste(c.stop.saturating_sub(start));
                return None;
            };
            let text = c.text[start + 1..start + n - 1].replace('\n', " ");
            let class = if marker == b'=' {
                vec!["verbatim".to_string()]
            } else {
                vec![]
            };
            return Some((
                n,
                vec![Inline::Code(Attr(String::new(), class, vec![]), text)],
            ));
        }
        let newlines = if nested {
            c.newlines
        } else {
            EMPHASIS_NEWLINES
        };
        if c.failed.contains(&(start, newlines)) {
            return None;
        }
        let saved = (self.inline.pre, c.newlines, c.word_end, c.quote_end);
        c.newlines = newlines;
        c.markers.push(marker);
        c.depth += 1;
        c.at += 1;
        self.inline.pre = Pre::At(c.address(c.at));
        let content = self.sequence(c, End::Emphasis(marker));
        c.markers.pop();
        c.depth -= 1;
        let end = c.at;
        c.at = start;
        let Some(content) = content else {
            self.waste(end - start);
            (self.inline.pre, c.newlines, c.word_end, c.quote_end) = saved;
            c.failed.insert((start, newlines));
            return None;
        };
        if !nested {
            c.newlines = usize::MAX;
        }
        let inline = match marker {
            b'*' => Inline::Strong(content),
            b'/' => Inline::Emph(content),
            b'_' => Inline::Underline(content),
            _ => Inline::Strikeout(content),
        };
        Some((end - start, vec![inline]))
    }

    fn sub_superscript(&mut self, rest: &str) -> Option<(usize, Inline)> {
        let after = &rest[1..];
        let braces_only = match self.settings.sub_superscripts {
            SubSuperscripts::No => return None,
            SubSuperscripts::Braces => true,
            SubSuperscripts::Yes => false,
        };
        let group = |r: &mut Self, open, close| {
            let n = balanced(after, open, close);
            if n.is_none() {
                r.waste(after.find('\n').unwrap_or(after.len()));
            }
            n
        };
        let (n, content) = match after.chars().next()? {
            '{' => {
                let n = group(self, '{', '}')?;
                (n, self.nested_inlines(&after[1..n - 1]))
            }
            _ if braces_only => return None,
            '(' => {
                let n = group(self, '(', ')')?;
                (n, self.nested_inlines(&after[..n]))
            }
            '*' => (1, vec![Inline::Str("*".into())]),
            c => {
                let sign = usize::from(matches!(c, '+' | '-'));
                let word = &after[sign..];
                let len = word.find(|c| !is_alnum(c)).unwrap_or(word.len());
                if len == 0 {
                    return None;
                }
                (sign + len, vec![Inline::Str(after[..sign + len].into())])
            }
        };
        let inline = if rest.starts_with('^') {
            Inline::Superscript(content)
        } else {
            Inline::Subscript(content)
        };
        Some((n + 1, inline))
    }

    /// Links, footnotes and citations.
    fn bracket(&mut self, c: &mut Cursor, rest: &str) -> Option<(usize, Vec<Inline>)> {
        if rest.starts_with("[[") {
            if self.citations {
                if let Some((n, cite)) = super::cite::org_ref_link(rest) {
                    return Some((n, vec![cite]));
                }
            }
            return self.link(rest);
        }
        if self.citations && rest.starts_with("[cite") {
            let block = c.rest_of_block();
            if let Some((n, cite)) = self.org_cite(block) {
                self.inline.pre = Pre::Anything;
                return Some((n, vec![cite]));
            }
            self.waste(block.len());
            return None;
        }
        self.note(c, rest)
    }

    /// `[[target]]` and `[[target][description]]`
    fn link(&mut self, rest: &str) -> Option<(usize, Vec<Inline>)> {
        let after = &rest[2..];
        let n = after.find(['[', ']', '\n'])?;
        let target = &after[..n];
        let after = &after[n..];
        if after.starts_with("]]") && n > 0 {
            let link = match self.image_url(target) {
                Some(url) => Inline::Image(Attr::empty(), vec![], Target(url, String::new())),
                None => self.link_to(target, vec![Inline::Str(target.into())]),
            };
            return Some((n + 4, vec![link]));
        }
        let description = after.strip_prefix("][")?;
        let len = description.find(']').filter(|&n| n > 0)?;
        if !description[len..].starts_with("]]") {
            return None;
        }
        let description = &description[..len];
        if description.matches('\n').count() > 1 {
            return None;
        }
        // Line breaks in descriptions count as spaces.
        let description = &*match description.contains('\n') {
            true => Cow::Owned(description.replace('\n', " ")),
            false => Cow::Borrowed(description),
        };
        let target = &*self.expanded(target);
        let content = match self.image_url(description) {
            Some(url) => {
                let image = Inline::Image(Attr::empty(), vec![], Target(url, String::new()));
                let target = Target(target.into(), String::new());
                let link = Inline::Link(Attr::empty(), vec![image], target);
                return Some((n + len + 6, vec![link]));
            }
            None => self.nested(|r| {
                let mut c = Cursor::new(description, 0, description.len());
                r.inline.pre = Pre::Anything;
                r.sequence(&mut c, End::Text).unwrap_or_default()
            }),
        };
        Some((n + len + 6, vec![self.link_to(target, content)]))
    }

    /// Replaces the abbreviation that a link target starts with.
    fn expanded<'l>(&self, target: &'l str) -> Cow<'l, str> {
        let found = target
            .split_once(':')
            .and_then(|(name, rest)| Some((self.link_abbreviations.get(name)?, rest)));
        match found {
            Some((url, rest)) if url.contains("%s") => url.replace("%s", rest).into(),
            Some((url, rest)) => format!("{url}{rest}").into(),
            None => target.into(),
        }
    }

    /// The image that a link without description to `target` shows.
    pub(super) fn image_url(&self, target: &str) -> Option<String> {
        const EXTENSIONS: &[&str] = &[
            ".jpeg", ".jpg", ".png", ".gif", ".svg", ".webp", ".pdf", ".avif",
        ];
        let url = self.link_url(target)?;
        EXTENSIONS
            .iter()
            .any(|e| url.to_ascii_lowercase().ends_with(e))
            .then_some(url)
    }

    fn link_to(&self, target: &str, content: Vec<Inline>) -> Inline {
        match self.link_url(target) {
            Some(url) => Inline::Link(Attr::empty(), content, Target(url, String::new())),
            // Replaced by a link if there turns out to be such a target.
            None => Inline::Span(
                Attr(
                    String::new(),
                    vec!["spurious-link".into()],
                    vec![("target".into(), target.into())],
                ),
                vec![Inline::Emph(content)],
            ),
        }
    }

    /// The URL for a link target, unless it names a place in the document.
    fn link_url(&self, target: &str) -> Option<String> {
        if target.is_empty()
            || target.starts_with(['#'])
            || target.starts_with("./")
            || target.starts_with("../")
        {
            return Some(target.into());
        }
        if target.starts_with('/') {
            return Some(format!("file://{target}"));
        }
        if let Some(path) = target.strip_prefix("file:") {
            return Some(if path.starts_with('/') && !path.starts_with("//") {
                format!("file://{path}")
            } else if is_drive_path(path) {
                format!("file:///{path}")
            } else if path.starts_with("//") {
                target.into()
            } else {
                path.into()
            });
        }
        let (scheme, _) = target.split_once(':')?;
        if is_drive_path(target) {
            return Some(format!("file:///{target}"));
        }
        let valid = scheme.starts_with(is_alnum)
            && scheme
                .chars()
                .all(|c| is_alnum(c) || matches!(c, '.' | '-'));
        valid.then(|| target.into())
    }

    /// `[fn:name]`, `[fn::text]`, `[fn:name:text]` and `[1]`
    fn note(&mut self, c: &mut Cursor, rest: &str) -> Option<(usize, Vec<Inline>)> {
        let label_len = |s: &str| s.find([']', ':', ' ', '\t', '\n']).unwrap_or(s.len());
        let Some(name) = rest.strip_prefix("[fn:") else {
            let n = rest[1..].bytes().take_while(u8::is_ascii_digit).count();
            if n == 0 || !rest[1 + n..].starts_with(']') {
                return None;
            }
            return Some((n + 2, self.note_reference(&rest[1..=n], &rest[..n + 2])));
        };
        let n = label_len(name);
        if n > 0 && name[n..].starts_with(']') {
            let len = 4 + n + 1;
            return Some((len, self.note_reference(&rest[1..len - 1], &rest[..len])));
        }
        let is_name = |s: &str| s.chars().all(|c| is_alnum(c) || matches!(c, '-' | '_'));
        if !name[n..].starts_with(':') || !is_name(&name[..n]) {
            return None;
        }
        if c.failed.contains(&(c.at, usize::MAX)) || self.depth + 1 >= super::MAX_DEPTH {
            return None;
        }
        let from = 4 + n + 1;
        let text = c.text[c.at..c.stop].get(from..)?;
        // Emphasis cannot start directly after the colon, unlike in other texts.
        let saved = self.inline.pre;
        let found = self.nested(|r| {
            let mut inner = Cursor::new(text, 0, text.len());
            r.sequence(&mut inner, End::Bracket)
                .map(|content| (content, inner.at))
        });
        let Some((mut content, len)) = found else {
            self.inline.pre = saved;
            c.failed.insert((c.at, usize::MAX));
            self.waste(text.len());
            return None;
        };
        trim_inlines(&mut content);
        if n > 0 {
            self.notes.insert(
                rest[1..4 + n].to_string(),
                vec![Block::Para(content.clone())],
            );
        }
        let note = if self.settings.footnotes {
            vec![Inline::Note(vec![Block::Para(content)])]
        } else {
            Vec::new()
        };
        Some((from + len, note))
    }

    /// A placeholder for a note whose definition may follow later.
    fn note_reference(&self, label: &str, shown: &str) -> Vec<Inline> {
        if self.settings.footnotes {
            vec![super::resolve::note_placeholder(label, shown)]
        } else {
            Vec::new()
        }
    }

    /// `<<target>>` and `<http://example.com>`
    fn angle(&mut self, rest: &str) -> Option<(usize, Vec<Inline>)> {
        if let Some(name) = rest.strip_prefix("<<") {
            let n = name
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"'))
                .filter(|&n| n > 0)?;
            if name[n..].starts_with(">>") {
                let id_char = |c| {
                    if is_alnum(c) || matches!(c, '_' | '-' | '.' | ':') {
                        c
                    } else {
                        '-'
                    }
                };
                let id: String = name[..n].chars().map(id_char).collect();
                self.anchors.insert(name[..n].to_string(), id.clone());
                let after = &name[n + 2..];
                let spaces = after.len() - after.trim_start_matches([' ', '\t']).len();
                return Some((
                    n + 4 + spaces,
                    vec![Inline::Span(Attr(id, vec![], vec![]), vec![])],
                ));
            }
            return None;
        }
        let n = rest[1..]
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>'))
            .filter(|&n| n > 0)?;
        let url = &rest[1..=n];
        let known = url
            .split_once(':')
            .is_some_and(|(s, r)| uri::is_known_scheme(s) && !r.is_empty());
        if !rest[1 + n..].starts_with('>') || !known {
            return None;
        }
        let link = Inline::Link(
            Attr::empty(),
            vec![Inline::Str(url.into())],
            Target(url.into(), String::new()),
        );
        Some((n + 2, vec![link]))
    }

    /// `{{{name(argument,argument)}}}`
    fn macro_call(&mut self, c: &mut Cursor) -> Option<(usize, Vec<Inline>)> {
        let rest = c.rest_of_block();
        self.waste(rest.len() / FAST);
        let after = &rest[3..];
        let n = after.find(|c| !is_alnum(c)).filter(|&n| n > 0)?;
        let name = &after[..n];
        let (arguments, len) = match after[n..].strip_prefix('(') {
            Some(args) => {
                let end = args.find(")}}}")?;
                (split_arguments(&args[..end]), n + 1 + end + 4)
            }
            None => (Vec::new(), after[n..].starts_with("}}}").then_some(n + 3)?),
        };
        const MAX_EXPANSIONS: usize = 16;
        if self.macro_depth >= MAX_EXPANSIONS {
            return None;
        }
        let body = self.macros.get(name)?;
        let text = expand_macro(body, &arguments);
        self.macro_depth += 1;
        let content = self.nested_inlines(&text);
        self.macro_depth -= 1;
        Some((len + 3, content))
    }
}

/// Whether this is a path such as `C:/file`.
fn is_drive_path(s: &str) -> bool {
    matches!(s.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

fn push_text(out: &mut Vec<Inline>, s: &str) {
    if let Some(Inline::Str(last)) = out.last_mut() {
        last.push_str(s);
    } else {
        out.push(Inline::Str(s.into()));
    }
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |n| at + n)
}

/// Length of verbatim text at the cursor including its markers.
fn verbatim_text(c: &Cursor, marker: u8) -> Option<usize> {
    let mut newlines = 0;
    // Not even the start of another block ends verbatim text.
    let text = &c.text[c.at + 1..];
    for (i, ch) in text.char_indices() {
        if ch == '\n' {
            newlines += 1;
            if newlines > EMPHASIS_NEWLINES {
                return None;
            }
        }
        if ch == marker as char && !text[..i].ends_with(border) {
            let next = text[i + 1..].chars().next();
            if may_follow_emphasis(next)
                || next.is_some_and(|n| n.is_ascii() && c.markers.contains(&(n as u8)))
            {
                return (i > 0).then_some(i + 2);
            }
        }
    }
    None
}

/// `$$x$$` and `$x$`
fn math_dollars(rest: &str) -> Option<(usize, Inline)> {
    if let Some(text) = rest.strip_prefix("$$") {
        if let Some(n) = text.find("$$") {
            return Some((n + 4, Inline::Math(MathType::DisplayMath, text[..n].into())));
        }
        return None;
    }
    const NEWLINES: usize = 2;
    let text = &rest[1..];
    let n = text.find('$')?;
    let tex = &text[..n];
    let next = text[n + 1..].chars().next();
    let valid = !tex.is_empty()
        && !tex.starts_with(|c| space(c) || matches!(c, ',' | ';' | '.'))
        && !tex.ends_with(|c| space(c) || matches!(c, ',' | '.'))
        && next.is_none_or(|c| space(c) || "-.,:?;'\")".contains(c))
        && tex.matches('\n').count() <= NEWLINES;
    valid.then(|| (n + 2, Inline::Math(MathType::InlineMath, tex.into())))
}

/// `src_language[arguments]{code}`
fn inline_source(rest: &str) -> Option<(usize, Vec<Inline>)> {
    let after = rest.strip_prefix("src_")?;
    let n = after
        .find(|c| !(is_alnum(c) || matches!(c, '-' | '_')))
        .filter(|&n| n > 0)?;
    let mut attr = Attr::empty();
    source_language(&after[..n], &mut attr);
    let mut len = 4 + n;
    if let Some(arguments) = rest[len..].strip_prefix('[') {
        let end = arguments.find([']', '\n'])?;
        if !arguments[end..].starts_with(']') {
            return None;
        }
        attr.2.extend(inline_arguments(&arguments[..end])?);
        len += end + 2;
    }
    let code = rest[len..].strip_prefix('{')?;
    let end = code
        .find(['}', '\n'])
        .filter(|&n| n > 0 && code.as_bytes()[n] == b'}')?;
    let export = attr
        .2
        .iter()
        .find(|(k, _)| k == "exports")
        .map(|(_, v)| v.as_str());
    let shown = matches!(export, None | Some("code" | "both"));
    let code = Inline::Code(attr, code[..end].into());
    Some((len + end + 2, if shown { vec![code] } else { Vec::new() }))
}

/// Arguments of inline source code: keys, each with at most one word as value.
fn inline_arguments(s: &str) -> Option<Vec<(String, String)>> {
    let mut words = s.split_whitespace().peekable();
    let mut out = Vec::new();
    while let Some(word) = words.next() {
        let key = word.strip_prefix(':').filter(|k| !k.is_empty())?;
        let value = words.next_if(|w| !w.starts_with(':')).unwrap_or("yes");
        out.push((key.to_string(), value.to_string()));
    }
    Some(out)
}

/// Length of the text at the start of `s` up to the bracket matching the first one.
fn balanced(s: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        } else if c == '\n' {
            return None;
        }
    }
    None
}

/// Splits macro arguments at commas that are not escaped.
fn split_arguments(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&',') => {
                chars.next();
                out.last_mut().unwrap().push(',');
            }
            ',' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

/// Replaces `$1`, `$2` and so on by the arguments. As in pandoc, a reference
/// without an argument takes the value of the next one that has any.
fn expand_macro(body: &str, arguments: &[String]) -> String {
    let mut texts = vec![String::new()];
    let mut values = Vec::new();
    let mut rest = body;
    while let Some(at) = rest.find('$') {
        let text = texts.last_mut().unwrap();
        text.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            text.push('$');
        } else {
            let number = after[..digits].parse::<usize>().ok();
            values.extend(number.and_then(|n| arguments.get(n.saturating_sub(1))));
            texts.push(String::new());
        }
        rest = &after[digits..];
    }
    let mut values = values.into_iter();
    let mut out = String::with_capacity(body.len());
    for text in &texts {
        out.push_str(text);
        out.push_str(values.next().map_or("", |v| v));
    }
    out + rest
}

/// Whether raw TeX is shown.
pub(super) fn raw_tex(tex: Tex, text: &str) -> Option<Vec<Inline>> {
    match tex {
        Tex::Yes => Some(vec![Inline::RawInline("latex".into(), text.into())]),
        Tex::No => Some(Vec::new()),
        Tex::Verbatim => None,
    }
}
