//! Bullet, ordered, example, task and definition lists.

use crate::block::is_rule;
use crate::link::example_label_len;
use crate::parser::{blank_at, dedent, indent, is_blank, line_at, Context, Parser};
use panoxide_core::ast::*;
use panoxide_core::builder::{push_inline, trim_inlines};
use panoxide_core::ext::*;

type Blocks = Vec<Block>;

/// A list marker at the start of a line.
#[derive(Debug, Clone)]
struct Marker {
    kind: MarkerKind,
    /// Column where the marker starts and offset where it ends.
    column: usize,
    end: usize,
}

#[derive(Debug, Clone, PartialEq)]
enum MarkerKind {
    Bullet,
    Ordered { start: i64, style: ListNumberStyle, delim: ListNumberDelim, label: Option<String> },
}

impl<'s> Parser<'s, '_, '_> {
    fn bullet_marker(&self, line: &str) -> Option<Marker> {
        let (column, lead) = indent(line, self.tab());
        let b = line.as_bytes();
        if column >= self.tab() || !matches!(b.get(lead), Some(b'-' | b'+' | b'*')) || is_rule(line) {
            return None;
        }
        matches!(b.get(lead + 1), None | Some(b' ' | b'\t')).then_some(Marker {
            kind: MarkerKind::Bullet,
            column,
            end: lead + 1,
        })
    }

    /// Parses an ordered list marker. `like` is the marker of the list the
    /// item would continue, which decides ambiguous letters.
    fn ordered_marker(&self, line: &str, like: Option<(ListNumberStyle, ListNumberDelim)>) -> Option<Marker> {
        let fancy = self.has(FANCY_LISTS);
        self.any_marker(line, like, fancy, fancy && self.has(EXAMPLE_LISTS))
    }

