//! The backtracking parser: position, snapshots and helpers used by the block
//! and inline grammars.

use crate::state::State;
use panoxide_core::ast::Inline;
use panoxide_core::builder::push_inline;
use panoxide_core::ext::Extension;
use std::collections::{HashMap, HashSet};

/// Parses one piece of source text. List items, block quotes and the like
/// extract their text and hand it to a nested parser sharing the [`State`].
pub struct Parser<'s, 'p, 'o> {
    pub src: &'s str,
    pub pos: usize,
    pub st: &'p mut State<'o>,
    pub ctx: Context,
    /// Line of the document at which `src` starts, from 1.
    pub base_line: usize,
    /// A position and its line number, from which others are counted.
    line_mark: (usize, usize),
    /// Position right after the last word, where `_`, `'` and `"` cannot open.
    pub word_end: usize,
    /// Position after white space, where closing delimiters are not recognized.
    pub space_end: usize,
    /// Results of [`Parser::bracket_end`] by position of the opening bracket.
    pub brackets: HashMap<usize, Option<usize>>,
    /// Remembered failed searches for a closing delimiter: the delimiter and
    /// the range of start positions known to have none.
    pub no_closer: HashMap<&'static str, (usize, usize)>,
    last_ends: std::cell::RefCell<HashMap<String, usize>>,
    /// By name of HTML elements, where a search for the end tag failed.
    pub unclosed_tags: HashMap<String, usize>,
    /// Character, length and position of a code fence without a closing one.
    pub unclosed_fence: Option<(u8, usize, usize)>,
    /// By length of backtick runs, where a search for the closing one failed.
    pub no_code_end: HashMap<usize, std::ops::Range<usize>>,
    /// Positions of delimiters that turned out to have no partner.
    pub unclosed: HashSet<usize>,
    /// Range of the MultiMarkdown label of the heading being parsed.
    pub heading_label: std::cell::Cell<Option<(usize, usize)>>,
}

/// An HTML element whose content is being parsed.
#[derive(Debug, Clone)]
pub struct OpenElement {
    pub name: String,
    /// Indentation of the content.
    pub width: usize,
    /// Where the block of the start tag is.
    pub block: usize,
}

/// Where the parser is; decides what ends a paragraph.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub in_list: bool,
    /// Depth of open fenced divs.
    pub fence: bool,
    /// Names of open HTML elements; their end tags close a block.
    pub html: Vec<OpenElement>,
    /// The innermost open HTML element around the text.
    pub outer_tag: Option<String>,
    /// The text is inside a fenced div.
    pub outer_fence: bool,
    /// The last line has no newline. Lists, tables and other constructs made of
    /// lines do not include it.
    pub open_end: bool,
    /// The text is not split into lines of a document (link text and the like).
    pub inline_only: bool,
    /// Newlines cannot be crossed (ATX headings).
    pub single_line: bool,
    /// Inside link text, where links are not recognized.
    pub in_link: bool,
    pub in_double: bool,
    pub in_single: bool,
}

pub const NOWHERE: usize = usize::MAX;

#[derive(Clone, Copy)]
pub struct Snapshot {
    pos: usize,
    word_end: usize,
    note_number: i64,
}

impl<'s, 'p, 'o> Parser<'s, 'p, 'o> {
    pub fn new(src: &'s str, st: &'p mut State<'o>, ctx: Context) -> Self {
        Parser {
            src,
            pos: 0,
            st,
            ctx,
            base_line: 1,
            line_mark: (0, 0),
            word_end: NOWHERE,
            space_end: NOWHERE,
            brackets: HashMap::new(),
            no_closer: HashMap::new(),
            last_ends: Default::default(),
            unclosed_fence: None,
            unclosed_tags: HashMap::new(),
            no_code_end: HashMap::new(),
            unclosed: HashSet::new(),
            heading_label: Default::default(),
        }
    }

    pub fn has(&self, e: Extension) -> bool {
        self.st.has(e)
    }

    /// Number of the document's line that contains the offset `pos`.
    pub fn line_number(&mut self, pos: usize) -> usize {
        let (mark, line) = self.line_mark;
        let count = |r: std::ops::Range<usize>| self.src.as_bytes()[r].iter().filter(|b| **b == b'\n').count();
        let line = if pos >= mark { line + count(mark..pos) } else { line - count(pos..mark) };
        self.line_mark = (pos, line);
        self.base_line + line
    }

    /// Human-readable position of an offset in the document. Text of nested
    /// blocks has no columns of its own.
    pub fn position(&mut self, pos: usize) -> String {
        let line = self.line_number(pos);
        let start = self.src[..pos].rfind('\n').map_or(0, |n| n + 1);
        let column = self.src[start..pos].chars().count() + 1;
        let (name, line) = self.st.source_of(line);
        let name = name.unwrap_or_default();
        format!("{name}{}line {line} column {column}", if name.is_empty() { "" } else { " " })
    }

