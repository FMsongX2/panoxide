//! Inline markup.

use super::block::{simple_name, PAD};
use super::list::is_list_start;
use super::{normalize_name, Destination, Reader, Role};
use panoxide_core::ast::*;
use panoxide_core::builder::{self, push_inline};
use panoxide_core::uri;
use panoxide_core::util::{auto_identifier, is_alnum, is_alpha, stringify};
use panoxide_core::Error;

/// Prefixes of the URLs of placeholder links, replaced by `resolve`.
pub(super) const REF: &str = "##REF##";
pub(super) const NOTE: &str = "##NOTE##";
pub(super) const SUBST: &str = "##SUBST##";

/// Kinds of smart quotes open at the current position.
#[derive(Clone, Copy, Default)]
pub(super) struct Quotes {
    single: bool,
    double: bool,
}

/// Position in the text of one block.
struct Cursor<'t> {
    text: &'t str,
    at: usize,
    /// The last thing read was plain text that markup may not follow directly.
    after_text: bool,
    /// Whether a quotation is known not to be closed, by kind and context.
    unclosed: [bool; 4],
    /// No backtick after the cursor ends interpreted text.
    no_interpreted: bool,
    /// No reference name or e-mail address starts before this position.
    no_name: usize,
    no_email: usize,
    /// Only text, escapes and quotes are recognized, as inside emphasis.
    plain: bool,
}

impl<'t> Cursor<'t> {
    fn new(text: &'t str, plain: bool) -> Self {
        Cursor {
            text,
            at: 0,
            after_text: false,
            unclosed: [false; 4],
            no_interpreted: false,
            no_name: 0,
            no_email: 0,
            plain,
        }
    }
}

/// What ends a sequence of inlines.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Text,
    SingleQuote,
    DoubleQuote,
    /// `*` or `**`.
    Mark(&'static str),
}

fn space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n')
}

/// Whether markup may start right after literal text ending with `c`.
fn may_precede_markup(c: char) -> bool {
    matches!(c, '-' | '(' | '[' | '{' | '\u{201c}' | '\u{201d}' | '\u{2018}' | '\u{2019}')
}

fn unescape(s: &str) -> String {
    s.replace("\\ ", "").replace('\\', "")
}

pub(super) fn span(classes: Vec<String>, content: Vec<Inline>) -> Inline {
    Inline::Span(Attr(String::new(), classes, vec![]), content)
}

fn link(url: String, content: Vec<Inline>) -> Inline {
    Inline::Link(Attr::empty(), content, Target(url, String::new()))
}

