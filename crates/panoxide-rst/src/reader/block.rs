//! Block structure other than lists, tables and directives.

use super::list::is_list_start;
use super::{normalize_name, Destination, Reader, MAX_DEPTH};
use panoxide_core::ast::*;
use panoxide_core::uri::escape_uri;
use panoxide_core::util::{is_alnum, stringify};
use panoxide_core::Error;

pub(super) fn is_blank(line: &str) -> bool {
    line.chars().all(is_space)
}

/// With `--preserve-tabs`, tabs that indent a line are followed by this many
/// placeholders for spaces, less one: removing one level of indentation from
/// a tab leaves those spaces.
pub(super) const PAD: char = '\u{f8ff}';

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | PAD)
}

/// Number of characters of indentation. Placeholders count only once the tab
/// before them is removed.
pub(super) fn indent(line: &str) -> usize {
    let mut after_tab = false;
    let mut n = 0;
    for c in line.chars().take_while(|&c| is_space(c)) {
        after_tab = c == '\t' || after_tab && c == PAD;
        n += usize::from(c != PAD || !after_tab);
    }
    n
}

/// Removes up to `n` columns of indentation.
pub(super) fn dedent(line: &str, n: usize) -> &str {
    let len = line.chars().take(n).take_while(|&c| is_space(c)).map(char::len_utf8).sum();
    &line[len..]
}

/// Marks the tabs that indent lines, see [`PAD`].
pub(super) fn pad_tabs(text: &str, tab_stop: usize) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for line in text.split_inclusive('\n') {
        let n = line.len() - line.trim_start_matches([' ', '\t']).len();
        for c in line[..n].chars() {
            out.push(c);
            if c == '\t' {
                out.extend(std::iter::repeat_n(PAD, tab_stop.saturating_sub(1)));
            }
        }
        out.push_str(&line[n..]);
    }
    out
}

/// Text with the placeholders of [`pad_tabs`] removed or replaced by spaces.
pub(super) fn unpad(text: String) -> String {
    if !text.contains(PAD) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut after_tab = false;
    for c in text.chars() {
        if c != PAD {
            out.push(c);
            after_tab = c == '\t';
        } else if !after_tab {
            out.push(' ');
        }
    }
    out
}

/// Index of the first line at or after `i` that is not blank.
pub(super) fn skip_blank(lines: &[&str], mut i: usize) -> usize {
    while lines.get(i).is_some_and(|l| is_blank(l)) {
        i += 1;
    }
    i
}

/// Collects the indented lines starting at `i`, which must be one, and blank
/// lines between them, without the indentation of the first.
pub(super) fn indented_block<'t>(lines: &[&'t str], i: usize) -> (Vec<&'t str>, usize) {
    let n = indent(lines[i]);
    let mut out: Vec<&str> = Vec::new();
    let mut end = i;
    for (j, line) in lines.iter().enumerate().skip(i) {
        if is_blank(line) {
            out.push("");
        } else if indent(line) > 0 {
            out.push(dedent(line, n));
            end = j + 1;
        } else {
            break;
        }
    }
    out.truncate(end - i);
    (out, end)
}

/// The indented block that starts at `i`, or nothing when line `i` is not indented.
pub(super) fn body<'t>(lines: &[&'t str], i: usize) -> (Vec<&'t str>, usize) {
    match lines.get(i) {
        Some(l) if !is_blank(l) && indent(l) > 0 => indented_block(lines, i),
        _ => (Vec::new(), i),
    }
}

/// Whether text in backticks extends over the end of the first `n` lines.
fn splits_literal(lines: &[&str], n: usize) -> bool {
    let before = lines[..n].join("\n");
    let mut rest = before.as_str();
    while let Some(at) = rest.find('`') {
        if continues(&rest[..at]) {
            rest = &rest[at + 1..];
            continue;
        }
        let mark = if rest[at..].starts_with("``") { "``" } else { "`" };
        let inner = &rest[at + mark.len()..];
        match inner.find(mark) {
            Some(end) => rest = &inner[end + mark.len()..],
            None => return lines[n..].iter().take_while(|l| !is_blank(l)).any(|l| l.contains(mark)),
        }
    }
    false
}

/// Number of lines up to the end of a literal that started before them.
fn closes_literal(lines: &[&str]) -> Option<usize> {
    lines.iter().position(|l| l.contains("``")).map(|n| n + 1)
}