    /// The marker of an ordered list; `fancy` allows all styles and `examples`
    /// example lists.
    fn any_marker(
        &self,
        line: &str,
        like: Option<(ListNumberStyle, ListNumberDelim)>,
        fancy: bool,
        examples: bool,
    ) -> Option<Marker> {
        use ListNumberDelim::*;
        use ListNumberStyle::*;
        let (column, lead) = indent(line, self.tab());
        if column >= self.tab() {
            return None;
        }
        let mut i = lead;
        let open = line[i..].starts_with('(');
        if open {
            i += 1;
        }
        let rest = &line[i..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let mut label = None;
        let (start, style, n) = if examples && rest[digits..].starts_with('@') {
            let l = example_label_len(&rest[digits + 1..]);
            if l > 0 {
                label = Some(rest[digits + 1..digits + 1 + l].to_string());
            }
            (number(&rest[..digits]).unwrap_or(0), Example, digits + 1 + l)
        } else if digits > 0 {
            (number(&rest[..digits])?, if fancy { Decimal } else { DefaultStyle }, digits)
        } else if rest.starts_with('#') {
            (1, DefaultStyle, 1)
        } else if fancy {
            letters(rest, like.map(|l| l.0))?
        } else {
            return None;
        };
        let after = &rest[n..];
        let delim = match (open, after.as_bytes().first()) {
            (true, Some(b')')) => TwoParens,
            (false, Some(b')')) => OneParen,
            (false, Some(b'.')) => Period,
            _ => return None,
        };
        if delim != Period && !fancy && style != Example {
            return None;
        }
        let tail = &after[1..];
        if !(tail.is_empty() || tail.starts_with([' ', '\t'])) {
            return None;
        }
        if delim == Period {
            let gap = tail.len() - tail.trim_start_matches([' ', '\t']).len();
            // Initials and page references are not list markers.
            if style == UpperAlpha || style == UpperRoman {
                if n == 1 && gap < 2 && !tail.starts_with('\t') && !is_blank(tail) {
                    return None;
                }
            } else if rest.starts_with("p.") && gap == 1 && tail[1..].starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
        }
        let delim =
            if (style == DefaultStyle && delim == Period) || !fancy && style != Example { DefaultDelim } else { delim };
        let kind = MarkerKind::Ordered { start, style, delim, label };
        Some(Marker { kind, column, end: i + n + 1 })
    }

    /// Whether the line at `pos` ends the text before it inside of lists.
    pub fn item_starts(&self, pos: usize) -> bool {
        self.is_item_start(line_at(self.src, pos))
    }

    /// Whether `line` starts any kind of list item or definition, even those
    /// not enabled.
    fn is_item_start(&self, line: &str) -> bool {
        self.bullet_marker(line).is_some()
            || self.ordered_marker(line, None).is_some()
            || self.definition_marker(line).is_some()
            || self.any_marker(line, None, true, true).is_some_and(|m| {
                let (delim, style) = (ListNumberDelim::OneParen, ListNumberStyle::Decimal);
                !matches!(m.kind, MarkerKind::Ordered { style: s, delim: d, .. } if s == style && d == delim)
            })
    }

    pub fn bullet_list(&mut self) -> Option<Block> {
        self.bullet_marker(self.line())?;
        let mut items = Vec::new();
        while let Some(m) = self.bullet_marker(self.line()).filter(|_| !self.no_line()) {
            items.push(self.item(&m));
            if !self.at_next_item(|p, l| p.bullet_marker(l).is_some()) {
                break;
            }
        }
        compactify(&mut items);
        Some(Block::BulletList(items))
    }

    pub fn ordered_list(&mut self) -> Option<Block> {
        let first = self.ordered_marker(self.line(), None)?;
        let MarkerKind::Ordered { start, style, delim, .. } = first.kind.clone() else { return None };
        let first_label = match &first.kind {
            MarkerKind::Ordered { label: Some(l), .. } => self.st.found.examples.get(l).copied(),
            _ => None,
        };
        if self.ctx.in_list && start != 1 && !(style == ListNumberStyle::Example && start == 0) {
            // More likely a number at the end of a sentence.
            return None;
        }
        let start = match style {
            ListNumberStyle::Example if first_label.is_some() => first_label.unwrap_or(1),
            // Like other lists, example lists inside items start with 1.
            ListNumberStyle::Example if self.ctx.in_list && start == 0 && self.st.example_number > 0 => return None,
            ListNumberStyle::Example => {
                if start > 0 {
                    self.st.example_number = start - 1;
                }
                self.st.example_number + 1
            }
            _ if self.has(STARTNUM) => start,
            _ => 1,
        };
        let like = (style, delim);
        let continues = |p: &Self, line: &str| {
            // Capital letters with periods are initials unless two spaces follow.
            let initials = matches!(style, ListNumberStyle::UpperAlpha | ListNumberStyle::UpperRoman);
            p.ordered_marker(line, Some(like)).filter(|m| match &m.kind {
                MarkerKind::Ordered { style: s, delim: d, .. } => {
                    let generic = *s == ListNumberStyle::DefaultStyle && *d == ListNumberDelim::DefaultDelim;
                    let rest = &line[m.end..];
                    (*s == style && *d == delim)
                        || (generic
                            && style != ListNumberStyle::Example
                            && delim == ListNumberDelim::Period
                            && (!initials || rest.starts_with("  ") || is_blank(rest)))
                        || (style == ListNumberStyle::DefaultStyle
                            && delim == ListNumberDelim::DefaultDelim
                            && *s == ListNumberStyle::Decimal
                            && *d == ListNumberDelim::Period)
                }
                MarkerKind::Bullet => false,
            })
        };
        let mut items = Vec::new();
        while let Some(m) = continues(self, self.line()) {
            if let MarkerKind::Ordered { style: ListNumberStyle::Example, start, label, .. } = &m.kind {
                let defined = label.as_ref().is_some_and(|l| self.st.found.examples.contains_key(l));
                if !defined {
                    if *start > 0 {
                        self.st.example_number = start - 1;
                    }
                    self.st.example_number += 1;
                    if let Some(l) = label {
                        self.st.found.examples.insert(l.clone(), self.st.example_number);
                    }
                }
            }
            items.push(self.item(&m));
            if !self.at_next_item(|p, l| continues(p, l).is_some()) {
                break;
            }
        }
        compactify(&mut items);
        Some(Block::OrderedList(ListAttributes(start, style, delim), items))
    }

    /// Skips blank lines when another item follows them.
    fn at_next_item(&mut self, is_item: impl Fn(&Self, &str) -> bool) -> bool {
        let save = self.pos;
        self.skip_blank_lines();
        if !self.no_line() && is_item(self, self.line()) {
            return true;
        }
        self.pos = save;
        false
    }

    /// Parses the item with the given marker at the current line.
    fn item(&mut self, m: &Marker) -> Blocks {
        let at = self.line_number(self.pos);
        let tab = self.tab();
        let line = self.line();
        let rest = &line[m.end..];
        let marker_end = m.column + (m.end - indent(line, tab).1);
        let gap = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let gap_width = {
            let mut col = marker_end;
            for c in rest[..gap].bytes() {
                col += if c == b'\t' { tab - col % tab } else { 1 };
            }
            col - marker_end
        };
        let four = self.has(FOUR_SPACE_RULE);
        let blank_start = gap == rest.len();
        let (width, first): (usize, std::borrow::Cow<str>) = if blank_start {
            (marker_end + if gap_width > tab { 1 } else { gap_width }, "".into())
        } else if gap_width > tab {
            (marker_end + 1, " ".repeat(gap_width - 1).into())
        } else {
            (marker_end + gap_width, rest[gap..].into())
        };
        let example = matches!(m.kind, MarkerKind::Ordered { style: ListNumberStyle::Example, .. });
        let width = if four {
            tab
        } else if example {
            width.min(tab)
        } else {
            width
        };
        let mut text = first.into_owned();
        if gap_width > tab && !blank_start {
            text.push_str(&rest[gap..]);
        }
        text.push('\n');
        self.next_line();
        self.item_lines(&mut text, width);
        let ctx = Context { in_list: true, ..self.nested_ctx() };
        let mut blocks = self.sub_blocks(&text, ctx, at);
        if self.has(TASK_LISTS) {
            if let Some(Block::Plain(v) | Block::Para(v)) = blocks.first_mut() {
                check_box(v);
            }
        }
        blocks
    }

    /// Collects the remaining lines of an item whose content is indented by `width`.
    fn item_lines(&mut self, text: &mut String, width: usize) {
        let tab = self.tab();
        // Whether the previous line can be continued lazily.
        let mut lazy = true;
        // Code blocks only end the text up to the first blank line or block.
        let mut start = true;
        while !self.no_line() {
            let line = self.line();
            if is_blank(line) {
                let mut i = self.pos;
                let mut blanks = 0;
                while i < self.src.len() && blank_at(self.src, i) {
                    i += line_at(self.src, i).len() + 1;
                    blanks += 1;
                }
                if i >= self.src.len() || indent(line_at(self.src, i), tab).0 < width {
                    // The blank line after the item belongs to it.
                    text.push('\n');
                    return;
                }
                for _ in 0..blanks {
                    text.push('\n');
                    self.next_line();
                }
                lazy = false;
                start = false;
                continue;
            }
            let col = indent(line, tab).0;
            if col < width {
                if !lazy || self.item_starts(self.pos) || self.item_line_ends(self.pos, start) {
                    return;
                }
                text.push_str(line);
            } else {
                start = start && !self.is_item_start(line.trim_start()) && !self.item_line_ends(self.pos, true);
                text.push_str(&dedent(line, width, tab));
            }
            text.push('\n');
            lazy = true;
            self.next_line();
        }
    }

    /// Closing fences and tags of the containers around a list end its items,
    /// with `code` also code blocks.
    fn item_line_ends(&mut self, pos: usize, code: bool) -> bool {
        self.div_fence_interrupts(pos)
            || self.end_tag_line(pos)
            || (code
                && self.src[pos..].trim_start_matches([' ', '\t']).starts_with(['`', '~'])
                && self.code_block_at(pos))
    }

    // ------------------------------------------------------------ definition lists

    /// Width of the marker and spaces before a definition's text.
    pub fn definition_marker(&self, line: &str) -> Option<(usize, usize)> {
        let tab = self.tab();
        let (column, lead) = indent(line, tab);
        if column >= self.tab() || !line[lead..].starts_with([':', '~']) {
            return None;
        }
        let rest = &line[lead + 1..];
        if !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
            return None;
        }
        let mut col = column + 1;
        let mut n = 0;
        for c in rest.bytes() {
            match c {
                b' ' => col += 1,
                b'\t' => col += tab - col % tab,
                _ => break,
            }
            n += 1;
        }
        let gap = col - column - 1;
        let four = self.has(FOUR_SPACE_RULE);
        if n == rest.len() {
            let width = if four { tab } else { column + 1 + if gap > tab { 1 } else { gap } };
            return Some((width, line.len()));
        }
        let (width, skip) = if gap > tab { (column + 2, lead + 2) } else { (col, lead + 1 + n) };
        Some((if four { tab } else { width }, skip))
    }

