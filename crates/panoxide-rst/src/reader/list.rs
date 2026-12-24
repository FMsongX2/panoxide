//! Bullet, enumerated, definition, field and option lists.

use super::block::{body, continues, dedent, indent, indented_block, is_blank, skip_blank};
use super::{Reader, MAX_DEPTH};
use panoxide_core::ast::*;
use panoxide_core::util::{is_alnum, is_alpha};

type Parsed = Option<(Vec<Block>, usize)>;

/// Enumerator of a list item. `#` takes any style.
#[derive(Clone, Copy, PartialEq)]
enum Marker {
    Bullet,
    Number { start: i64, style: ListNumberStyle, delim: ListNumberDelim },
}

/// A term and what it stands for.
type Definition = (Vec<Inline>, Vec<Vec<Block>>);

impl Reader<'_> {
    pub(super) fn list(&mut self, lines: &[&str], i: usize) -> Parsed {
        let (marker, _) = marker(lines[i], None)?;
        let mut items = Vec::new();
        let mut at = i;
        let mut next = i;
        while let Some((item, end)) = lines.get(at).and_then(|_| list_item(lines, at, marker)) {
            let outer = std::mem::replace(&mut self.in_list, true);
            items.push(self.blocks_after_marker(&item));
            self.in_list = outer;
            next = end;
            at = skip_blank(lines, end);
        }
        if items.is_empty() {
            return None;
        }
        compact(&mut items);
        let list = match marker {
            Marker::Bullet => Block::BulletList(items),
            Marker::Number { start, style, delim } => Block::OrderedList(ListAttributes(start, style, delim), items),
        };
        Some((vec![list], next))
    }

    pub(super) fn definition_list(&mut self, lines: &[&str], i: usize) -> Parsed {
        let is_item = |at: usize| {
            let at_body = |l: &&str| indent(l) > 0 && !is_blank(l);
            lines.get(at).is_some_and(|l| indent(l) == 0 && !continues(l)) && lines.get(at + 1).is_some_and(at_body)
        };
        let mut items = Vec::new();
        let (mut at, mut next) = (i, i);
        while is_item(at) && !lines[at].starts_with("..") {
            let term = self.inlines(lines[at]);
            let (def, end) = indented_block(lines, at + 1);
            items.push((term, vec![self.blocks(&def)]));
            next = end;
            at = skip_blank(lines, end);
        }
        (!items.is_empty()).then(|| (vec![Block::DefinitionList(items)], next))
    }

    pub(super) fn field_list(&mut self, lines: &[&str], i: usize) -> Parsed {
        let (items, next) = self.fields(lines, i);
        (!items.is_empty()).then(|| (vec![Block::DefinitionList(items)], next))
    }

    fn fields(&mut self, lines: &[&str], i: usize) -> (Vec<Definition>, usize) {
        let mut items = Vec::new();
        let (mut at, mut next) = (i, i);
        loop {
            let Some((name, value, end)) = field(lines, at) else {
                // Indented fields after a blank line belong to the same list.
                let indented = lines.get(at).is_some_and(|l| at > i && indent(l) > 0 && !is_blank(l));
                if indented && self.depth < MAX_DEPTH {
                    let (inner, _) = indented_block(lines, at);
                    self.depth += 1;
                    let (more, n) = self.fields(&inner, 0);
                    self.depth -= 1;
                    if n > 0 {
                        items.extend(more);
                        next = at + n;
                        at = skip_blank(lines, next);
                        continue;
                    }
                }
                break;
            };
            let term = self.inlines(name);
            let mut blocks = self.blocks(&value);
            if let [Block::Para(_)] = blocks.as_slice() {
                make_plain(&mut blocks);
            }
            items.push((term, vec![blocks]));
            next = end;
            at = skip_blank(lines, end);
        }
        (items, next)
    }

    pub(super) fn option_list(&mut self, lines: &[&str], i: usize) -> Parsed {
        let mut items = Vec::new();
        let (mut at, mut next) = (i, i);
        while let Some((option, first)) = lines.get(at).and_then(|l| options(l)) {
            let (rest, end) = body(lines, at + 1);
            let mut text = vec![first];
            text.extend(rest);
            let code = Inline::Code(Attr::empty(), option.to_string());
            items.push((vec![code], vec![self.blocks(&text)]));
            next = end;
            at = skip_blank(lines, end);
        }
        (!items.is_empty()).then(|| (vec![Block::DefinitionList(items)], next))
    }
}