fn is_line_char(c: char) -> bool {
    c.is_ascii_punctuation()
}

/// The character of a line made of one repeated punctuation character, and
/// the length of that line without trailing spaces.
fn rule(line: &str) -> Option<(char, usize)> {
    let line = line.trim_end_matches([' ', '\t']);
    let c = line.chars().next().filter(|&c| is_line_char(c))?;
    line.bytes().all(|b| b == c as u8).then_some((c, line.len()))
}

/// Whether the line ends with an unescaped backslash, which joins it with the next one.
pub(super) fn continues(line: &str) -> bool {
    line.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
}

type Parsed = Option<(Vec<Block>, usize)>;

impl Reader<'_> {
    /// Parses a sequence of blocks.
    pub(super) fn blocks(&mut self, lines: &[&str]) -> Vec<Block> {
        let mut out = Vec::new();
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.fail(Error::not_implemented("reStructuredText nested this deeply"));
        } else {
            let mut i = skip_blank(lines, 0);
            while i < lines.len() && self.error.is_none() {
                let (blocks, next) = self.block(lines, i);
                out.extend(blocks);
                i = skip_blank(lines, next);
            }
        }
        self.depth -= 1;
        out
    }

    /// Parses text that starts after a marker. If the text begins on the line
    /// after the marker, its first block is always a paragraph.
    pub(super) fn blocks_after_marker(&mut self, lines: &[&str]) -> Vec<Block> {
        match lines {
            [first, second, ..] if is_blank(first) && !is_blank(second) => {
                let (mut blocks, next) = self.paragraph(lines, 1);
                blocks.extend(self.blocks(&lines[next..]));
                blocks
            }
            _ => self.blocks(lines),
        }
    }

    /// Parses the block that starts at line `i`, which must not be blank.
    /// Returns it with the index of the line after it.
    pub(super) fn block(&mut self, lines: &[&str], i: usize) -> (Vec<Block>, usize) {
        let line = lines[i];
        if indent(line) > 0 {
            let (inner, next) = indented_block(lines, i);
            return (vec![Block::BlockQuote(self.blocks(&inner))], next);
        }
        let found = match line.as_bytes()[0] {
            b':' => self.field_list(lines, i),
            b'-' | b'/' => self.option_list(lines, i),
            b'.' if line.starts_with("..") => self.explicit_markup(lines, i),
            b'_' if line.starts_with("__ ") => self.anonymous_target(&line[3..], lines, i),
            _ => None,
        };
        found
            .or_else(|| self.header(lines, i))
            .or_else(|| self.special_block(lines, i))
            .or_else(|| self.list(lines, i))
            .or_else(|| self.definition_list(lines, i))
            .unwrap_or_else(|| self.paragraph(lines, i))
    }

    /// Blocks recognized by their first characters.
    fn special_block(&mut self, lines: &[&str], i: usize) -> Parsed {
        let line = lines[i];
        // With more than one blank line after it, it is a paragraph.
        if line.trim_end() == "::" && !lines.get(i + 2).is_some_and(|l| is_blank(l)) {
            if let Some(found) = self.literal_block(lines, i + 1) {
                return Some(found);
            }
        }
        if self.literate && line.starts_with('>') {
            return Some(literate_code(lines, i));
        }
        match line.as_bytes()[0] {
            b'=' => {
                if let Some((table, next)) = self.simple_table(lines, i) {
                    return Some((vec![table], next));
                }
            }
            b'+' => {
                if let Some((table, next)) = self.grid_table(lines, i) {
                    return Some((vec![table], next));
                }
            }
            b'|' => {
                if let Some(found) = self.line_block(lines, i) {
                    return Some(found);
                }
            }
            _ => {}
        }
        let is_rule = rule(line).is_some_and(|r| r.1 >= 4);
        (is_rule && lines.get(i + 1).is_none_or(|l| is_blank(l))).then(|| (vec![Block::HorizontalRule], i + 1))
    }

    fn header(&mut self, lines: &[&str], i: usize) -> Parsed {
        let (title, style, next) = overlined(lines, i).or_else(|| underlined(lines, i))?;
        self.open_literal = false;
        let content = self.inlines(title);
        // Such a literal extends beyond the line under the title.
        if self.open_literal && closes_literal(&lines[next..]).is_some() {
            return None;
        }
        let level = self.header_styles.iter().position(|s| *s == style).unwrap_or_else(|| {
            self.header_styles.push(style);
            self.header_styles.len() - 1
        });
        let id = self.heading_id(&content);
        self.targets.insert(normalize_name(&stringify(&content)), Destination::Url(format!("#{id}")));
        Some((vec![Block::Header(level as i64 + 1, Attr(id, vec![], vec![]), content)], next))
    }

    /// Text up to the next blank line, and the literal block it announces with `::`.
    pub(super) fn paragraph(&mut self, lines: &[&str], i: usize) -> (Vec<Block>, usize) {
        let mut end = i + 1;
        while end < lines.len() && (!is_blank(lines[end]) || continues(lines[end - 1])) {
            // In list items a nested list needs no blank line before it.
            if self.in_list
                && !continues(lines[end - 1])
                && is_list_start(lines[end])
                && !splits_literal(&lines[i..], end - i)
            {
                return (vec![Block::Plain(self.inlines(&lines[i..end].join("\n")))], end);
            }
            end += 1;
        }
        let (content, literal, unfinished) = loop {
            let mut text = lines[i..end].join("\n");
            let unfinished = end == lines.len() && continues(lines[end - 1]);
            let trimmed = text.trim_end().len();
            text.truncate(trimmed);
            let literal = text.ends_with("::");
            if literal {
                text.pop();
            }
            self.open_literal = false;
            let content = self.inlines(&text);
            // A literal that is not closed continues in the next paragraphs.
            let more = if self.open_literal { closes_literal(&lines[end..]) } else { None };
            let Some(more) = more else {
                break (content, literal, unfinished);
            };
            end += more;
            while end < lines.len() && (!is_blank(lines[end]) || continues(lines[end - 1])) {
                end += 1;
            }
        };
        if unfinished && content.is_empty() {
            return (Vec::new(), end);
        }
        let mut out = vec![if unfinished { Block::Plain(content) } else { Block::Para(content) }];
        if literal {
            if let Some((code, next)) = self.literal_block(lines, end) {
                out.extend(code);
                return (out, next);
            }
        }
        (out, end)
    }

    /// The indented or quoted literal block after line `i`, which must be blank.
    fn literal_block(&mut self, lines: &[&str], i: usize) -> Parsed {
        if !lines.get(i).is_some_and(|l| is_blank(l)) {
            return None;
        }
        let start = skip_blank(lines, i);
        let first = lines.get(start)?;
        let (code, next) = if indent(first) > 0 {
            let (code, next) = indented_block(lines, start);
            (code.join("\n"), next)
        } else {
            let quote = first.chars().next().filter(|&c| is_line_char(c))?;
            let n = lines[start..].iter().take_while(|l| l.starts_with(quote)).count();
            (lines[start..start + n].join("\n"), start + n)
        };
        let classes = self.highlight_language.iter().cloned().collect();
        Some((vec![Block::CodeBlock(Attr(String::new(), classes, vec![]), unpad(code))], next))
    }

    fn line_block(&mut self, lines: &[&str], mut i: usize) -> Parsed {
        let mut out = Vec::new();
        while let Some(rest) = lines.get(i).and_then(|l| l.strip_prefix('|')) {
            i += 1;
            if is_blank(rest) {
                out.push(Vec::new());
                continue;
            }
            let Some(rest) = rest.strip_prefix(' ') else {
                i -= 1;
                break;
            };
            let spaces = indent(rest);
            let mut text = "\u{a0}".repeat(spaces);
            text.push_str(rest[spaces..].trim_end());
            while let Some(l) = lines.get(i).filter(|l| indent(l) > 0 && !is_blank(l)) {
                text.push(' ');
                text.push_str(l.trim());
                i += 1;
            }
            out.push(self.inlines(&text));
        }
        (!out.is_empty()).then(|| (vec![Block::LineBlock(out)], i))
    }

    /// Markup after `..`: footnotes, citations, targets, substitution
    /// definitions, directives and comments.
    fn explicit_markup(&mut self, lines: &[&str], i: usize) -> Parsed {
        let rest = &lines[i][2..];
        if !rest.is_empty() && indent(rest) == 0 {
            return None;
        }
        let rest = rest.trim_start();
        let found = match rest.as_bytes().first() {
            Some(b'[') => self.note(rest, lines, i),
            Some(b'_') => match rest.strip_prefix("__:") {
                Some(target) if target.is_empty() || indent(target) > 0 => self.anonymous_target(target, lines, i),
                _ => self.target(&rest[1..], lines, i),
            },
            Some(b'|') => self.substitution(rest, lines, i),
            Some(_) => self.directive(rest, lines, i),
            None => None,
        };
        Some(found.unwrap_or_else(|| (Vec::new(), body(lines, i + 1).1)))
    }

    /// `[label] text`, a footnote or a citation.
    fn note(&mut self, rest: &str, lines: &[&str], i: usize) -> Parsed {
        let (label, first) = rest[1..].split_once(']')?;
        if !(first.is_empty() || first.starts_with(' ')) {
            return None;
        }
        let is_note = label == "*" || label.starts_with('#') || label.bytes().all(|b| b.is_ascii_digit());
        let name = if is_note { label.trim_start_matches(['#', '*']) } else { label };
        if label.is_empty() || !name.is_empty() && simple_name(name) != name.len() {
            return None;
        }
        let start = skip_blank(lines, i + 1);
        let (rest, next) = body(lines, start);
        let next = if rest.is_empty() { i + 1 } else { next };
        let mut content = vec![first.trim_start()];
        content.extend(std::iter::repeat_n("", start - i - 1));
        content.extend(rest);
        if is_note {
            // Parsed at the end, when all roles are known.
            self.notes.push((label.to_string(), content.join("\n")));
        } else {
            let blocks = self.blocks_after_marker(&content);
            self.citation_keys.insert(normalize_name(label), label.to_string());
            self.citations.insert(label.to_string(), blocks);
        }
        Some((Vec::new(), next))
    }

    /// All citations as a definition list, or nothing if there are none.
    pub(super) fn citation_list(&mut self) -> Option<Block> {
        if self.citations.is_empty() {
            return None;
        }
        let items = std::mem::take(&mut self.citations).into_iter().map(|(label, blocks)| {
            let attr = Attr(label.clone(), vec!["citation-label".into()], vec![]);
            (vec![Inline::Span(attr, vec![Inline::Str(label)])], vec![blocks])
        });
        let list = Block::DefinitionList(items.collect());
        Some(Block::Div(Attr("citations".into(), vec![], vec![]), vec![list]))
    }

    /// `__ target` or `.. __: target`; `first` is what follows the marker.
    fn anonymous_target(&mut self, first: &str, lines: &[&str], i: usize) -> Parsed {
        match target_text(first, lines, i) {
            Some((url, next)) => {
                self.anonymous_targets.push(parse_target(&url));
                Some((Vec::new(), next))
            }
            None => {
                let found = self.internal_target("_", lines, i)?;
                self.anonymous_targets.push(Destination::Url("#_".into()));
                Some(found)
            }
        }
    }

    /// `name: target`, `` `name`: target`` or, for an internal target, `name:`.
    fn target(&mut self, rest: &str, lines: &[&str], i: usize) -> Parsed {
        let (name, rest) = target_name(rest)?;
        let key = normalize_name(&name);
        if let Some((url, next)) = target_text(rest, lines, i) {
            self.targets.insert(key, parse_target(&url));
            return Some((Vec::new(), next));
        }
        // A target followed by another one is an alias of it.
        let next = skip_blank(lines, i + 1);
        let following = lines.get(next).and_then(|l| l.strip_prefix(".. _")).and_then(target_name);
        if let Some((other, rest)) = following {
            if target_text(rest, lines, next).is_some() {
                self.targets.insert(key, Destination::Alias(normalize_name(&other)));
                return Some((Vec::new(), i + 1));
            }
        }
        let outer = self.targets.insert(key.clone(), Destination::Url(format!("#{name}")));
        let found = self.internal_target(&name, lines, i);
        if found.is_none() {
            // Nothing follows, so this was a comment.
            match outer {
                Some(target) => self.targets.insert(key, target),
                None => self.targets.remove(&key),
            };
        }
        found
    }

    /// Attaches the identifier `id` to the block after line `i`.
    fn internal_target(&mut self, id: &str, lines: &[&str], i: usize) -> Parsed {
        let start = skip_blank(lines, i + 1);
        if start >= lines.len() {
            return None;
        }
        self.depth += 1;
        let (mut blocks, next) = if self.depth > MAX_DEPTH {
            self.fail(Error::not_implemented("reStructuredText nested this deeply"));
            (Vec::new(), lines.len())
        } else {
            self.block(lines, start)
        };
        self.depth -= 1;
        if let [Block::Header(_, attr, content)] = blocks.as_mut_slice() {
            if attr.0.is_empty() || self.generated_ids.remove(&attr.0) {
                attr.0 = id.to_string();
            } else {
                content.push(Inline::Span(Attr(id.to_string(), vec![], vec![]), vec![]));
            }
            return Some((blocks, next));
        }
        Some((vec![Block::Div(Attr(id.to_string(), vec![], vec![]), blocks)], next))
    }
}