    pub fn definition_list(&mut self) -> Option<Block> {
        if !self.has(DEFINITION_LISTS) {
            return None;
        }
        let mut items = Vec::new();
        if !self.definition_starts() {
            return None;
        }
        while let Some(item) = {
            let blanks = if items.is_empty() { 1 } else { usize::MAX };
            self.attempt(|p| p.definition_item(blanks))
        } {
            items.push(item);
            let save = self.pos;
            self.skip_blank_lines();
            if self.no_line() || self.definition_follows(usize::MAX).is_none() {
                self.pos = save;
                break;
            }
        }
        (!items.is_empty()).then_some(Block::DefinitionList(items))
    }

    /// Start of the definition after the term on the current line, and
    /// whether blank lines are between them, at most `blanks`.
    fn definition_follows(&self, blanks: usize) -> Option<(usize, bool)> {
        let line = self.line();
        if is_blank(line) {
            return None;
        }
        let mut i = self.pos + line.len() + 1;
        let mut n = 0;
        while n < blanks && i < self.src.len() && blank_at(self.src, i) {
            i += line_at(self.src, i).len() + 1;
            n += 1;
        }
        (i < self.src.len() && !self.open_line(i) && self.definition_marker(line_at(self.src, i)).is_some())
            .then_some((i, n > 0))
    }

