//! Text divided into lines, with access to the text around a line.

use std::cell::RefCell;
use std::collections::HashSet;

/// Replaces tabs with spaces up to the next tab stop.
pub(super) fn expand_tabs(text: &str, tab_stop: usize) -> std::borrow::Cow<'_, str> {
    if tab_stop == 0 || !text.contains('\t') {
        return text.into();
    }
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut col = 0;
    for c in text.chars() {
        match c {
            '\t' => {
                let n = tab_stop - col % tab_stop;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            '\n' => {
                out.push(c);
                col = 0;
            }
            _ => {
                out.push(c);
                col += 1;
            }
        }
    }
    out.into()
}

/// Lines of one container (the document, a list item, a footnote, ...).
pub(super) struct Source<'t> {
    pub text: &'t str,
    pub lines: Vec<&'t str>,
    /// A last line of an included file without a line break. It can only be
    /// text, as every other element needs the end of its line.
    pub open_line: Option<usize>,
    /// End markers that are missing before a certain line.
    missing: RefCell<HashSet<(usize, String)>>,
}

impl<'t> Source<'t> {
    pub fn new(text: &'t str) -> Self {
        Source {
            text,
            lines: text.lines().collect(),
            open_line: None,
            missing: RefCell::default(),
        }
    }

    pub fn included(text: &'t str) -> Self {
        let mut src = Self::new(text);
        src.open_line = src
            .lines
            .len()
            .checked_sub(1)
            .filter(|_| !text.ends_with('\n'));
        src
    }

    /// Byte offset of the start of line `i`.
    pub fn offset(&self, i: usize) -> usize {
        match self.lines.get(i) {
            Some(l) => l.as_ptr() as usize - self.text.as_ptr() as usize,
            None => self.text.len(),
        }
    }

    /// Index of the line that contains byte `at`, not before line `from`.
    pub fn line_at(&self, at: usize, from: usize) -> usize {
        let mut i = from;
        while i + 1 < self.lines.len() && self.offset(i + 1) <= at {
            i += 1;
        }
        i
    }

    /// The text of lines `from..to` including line breaks.
    pub fn slice(&self, from: usize, to: usize) -> &'t str {
        &self.text[self.offset(from)..self.offset(to)]
    }

    /// Finds the end marker called `name` in the lines `i..end`.
    pub fn find_end<T>(
        &self,
        i: usize,
        end: usize,
        name: String,
        mut is_end: impl FnMut(&'t str) -> Option<T>,
    ) -> Option<(usize, T)> {
        let key = (end, name);
        if self.missing.borrow().contains(&key) {
            return None;
        }
        let found = (i..end).find_map(|l| Some((l, is_end(self.lines[l])?)));
        if found.is_none() {
            self.missing.borrow_mut().insert(key);
        }
        found
    }

    pub fn is_blank(&self, i: usize) -> bool {
        self.lines.get(i).is_some_and(|l| is_blank(l))
    }

    /// Index of the first line in `i..end` that is not blank.
    pub fn skip_blank(&self, mut i: usize, end: usize) -> usize {
        while i < end && self.is_blank(i) {
            i += 1;
        }
        i
    }
}

/// Drops blanks at both ends, but not other kinds of spaces.
pub(super) fn trim(s: &str) -> &str {
    s.trim_matches([' ', '\t'])
}

pub(super) fn is_blank(line: &str) -> bool {
    line.bytes().all(|b| matches!(b, b' ' | b'\t'))
}

/// Length of the leading whitespace.
pub(super) fn indent(line: &str) -> usize {
    line.bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count()
}

/// Strips an ASCII prefix without regard to case.
pub(super) fn strip_prefix_ci<'t>(s: &'t str, prefix: &str) -> Option<&'t str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}