impl Reader<'_> {
    /// Parses the text of a block, dropping spaces at both ends.
    pub(super) fn inlines(&mut self, text: &str) -> Vec<Inline> {
        if text.contains(PAD) {
            return self.inlines(&text.replace(PAD, " "));
        }
        let mut c = Cursor::new(text, false);
        let mut out = self.sequence(&mut c, End::Text).unwrap_or_default();
        builder::trim_inlines(&mut out);
        out
    }

    /// Text without markup other than escapes and smart punctuation.
    fn plain_text(&mut self, text: &str) -> Vec<Inline> {
        let mut c = Cursor::new(text, true);
        self.sequence(&mut c, End::Text).unwrap_or_default()
    }

    /// Reads inlines up to `end`, which is consumed. `None` if it is missing.
    fn sequence(&mut self, c: &mut Cursor, end: End) -> Option<Vec<Inline>> {
        let mut out = Vec::new();
        while let Some(ch) = c.text[c.at..].chars().next() {
            if let Some(n) = closes(c, ch, end, out.is_empty()) {
                c.at += n;
                c.after_text = false;
                return Some(out);
            }
            if ch == '\n' && end != End::Text && c.text[c.at + 1..].trim_start_matches([' ', '\t']).starts_with('\n') {
                return None;
            }
            self.step(c, ch, &mut out);
        }
        (end == End::Text).then_some(out)
    }

    fn step(&mut self, c: &mut Cursor, ch: char, out: &mut Vec<Inline>) {
        let rest = &c.text[c.at..];
        if space(ch) {
            let n = rest.find(|c| !space(c)).unwrap_or(rest.len());
            push_inline(out, if rest[..n].contains('\n') { Inline::SoftBreak } else { Inline::Space });
            c.at += n;
            c.after_text = false;
            return;
        }
        if ch == '\\' {
            if let Some(next) = rest[1..].chars().next() {
                c.at += 1 + next.len_utf8();
                if space(next) {
                    c.after_text = false;
                } else {
                    text(c, out, next.encode_utf8(&mut [0; 4]));
                }
            } else {
                c.at += 1;
            }
            return;
        }
        if !c.plain {
            if let Some((n, inline)) = self.markup(c, ch, rest) {
                if matches!(&inline, Inline::Link(_, _, t) if t.0.starts_with(NOTE))
                    && out.last() == Some(&Inline::Space)
                    && !c.text[..c.at].ends_with("\\ ")
                {
                    out.pop();
                }
                c.at += n;
                c.after_text = false;
                match inline {
                    Inline::Str(s) if s.is_empty() => {}
                    i => push_inline(out, i),
                }
                return;
            }
        }
        if self.smart && self.smart_punctuation(c, ch, out) {
            return;
        }
        let n = if is_alnum(ch) { rest.find(|c| !is_alnum(c)).unwrap_or(rest.len()) } else { ch.len_utf8() };
        c.at += n;
        text(c, out, &rest[..n]);
    }

    /// Quotes, dashes and ellipses.
    fn smart_punctuation(&mut self, c: &mut Cursor, ch: char, out: &mut Vec<Inline>) -> bool {
        let rest = &c.text[c.at..];
        let next = rest[ch.len_utf8()..].chars().next();
        let opens = !c.after_text && next.is_some_and(|n| !space(n));
        let (n, replacement) = match ch {
            '-' if rest.starts_with("---") => (3, "\u{2014}"),
            '-' if rest.starts_with("--") => (2, "\u{2013}"),
            '.' if rest.starts_with("...") => (3, "\u{2026}"),
            '"' => {
                let opens = opens && !self.quotes.double;
                if opens && self.quoted(c, out, QuoteType::DoubleQuote) {
                    return true;
                }
                (1, if opens { "\u{201c}" } else { "\u{201d}" })
            }
            '\'' => {
                if opens && !self.quotes.single && self.quoted(c, out, QuoteType::SingleQuote) {
                    return true;
                }
                (1, "\u{2019}")
            }
            _ => return false,
        };
        c.at += n;
        text(c, out, replacement);
        c.after_text = false;
        true
    }

    /// Tries to read a quotation starting at the cursor.
    fn quoted(&mut self, c: &mut Cursor, out: &mut Vec<Inline>, kind: QuoteType) -> bool {
        // Inside a quotation of the other kind an unclosed quote may be closed
        // by text beyond it, so failures are remembered per context.
        let single = kind == QuoteType::SingleQuote;
        let nested = if single { self.quotes.double } else { self.quotes.single };
        let key = usize::from(single) * 2 + usize::from(nested);
        if c.unclosed[key] {
            return false;
        }
        let saved = (self.quotes, c.at);
        let plain = std::mem::replace(&mut c.plain, false);
        if single {
            self.quotes.single = true;
        } else {
            self.quotes.double = true;
        }
        c.at += 1;
        c.after_text = false;
        let content = self.sequence(c, if single { End::SingleQuote } else { End::DoubleQuote });
        self.quotes = saved.0;
        c.plain = plain;
        match content {
            Some(content) => {
                push_inline(out, Inline::Quoted(kind, content));
                true
            }
            None => {
                c.at = saved.1;
                c.unclosed[key] = true;
                false
            }
        }
    }

    /// Markup at the start of `rest`: its length and the inline it stands for.
    fn markup(&mut self, c: &mut Cursor, ch: char, rest: &str) -> Option<(usize, Inline)> {
        match ch {
            '`' => {
                if let Some(found) = literal(rest) {
                    return Some(found);
                }
                self.open_literal |= rest.starts_with("``");
            }
            ':' => {
                if let Some(found) = self.prefixed_role(rest) {
                    return Some(found);
                }
            }
            '|' => return substitution(rest),
            '[' => {
                if let Some(found) = note_reference(rest, c.after_text) {
                    return Some(found);
                }
            }
            _ => {}
        }
        if c.after_text {
            return None;
        }
        match ch {
            '*' => {
                let start = c.at;
                let inline = self.emphasis(c)?;
                let n = c.at - start;
                c.at = start;
                Some((n, inline))
            }
            '`' => {
                let found = self.embedded_link(rest).or_else(|| phrase_reference(rest));
                if found.is_some() || c.no_interpreted {
                    return found;
                }
                let Some(end) = interpreted_text(rest) else {
                    c.no_interpreted = !rest.starts_with("``");
                    return None;
                };
                self.interpreted(rest, end)
            }
            '_' => self.inline_target(rest),
            _ if is_alnum(ch) => {
                if c.at >= c.no_name {
                    let n = simple_name(rest);
                    if let Some(found) = simple_reference(rest, n) {
                        return Some(found);
                    }
                    c.no_name = c.at + n;
                }
                if let Some(found) = bare_link(uri::scan_uri(rest), "") {
                    return Some(found);
                }
                if c.at < c.no_email {
                    return None;
                }
                let found = bare_link(uri::scan_email(rest), "mailto:");
                if found.is_none() {
                    c.no_email = c.at + rest.find(space).unwrap_or(rest.len());
                }
                found
            }
            _ => None,
        }
    }

    /// `*emphasis*` and `**strong**`. The cursor moves past them.
    fn emphasis(&mut self, c: &mut Cursor) -> Option<Inline> {
        let start = c.at;
        for mark in ["**", "*"] {
            let Some(rest) = c.text[start..].strip_prefix(mark) else { continue };
            if rest.starts_with(space) || rest.starts_with(mark) {
                continue;
            }
            c.at = start + mark.len();
            c.after_text = false;
            c.plain = true;
            let content = self.sequence(c, End::Mark(mark));
            c.plain = false;
            if let Some(mut content) = content {
                builder::trim_inlines(&mut content);
                return Some(if mark == "*" { Inline::Emph(content) } else { Inline::Strong(content) });
            }
            c.at = start;
        }
        c.after_text = false;
        None
    }

    /// `` `text`:role: `` or `` `text` ``, whose closing backtick is at `end`.
    fn interpreted(&mut self, rest: &str, end: usize) -> Option<(usize, Inline)> {
        let content = &rest[1..end];
        let after = &rest[end + 1..];
        if let Some(role) = after.strip_prefix(':') {
            let n = suffix_role(role)?;
            let inline = self.apply_role(&role[..n], content);
            return Some((end + 1 + n + 2, inline));
        }
        let role = std::mem::take(&mut self.default_role);
        let inline = self.apply_role(&role, content);
        self.default_role = role;
        Some((end + 1, inline))
    }

    /// `` :role:`text` ``
    fn prefixed_role(&mut self, rest: &str) -> Option<(usize, Inline)> {
        let n = simple_name(&rest[1..]);
        let quoted = rest[1 + n..].strip_prefix(':').filter(|r| n > 0 && r.starts_with('`'))?;
        let end = interpreted_text(quoted)?;
        Some((n + 2 + end + 1, self.apply_role(&rest[1..=n], &quoted[1..end])))
    }

    /// `` `text <url>`_ `` and `` `text <reference_>`_ ``
    fn embedded_link(&mut self, rest: &str) -> Option<(usize, Inline)> {
        let label_len = rest[1..].find(['`', '<'])?;
        let after = rest[1 + label_len..].strip_prefix('<')?;
        let url_len = after.find('>')?;
        let url = &after[..url_len];
        let n = 1 + label_len + 1 + url_len + 1;
        let closing = rest[n..].strip_prefix("`_")?;
        let n = n + 2 + usize::from(closing.starts_with('_'));
        let label = rest[1..1 + label_len].trim();
        if self.in_list && label.lines().skip(1).any(is_list_start) {
            return None;
        }
        let url: String = url.split('\n').map(str::trim).collect();
        let content = if label.is_empty() {
            builder::text(&url)
        } else {
            let mut content = self.plain_text(label);
            builder::trim_inlines(&mut content);
            content
        };
        let (url, target) = match url.strip_suffix('_').filter(|_| !is_uri(&url)) {
            Some(name) => (format!("{REF}{name}"), Destination::Alias(normalize_name(name))),
            None => (url.clone(), Destination::Url(url)),
        };
        self.targets.insert(normalize_name(&stringify(&content)), target);
        Some((n, link(url, content)))
    }

    /// `` _`text` `` or `_name`
    fn inline_target(&mut self, rest: &str) -> Option<(usize, Inline)> {
        let after = &rest[1..];
        let (name, n) = match after.strip_prefix('`') {
            Some(quoted) => {
                let end = quoted.find('`').filter(|&n| n > 0)?;
                (&quoted[..end], end + 3)
            }
            None => {
                let end = simple_name(after);
                if end == 0 {
                    return None;
                }
                (&after[..end], end + 1)
            }
        };
        let content = builder::text(name);
        let id = if name.contains(is_alpha) { auto_identifier(&content, false) } else { String::new() };
        self.targets.insert(normalize_name(name), Destination::Url(format!("#{id}")));
        Some((n, Inline::Span(Attr(id, vec![], vec![]), content)))
    }

    fn apply_role(&mut self, name: &str, content: &str) -> Inline {
        let role = self.roles.get(name).filter(|_| !is_builtin_role(name)).cloned();
        let Some(role) = role else {
            return self.builtin_role(name, &Role::default(), content);
        };
        // Follow the chain of roles that this one is based on.
        let mut merged = role;
        let mut seen = 0;
        while let Some(base) = merged.base.clone() {
            let Some(parent) = self.roles.get(&base).filter(|_| !is_builtin_role(&base)) else {
                return self.builtin_role(&base, &merged, content);
            };
            seen += 1;
            if seen > self.roles.len() {
                self.fail(Error::not_implemented("circular role definitions"));
                break;
            }
            for class in &parent.classes {
                if !merged.classes.contains(class) {
                    merged.classes.push(class.clone());
                }
            }
            merged.format = parent.format.clone().or(merged.format);
            merged.base.clone_from(&parent.base);
        }
        span(merged.classes, builder::text(&unescape(content)))
    }

    /// Renders a role built into the reader; `role` holds the options of the
    /// custom role based on it.
    fn builtin_role(&mut self, name: &str, role: &Role, raw: &str) -> Inline {
        let words = || builder::text(&unescape(raw));
        let classes = || role.classes.clone();
        match name {
            "sup" | "superscript" => Inline::Superscript(words()),
            "sub" | "subscript" => Inline::Subscript(words()),
            "mark" => span(vec!["mark".into()], words()),
            "emphasis" => Inline::Emph(words()),
            "strong" => Inline::Strong(words()),
            "rfc-reference" | "RFC" => {
                let title = format!("RFC {raw}");
                let number = raw.trim_start_matches('0');
                rfc_link(title, format!("http://www.faqs.org/rfcs/rfc{number}.html"))
            }
            "pep-reference" | "PEP" => {
                let zeros = "0".repeat(4usize.saturating_sub(raw.chars().count()));
                rfc_link(format!("PEP {raw}"), format!("http://www.python.org/dev/peps/pep-{zeros}{raw}/"))
            }
            "literal" | "code" => Inline::Code(Attr(String::new(), classes(), vec![]), raw.into()),
            "math" => Inline::Math(MathType::InlineMath, raw.into()),
            "title-reference" | "title" | "t" => span(vec!["title-ref".into()], words()),
            "span" => span(classes(), words()),
            "raw" => Inline::RawInline(role.format.clone().unwrap_or_default(), raw.into()),
            "cite" => self.cite("", raw),
            _ if name.starts_with("cite:") => self.cite(&name[5..], raw),
            _ => {
                let attr = Attr(String::new(), vec!["interpreted-text".into()], vec![("role".into(), name.into())]);
                Inline::Code(attr, raw.into())
            }
        }
    }

    /// Citations as written by sphinxcontrib-bibtex: `{prefix}key{suffix},key2`.
    fn cite(&self, kind: &str, raw: &str) -> Inline {
        let first_mode = match kind {
            "t" | "ct" => CitationMode::AuthorInText,
            "year" | "yearpar" => CitationMode::SuppressAuthor,
            _ => CitationMode::NormalCitation,
        };
        let mut citations = Vec::new();
        for item in split_outside_braces(raw) {
            let (prefix, rest) = braced(item);
            let key_end = rest.find('{').unwrap_or(rest.len());
            let suffix = rest[key_end..].strip_prefix('{').unwrap_or("").replace('}', "");
            citations.push(Citation {
                id: rest[..key_end].to_string(),
                prefix: builder::text(prefix),
                suffix: builder::text(&suffix),
                mode: if citations.is_empty() { first_mode } else { CitationMode::NormalCitation },
                note_num: 0,
                hash: 0,
            });
        }
        Inline::Cite(citations, vec![Inline::Str(raw.into())])
    }
}