    /// Whether a term with a definition starts here, rather than a paragraph
    /// before a table with a caption.
    pub fn definition_starts(&mut self) -> bool {
        match self.definition_follows(1) {
            Some((pos, true)) => {
                let save = self.save();
                self.pos = pos;
                let table = self.table_with_caption();
                self.restore(save);
                !table
            }
            Some(_) => true,
            None => false,
        }
    }

    fn definition_item(&mut self, blanks: usize) -> Option<(Vec<Inline>, Vec<Blocks>)> {
        let (first, blank) = self.definition_follows(blanks)?;
        let term = self.line();
        let mut term = self.sub_inlines(term);
        trim_inlines(&mut term);
        self.pos = first;
        let mut defs = Vec::new();
        while let Some((width, n)) = self.definition_marker(self.line()) {
            let at = self.line_number(self.pos);
            let mut text = self.definition_text(width, n);
            if blank && self.no_line() {
                text.push('\n');
            }
            let ctx = Context { in_list: true, ..self.nested_ctx() };
            let mut blocks = self.sub_blocks(&text, ctx, at);
            if !blank {
                for b in &mut blocks {
                    if let Block::Para(v) = b {
                        *b = Block::Plain(std::mem::take(v));
                    }
                }
            }
            defs.push(blocks);
            let save = self.pos;
            self.skip_blank_lines();
            if self.no_line() || self.definition_marker(self.line()).is_none() {
                self.pos = save;
                break;
            }
        }
        Some((term, defs))
    }

    /// Text of one definition: lazy lines, then blocks indented by `width`.
    fn definition_text(&mut self, width: usize, skip: usize) -> String {
        let tab = self.tab();
        let mut text = self.line()[skip.min(self.line().len())..].to_string();
        text.push('\n');
        self.next_line();
        let mut lazy = true;
        let mut start = true;
        while !self.no_line() {
            let line = self.line();
            if is_blank(line) {
                let mut i = self.pos;
                let mut blanks = 0;
                while i < self.src.len() && blank_at(self.src, i) {
                    i += line_at(self.src, i).len() + 1;
                    blanks += 1;
                }
                if i >= self.src.len() || indent(line_at(self.src, i), tab).0 < width {
                    text.push('\n');
                    break;
                }
                for _ in 0..blanks {
                    text.push('\n');
                    self.next_line();
                }
                lazy = false;
                start = false;
                continue;
            }
            let col = indent(line, tab).0;
            if col < width && (!lazy || self.item_starts(self.pos) || self.item_line_ends(self.pos, start)) {
                break;
            }
            if col >= width {
                start = start && !self.is_item_start(line.trim_start()) && !self.item_line_ends(self.pos, true);
            }
            text.push_str(if col < width { line.into() } else { dedent(line, width, tab) }.as_ref());
            text.push('\n');
            lazy = true;
            self.next_line();
        }
        text
    }