/// `=====`, title, `=====`: the title, its style and the line after it.
fn overlined<'t>(lines: &[&'t str], i: usize) -> Option<(&'t str, (char, bool), usize)> {
    let over = rule(lines[i])?;
    let title = lines.get(i + 1).filter(|l| !is_blank(l))?.trim();
    let under = rule(lines.get(i + 2)?)?;
    (over == under && title.chars().count() <= over.1).then_some((title, (over.0, true), i + 3))
}

/// Title and `=====`.
fn underlined<'t>(lines: &[&'t str], i: usize) -> Option<(&'t str, (char, bool), usize)> {
    let title = lines[i].trim_end();
    let under = rule(lines.get(i + 1)?)?;
    (title.chars().count() <= under.1).then_some((title, (under.0, false), i + 2))
}

/// Bird tracks: consecutive lines starting with `>`.
fn literate_code(lines: &[&str], i: usize) -> (Vec<Block>, usize) {
    let n = lines[i..].iter().take_while(|l| l.starts_with('>')).count();
    let code = &lines[i..i + n];
    let spaced = code.iter().all(|l| l[1..].is_empty() || l[1..].starts_with(' '));
    let text = code.iter().map(|l| if spaced { dedent(&l[1..], 1) } else { &l[1..] }).collect::<Vec<_>>().join("\n");
    let text = unpad(text);
    let attr = Attr(String::new(), vec!["haskell".into(), "literate".into()], vec![]);
    (vec![Block::CodeBlock(attr, text)], i + n)
}