fn is_builtin_role(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "sup",
        "superscript",
        "sub",
        "subscript",
        "mark",
        "emphasis",
        "strong",
        "rfc-reference",
        "RFC",
        "pep-reference",
        "PEP",
        "literal",
        "code",
        "math",
        "title-reference",
        "title",
        "t",
        "span",
        "raw",
        "cite",
    ];
    NAMES.contains(&name) || name.starts_with("cite:")
}

/// Length of the mark at the cursor if it is the one that ends the sequence.
fn closes(c: &Cursor, ch: char, end: End, empty: bool) -> Option<usize> {
    let rest = &c.text[c.at..];
    match end {
        End::Text => None,
        End::DoubleQuote => (ch == '"').then_some(1),
        End::SingleQuote => (ch == '\'' && !empty && !rest[1..].starts_with(is_alnum)).then_some(1),
        End::Mark(mark) => (!empty && rest.starts_with(mark)).then_some(mark.len()),
    }
}

/// Appends literal text and records whether markup may follow it.
fn text(c: &mut Cursor, out: &mut Vec<Inline>, s: &str) {
    c.after_text = !s.chars().next_back().is_some_and(may_precede_markup);
    if let Some(Inline::Str(last)) = out.last_mut() {
        last.push_str(s);
    } else {
        out.push(Inline::Str(s.into()));
    }
}