    pub fn rest(&self) -> &'s str {
        &self.src[self.pos..]
    }

    pub fn at_end(&self) -> bool {
        self.pos >= self.src.len()
    }

    /// The tab stop, which is also the indentation of code.
    pub fn tab(&self) -> usize {
        self.st.opts.tab_stop.max(1)
    }

    /// Whether the line at `pos` lacks its newline, see [`Context::open_end`].
    pub fn open_line(&self, pos: usize) -> bool {
        self.ctx.open_end && pos + line_at(self.src, pos.min(self.src.len())).len() >= self.src.len()
    }

    /// Whether no complete line follows.
    pub fn no_line(&self) -> bool {
        self.at_end() || self.open_line(self.pos)
    }

    /// Byte at offset `k` from the current position, 0 at the end.
    pub fn byte(&self, k: usize) -> u8 {
        self.src.as_bytes().get(self.pos + k).copied().unwrap_or(0)
    }

    pub fn looking_at(&self, s: &str) -> bool {
        self.src.as_bytes()[self.pos..].starts_with(s.as_bytes())
    }

    /// Length of the run of `b` at the current position.
    pub fn run(&self, b: u8) -> usize {
        self.src.as_bytes()[self.pos..].iter().take_while(|c| **c == b).count()
    }

    pub fn save(&self) -> Snapshot {
        Snapshot { pos: self.pos, word_end: self.word_end, note_number: self.st.note_number }
    }

    pub fn restore(&mut self, s: Snapshot) {
        self.pos = s.pos;
        self.word_end = s.word_end;
        self.st.note_number = s.note_number;
    }

    /// Runs `f`, undoing its effect on the position when it fails.
    pub fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let s = self.save();
        let r = f(self);
        if r.is_none() {
            self.restore(s);
        }
        r
    }

    pub fn skip_spaces(&mut self) -> usize {
        let n = self.src.as_bytes()[self.pos..].iter().take_while(|c| matches!(c, b' ' | b'\t')).count();
        self.pos += n;
        n
    }

    /// Where the last occurrence of an end marker starts, 0 if there is none.
    pub fn last_end(&self, marker: &str) -> usize {
        let mut ends = self.last_ends.borrow_mut();
        if let Some(n) = ends.get(marker) {
            return *n;
        }
        let n = self.src.rfind(marker).unwrap_or(0);
        ends.insert(marker.to_string(), n);
        n
    }

    /// The current line without its newline.
    pub fn line(&self) -> &'s str {
        line_at(self.src, self.pos)
    }

    /// Moves to the start of the next line.
    pub fn next_line(&mut self) {
        self.pos = (self.pos + self.line().len() + 1).min(self.src.len());
    }

    pub fn skip_blank_lines(&mut self) -> usize {
        let mut n = 0;
        while !self.at_end() && is_blank(self.line()) {
            self.next_line();
            n += 1;
        }
        n
    }
}

/// The line starting at `pos`, without its newline.
pub fn line_at(src: &str, pos: usize) -> &str {
    let rest = &src[pos..];
    match rest.find('\n') {
        Some(n) => &rest[..n],
        None => rest,
    }
}

pub fn memchr(b: u8, s: &[u8]) -> Option<usize> {
    s.iter().position(|c| *c == b)
}

/// Whether the line starting at `pos` is blank.
pub fn blank_at(src: &str, pos: usize) -> bool {
    !src.as_bytes()[pos.min(src.len())..].iter().take_while(|c| **c != b'\n').any(|c| !matches!(c, b' ' | b'\t'))
}

pub fn is_blank(l: &str) -> bool {
    l.bytes().all(|c| c == b' ' || c == b'\t')
}

/// Width of the leading whitespace of a line and its length in bytes.
pub fn indent(l: &str, tab_stop: usize) -> (usize, usize) {
    let mut col = 0;
    for (i, b) in l.bytes().enumerate() {
        match b {
            b' ' => col += 1,
            b'\t' => col += tab_stop - col % tab_stop,
            _ => return (col, i),
        }
    }
    (col, l.len())
}

/// Removes leading whitespace up to `width` columns. A tab that is only partly
/// covered leaves the remaining columns as spaces.
pub fn dedent(l: &str, width: usize, tab_stop: usize) -> std::borrow::Cow<'_, str> {
    let mut col = 0;
    for (i, b) in l.bytes().enumerate() {
        if col >= width {
            return if col == width { l[i..].into() } else { format!("{}{}", " ".repeat(col - width), &l[i..]).into() };
        }
        match b {
            b' ' => col += 1,
            b'\t' => col += tab_stop - col % tab_stop,
            _ => return l[i..].into(),
        }
    }
    " ".repeat(col.saturating_sub(width)).into()
}

/// Appends literal text to an inline list.
pub fn push_str(out: &mut Vec<Inline>, s: &str) {
    if let Some(Inline::Str(a)) = out.last_mut() {
        a.push_str(s);
    } else if !s.is_empty() {
        push_inline(out, Inline::Str(s.to_string()));
    }
}