    // ------------------------------------------------------------ line blocks

    pub fn line_block(&mut self) -> Option<Block> {
        let mut lines: Vec<Vec<Inline>> = Vec::new();
        while !self.no_line() {
            let line = self.line();
            let Some(rest) = line.strip_prefix('|') else { break };
            if !(rest.is_empty() || rest.starts_with(' ')) {
                break;
            }
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            let spaces = rest.len() - rest.trim_start_matches(' ').len();
            let mut text = rest[spaces..].to_string();
            self.next_line();
            while !text.is_empty() && !self.no_line() && self.byte(0) == b' ' {
                text.push_str(self.line().trim_end());
                self.next_line();
            }
            let mut v = Vec::new();
            if spaces > 0 && !text.is_empty() {
                v.push(Inline::Str("\u{a0}".repeat(spaces)));
            }
            let mut inner = self.sub_inlines(&text);
            trim_inlines(&mut inner);
            for i in inner {
                push_inline(&mut v, i);
            }
            lines.push(v);
        }
        (!lines.is_empty()).then_some(Block::LineBlock(lines))
    }
}

/// Parses a number, wrapping like a 64-bit integer.
fn number(s: &str) -> Option<i64> {
    if s.is_empty() {
        return None;
    }
    Some(s.bytes().fold(0i64, |n, d| n.wrapping_mul(10).wrapping_add(i64::from(d - b'0'))))
}

/// Letters or roman numerals at the start of a marker: value, style, length.
fn letters(s: &str, like: Option<ListNumberStyle>) -> Option<(i64, ListNumberStyle, usize)> {
    use ListNumberStyle::*;
    let c = *s.as_bytes().first()?;
    let upper = c.is_ascii_uppercase();
    if !c.is_ascii_alphabetic() {
        return None;
    }
    let n = s.bytes().take_while(|b| b.is_ascii_alphabetic() && b.is_ascii_uppercase() == upper).count();
    let (alpha, roman) = if upper { (UpperAlpha, UpperRoman) } else { (LowerAlpha, LowerRoman) };
    let alpha_value = i64::from(c.to_ascii_lowercase() - b'a') + 1;
    let prefers_roman = like == Some(roman) || (like != Some(alpha) && c.eq_ignore_ascii_case(&b'i')) || n > 1;
    if prefers_roman {
        if let Some(v) = roman_value(&s[..n].to_ascii_lowercase()) {
            return Some((v, roman, n));
        }
    }
    (n == 1).then_some((alpha_value, alpha, 1))
}

/// Value of a lowercase roman numeral whose parts are in order.
fn roman_value(s: &str) -> Option<i64> {
    let mut rest = s;
    let mut total = 0;
    for (digit, value, repeats) in [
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
            total += value;
            rest = r;
            if !repeats {
                break;
            }
        }
    }
    (rest.is_empty() && total > 0).then_some(total)
}

/// Replaces the text `[ ]` or `[x]` at the start of a task list item.
fn check_box(v: &mut Vec<Inline>) {
    let is = |i: usize, t: &str| matches!(v.get(i), Some(Inline::Str(s)) if s == t);
    let (mark, n) = match v.first() {
        Some(Inline::Str(s)) if s == "[x]" || s == "[X]" => ("\u{2612}", 1),
        Some(Inline::Str(s)) if s == "[" && matches!(v.get(1), Some(Inline::Space)) && is(2, "]") => ("\u{2610}", 3),
        _ => return,
    };
    if matches!(v.get(n), None | Some(Inline::Space)) {
        v.splice(..n, [Inline::Str(mark.into())]);
    }
}

/// Makes a list tight when the only paragraph is the last block, loose when
/// there are others.
fn compactify(items: &mut [Blocks]) {
    let paras = items.iter().flatten().filter(|b| matches!(b, Block::Para(_))).count();
    if paras == 0 {
        return;
    }
    if paras == 1 {
        if let Some(b @ Block::Para(_)) = items.last_mut().and_then(|i| i.last_mut()) {
            let Block::Para(v) = b else { return };
            *b = Block::Plain(std::mem::take(v));
            return;
        }
    }
    for b in items.iter_mut().flatten() {
        if let Block::Plain(v) = b {
            *b = Block::Para(std::mem::take(v));
        }
    }
}