fn rfc_link(title: String, url: String) -> Inline {
    Inline::Link(Attr::empty(), vec![Inline::Str(title.clone())], Target(url, title))
}

fn is_uri(s: &str) -> bool {
    s.split_once(':').is_some_and(|(scheme, _)| uri::is_known_scheme(scheme))
}

fn bare_link(found: Option<(usize, std::borrow::Cow<str>)>, prefix: &str) -> Option<(usize, Inline)> {
    let (n, shown) = found?;
    Some((n, link(format!("{prefix}{}", uri::escape_uri(&shown)), vec![Inline::Str(shown.into_owned())])))
}

/// `` `some name`_ `` and `` `some text`__ ``
fn phrase_reference(rest: &str) -> Option<(usize, Inline)> {
    let end = rest[1..].find('`').filter(|&n| n > 0)? + 1;
    let (name, after) = (&rest[1..end], rest[end + 1..].strip_prefix('_')?);
    let anonymous = after.starts_with('_');
    let after = after.strip_prefix('_').unwrap_or(after);
    if after.starts_with(is_alnum) {
        return None;
    }
    let url = if anonymous { format!("{REF}_") } else { format!("{REF}{name}") };
    Some((end + 2 + usize::from(anonymous), link(url, builder::text(name))))
}

/// `name_` and `name__`, where the name has `n` bytes
fn simple_reference(rest: &str, n: usize) -> Option<(usize, Inline)> {
    let after = rest[n..].strip_prefix('_')?;
    let anonymous = after.starts_with('_');
    if after.strip_prefix('_').unwrap_or(after).starts_with(is_alnum) {
        return None;
    }
    let name = &rest[..n];
    let url = if anonymous { format!("{REF}_") } else { format!("{REF}{name}") };
    Some((n + 1 + usize::from(anonymous), link(url, vec![Inline::Str(name.into())])))
}