/// `:name: value`: the name, the lines of the value and the line after it.
/// The value continues only when the next line is indented.
pub(super) fn field<'t>(lines: &[&'t str], i: usize) -> Option<(&'t str, Vec<&'t str>, usize)> {
    let line = lines.get(i)?.strip_prefix(':')?;
    let colon = line.find(':').filter(|&n| n > 0)?;
    let (name, first) = (&line[..colon], &line[colon + 1..]);
    if !first.is_empty() && indent(first) == 0 {
        return None;
    }
    let mut value = vec![first.trim()];
    let (rest, next) = body(lines, i + 1);
    value.extend(rest);
    Some((name.trim(), value, next))
}

pub(super) fn is_list_start(line: &str) -> bool {
    marker(line, None).is_some()
}

/// Lines of the list item at `i` without marker and indentation, and the line after it.
fn list_item<'t>(lines: &[&'t str], i: usize, list: Marker) -> Option<(Vec<&'t str>, usize)> {
    let (_, len) = marker(lines[i], Some(list))?;
    let rest = &lines[i][len..];
    let n = len + indent(rest).max(usize::from(list != Marker::Bullet));
    let mut item = vec![rest.trim_start()];
    let mut end = i + 1;
    for (j, line) in lines.iter().enumerate().skip(i + 1) {
        if is_blank(line) {
            item.push("");
        } else if indent(line) >= n {
            item.push(dedent(line, n));
            end = j + 1;
        } else {
            break;
        }
    }
    item.truncate(end - i);
    let ends = lines.get(end).is_none_or(|l| is_blank(l) || marker(l, Some(list)).is_some());
    ends.then_some((item, end))
}

/// The marker at the start of a line and its length. With `list`, the marker
/// must continue that list.
fn marker(line: &str, list: Option<Marker>) -> Option<(Marker, usize)> {
    let c = line.chars().next()?;
    if matches!(c, '-' | '+' | '*' | '•' | '‣' | '⁃') {
        let len = c.len_utf8();
        let ok = matches!(list, None | Some(Marker::Bullet)) && (line.len() == len || indent(&line[len..]) > 0);
        return ok.then_some((Marker::Bullet, len));
    }
    let open = usize::from(c == '(');
    let name = line[open..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '#')).filter(|&n| n > 0)? + open;
    let delim = match (open, line.as_bytes()[name]) {
        (1, b')') => ListNumberDelim::TwoParens,
        (0, b')') => ListNumberDelim::OneParen,
        (0, b'.') => ListNumberDelim::Period,
        _ => return None,
    };
    if indent(&line[name + 1..]) == 0 {
        return None;
    }
    let label = &line[open..name];
    let marker = match list {
        None => {
            let (start, style) = number(label)?;
            let delim = match style {
                ListNumberStyle::DefaultStyle if delim == ListNumberDelim::Period => ListNumberDelim::DefaultDelim,
                _ => delim,
            };
            Marker::Number { start, style, delim }
        }
        Some(list @ Marker::Number { style, delim: expected, .. }) => {
            let expected = match expected {
                ListNumberDelim::DefaultDelim => ListNumberDelim::Period,
                d => d,
            };
            if delim != expected || !(label == "#" || has_style(label, style)) {
                return None;
            }
            list
        }
        Some(Marker::Bullet) => return None,
    };
    Some((marker, name + 1))
}

fn number(label: &str) -> Option<(i64, ListNumberStyle)> {
    if label == "#" {
        return Some((1, ListNumberStyle::DefaultStyle));
    }
    let first = label.as_bytes()[0];
    if label.len() == 1 && first.is_ascii_alphabetic() && !first.eq_ignore_ascii_case(&b'i') {
        let n = (first.to_ascii_lowercase() - b'a') as i64 + 1;
        let style = if first.is_ascii_lowercase() { ListNumberStyle::LowerAlpha } else { ListNumberStyle::UpperAlpha };
        return Some((n, style));
    }
    if label.bytes().all(|b| b.is_ascii_digit()) {
        let n = label.bytes().fold(0i64, |n, b| n.wrapping_mul(10).wrapping_add((b - b'0') as i64));
        return Some((n, ListNumberStyle::Decimal));
    }
    let style = if first.is_ascii_lowercase() { ListNumberStyle::LowerRoman } else { ListNumberStyle::UpperRoman };
    has_style(label, style).then(|| (roman(&label.to_ascii_lowercase()).unwrap_or(0), style))
}