/// Length of the simple reference name (alphanumerics with single internal
/// punctuation characters) at the start of `s`.
pub(super) fn simple_name(s: &str) -> usize {
    let mut len = 0;
    loop {
        let from = if len == 0 { 0 } else { len + usize::from(s[len..].starts_with(['-', '_', '.', ':', '+'])) };
        let n = s[from..].find(|c| !is_alnum(c)).unwrap_or(s.len() - from);
        if n == 0 || from == len && len > 0 {
            return len;
        }
        len = from + n;
    }
}

/// Splits `name: rest` or `` `name`: rest`` and unescapes the name.
fn target_name(s: &str) -> Option<(String, &str)> {
    let at_end = |rest: &str| rest.is_empty() || rest.starts_with([' ', '\t']);
    if let Some(quoted) = s.strip_prefix('`') {
        let (name, rest) = quoted.split_once("`:")?;
        return (!name.is_empty() && at_end(rest)).then(|| (name.replace('\\', ""), rest));
    }
    let mut escaped = false;
    for (at, c) in s.char_indices() {
        if c == ':' && !escaped && at > 0 && at_end(&s[at + 1..]) {
            return Some((s[..at].trim_end().replace('\\', ""), &s[at + 1..]));
        }
        escaped = c == '\\' && !escaped;
    }
    None
}

/// The URL given after a target name, continued on indented lines, and the
/// line after it. `None` for an internal target.
fn target_text(first: &str, lines: &[&str], i: usize) -> Option<(String, usize)> {
    let mut url = first.trim().to_string();
    let mut next = i + 1;
    if url.is_empty() {
        let line = lines.get(next).filter(|l| !is_blank(l))?;
        if line.starts_with(".. _") && target_name(&line[4..]).is_some() {
            return None;
        }
        url.push_str(line.trim());
        next += 1;
    }
    while let Some(line) = lines.get(next).filter(|l| indent(l) > 0 && !is_blank(l)) {
        url.push_str(line.trim());
        next += 1;
    }
    Some((url, next))
}

/// Recognizes `name_` and `` `some name`_ `` as references to other targets.
fn parse_target(url: &str) -> Destination {
    match url.strip_suffix('_') {
        Some(name) => {
            let quoted = name.strip_prefix('`').and_then(|n| n.strip_suffix('`'));
            Destination::Alias(normalize_name(quoted.unwrap_or(name)))
        }
        None => Destination::Url(escape_uri(url).into_owned()),
    }
}