/// ``` ``code`` ```
fn literal(rest: &str) -> Option<(usize, Inline)> {
    let after = rest.strip_prefix("``")?;
    let end = after.find("``")?;
    let code = after[..end].trim().replace('\n', " ");
    Some((end + 4, Inline::Code(Attr::empty(), code)))
}

/// `` `text` `` not followed by a letter or digit: index of the closing backtick.
fn interpreted_text(s: &str) -> Option<usize> {
    let mut at = 1;
    while at < s.len() {
        let c = s[at..].chars().next()?;
        match c {
            '\\' => at += 1 + s[at + 1..].chars().next().map_or(0, char::len_utf8),
            '`' if !s[at + 1..].starts_with(is_alnum) => return (at > 1).then_some(at),
            _ => at += c.len_utf8(),
        }
    }
    None
}

/// Length of the role name in `name:` after interpreted text.
fn suffix_role(s: &str) -> Option<usize> {
    let hyphens = s.len() - s.trim_start_matches('-').len();
    let n = simple_name(&s[hyphens..]);
    let end = hyphens + n;
    let after = s[end..].strip_prefix(':')?;
    (n > 0 && !after.starts_with(is_alnum)).then_some(end)
}

/// `|name|`, optionally followed by `_` to make it a link.
fn substitution(rest: &str) -> Option<(usize, Inline)> {
    let after = &rest[1..];
    let mut escaped = false;
    let end = after.find(|c| {
        let closes = c == '|' && !escaped;
        escaped = c == '\\' && !escaped;
        closes
    });
    let end = end.filter(|&n| n > 0 && !after.starts_with(space))?;
    let shown = &rest[..end + 2];
    let n = shown.len();
    let inline = link(format!("{SUBST}{shown}"), builder::text(shown));
    if rest[n..].starts_with('_') {
        return Some((n + 1, link(format!("{REF}{}", &after[..end]), vec![inline])));
    }
    Some((n, inline))
}

/// `[1]_`, `[#]_`, `[#name]_`, `[*]_` or `[citation]_`
fn note_reference(rest: &str, after_text: bool) -> Option<(usize, Inline)> {
    let after = &rest[1..];
    let end = after.find([']', '['])?;
    if !after[end..].starts_with("]_") {
        return None;
    }
    let label = &after[..end];
    let is_note =
        label == "*" || label.starts_with('#') || !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit());
    let name = label.strip_prefix('#').unwrap_or(label);
    if label != "*" && !(is_note && name.is_empty()) && (name.is_empty() || simple_name(name) != name.len()) {
        return None;
    }
    let n = end + 3;
    if is_note {
        return Some((n, link(format!("{NOTE}{label}"), vec![Inline::Str(label.into())])));
    }
    let shown = &rest[..end + 2];
    (!after_text).then(|| (n, link(format!("{REF}{shown}"), vec![Inline::Str(shown.into())])))
}

fn split_outside_braces(s: &str) -> Vec<&str> {
    let mut depth = 0usize;
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in s.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// Splits `{text}rest`.
fn braced(s: &str) -> (&str, &str) {
    match s.strip_prefix('{').and_then(|r| r.split_once('}')) {
        Some(parts) => parts,
        None => ("", s),
    }
}