fn has_style(label: &str, style: ListNumberStyle) -> bool {
    use ListNumberStyle::*;
    match style {
        Example => false,
        DefaultStyle | Decimal => label.bytes().all(|b| b.is_ascii_digit()),
        LowerAlpha => label.len() == 1 && label.bytes().all(|b| b.is_ascii_lowercase()),
        UpperAlpha => label.len() == 1 && label.bytes().all(|b| b.is_ascii_uppercase()),
        LowerRoman => roman(label).is_some(),
        UpperRoman => label.bytes().all(|b| b.is_ascii_uppercase()) && roman(&label.to_ascii_lowercase()).is_some(),
    }
}

/// Value of a lowercase Roman numeral, allowing any number of `m`, `c`, `x` and `i`.
fn roman(s: &str) -> Option<i64> {
    let mut rest = s;
    let mut n = 0;
    for (digit, value, repeat) in [
        ("m", 1000, true),
        ("cm", 900, false),
        ("d", 500, false),
        ("cd", 400, false),
        ("c", 100, true),
        ("xc", 90, false),
        ("l", 50, false),
        ("xl", 40, false),
        ("x", 10, true),
        ("ix", 9, false),
        ("v", 5, false),
        ("iv", 4, false),
        ("i", 1, true),
    ] {
        while let Some(r) = rest.strip_prefix(digit) {
            n += value;
            rest = r;
            if !repeat {
                break;
            }
        }
    }
    (rest.is_empty() && !s.is_empty()).then_some(n)
}

fn is_list(b: &Block) -> bool {
    matches!(b, Block::BulletList(_) | Block::OrderedList(..) | Block::DefinitionList(_))
}

pub(super) fn make_plain(blocks: &mut [Block]) {
    for b in blocks {
        if let Block::Para(i) = b {
            *b = Block::Plain(std::mem::take(i));
        }
    }
}

/// Decides between paragraphs and plain text for the text of list items.
fn compact(items: &mut [Vec<Block>]) {
    let simple = |item: &Vec<Block>| match item.as_slice() {
        [] | [_] => true,
        [Block::Para(_) | Block::Plain(_), list] => is_list(list),
        _ => false,
    };
    if items.iter().all(simple) {
        items.iter_mut().for_each(|i| make_plain(i));
        return;
    }
    let paras = items.iter().flatten().filter(|b| matches!(b, Block::Para(_))).count();
    match items.last_mut().and_then(|i| i.last_mut()) {
        // The only paragraph, at the very end.
        Some(last @ Block::Para(_)) if paras == 1 => make_plain(std::slice::from_mut(last)),
        _ if paras > 0 => {
            for b in items.iter_mut().flatten() {
                if let Block::Plain(i) = b {
                    *b = Block::Para(std::mem::take(i));
                }
            }
        }
        _ => {}
    }
}

/// Splits an option list line into its options and the description.
fn options(line: &str) -> Option<(&str, &str)> {
    let mut end = option(line)?;
    while let Some(rest) = line[end..].strip_prefix(',') {
        let next = end + 1 + indent(rest);
        end = next + option(&line[next..])?;
    }
    let rest = &line[end..];
    (is_blank(rest) || indent(rest) >= 2).then(|| (&line[..end], rest.trim()))
}

/// Length of one option (`-a`, `--all`, `/A`) with its argument.
fn option(s: &str) -> Option<usize> {
    let word = |s: &str| s.find(|c| !(is_alnum(c) || matches!(c, '-' | '_'))).unwrap_or(s.len());
    let (name, separators): (usize, &[char]) = if let Some(long) = s.strip_prefix("--") {
        let n = word(long);
        if !long.starts_with(is_alnum) || long[..n].chars().nth(1).is_none() {
            return None;
        }
        (n + 2, &[' ', '='])
    } else {
        let c = s.strip_prefix(['-', '/'])?.chars().next()?;
        if !(is_alnum(c) || s.starts_with("/?")) {
            return None;
        }
        (1 + c.len_utf8(), &[' '])
    };
    let rest = &s[name..];
    let after = rest.strip_prefix(separators);
    let argument = match after.unwrap_or(rest) {
        _ if after.is_none() && (s.starts_with("--") || s.starts_with('/')) => 0,
        a if a.starts_with('<') => a.find('>').map_or(0, |n| n + 1),
        a if a.starts_with(is_alpha) => word(a),
        _ => 0,
    };
    Some(if argument == 0 { name } else { name + usize::from(after.is_some()) + argument })
}
