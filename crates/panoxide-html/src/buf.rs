//! Output buffer that remembers where lines may be broken.

use panoxide_layout::{flush, real_length, space, Doc};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mark {
    /// The space at this position may become a line break.
    Break,
    /// Following text ignores the indentation of an enclosing template.
    Flush,
    EndFlush,
    /// Text on both sides is measured separately.
    Seam,
}

/// Text with marks. Equivalent to a [`Doc`], but cheap to build and to fill.
#[derive(Debug, Clone, Default)]
pub struct Buf {
    text: String,
    marks: Vec<(usize, Mark)>,
}

/// A position to go back to with [`Buf::truncate`].
#[derive(Clone, Copy, PartialEq)]
pub struct Pos(usize, usize);

impl Buf {
    /// Text whose spaces are all fixed.
    pub fn push(&mut self, s: &str) {
        self.text.push_str(s);
    }

    /// A space where the line may be broken.
    pub fn brk(&mut self) {
        self.marks.push((self.text.len(), Mark::Break));
        self.text.push(' ');
    }

    /// Separates the widths of the text before and after.
    pub fn seam(&mut self) {
        self.marks.push((self.text.len(), Mark::Seam));
    }

    pub fn begin_flush(&mut self) {
        self.marks.push((self.text.len(), Mark::Flush));
    }

    pub fn end_flush(&mut self) {
        self.marks.push((self.text.len(), Mark::EndFlush));
    }

    pub fn append(&mut self, other: &Buf) {
        let base = self.text.len();
        self.text.push_str(&other.text);
        self.marks.extend(other.marks.iter().map(|&(p, m)| (base + p, m)));
    }

    pub fn split_at(&self, at: usize) -> (Buf, Buf) {
        let (a, b) = self.text.split_at(at);
        let n = self.marks.partition_point(|m| m.0 < at);
        let rest = self.marks[n..].iter().map(|&(p, m)| (p - at, m)).collect();
        (Buf { text: a.into(), marks: self.marks[..n].to_vec() }, Buf { text: b.into(), marks: rest })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn into_text(self) -> String {
        self.text
    }

    pub fn pos(&self) -> Pos {
        Pos(self.text.len(), self.marks.len())
    }

    pub fn truncate(&mut self, p: Pos) {
        self.text.truncate(p.0);
        self.marks.truncate(p.1);
    }

    /// Same text as `self.to_doc().render(Some(width))`.
    pub fn render(&self, width: usize) -> String {
        let mut out = self.fill(width);
        // The last newline only ends the line.
        if out.ends_with("\n\n") {
            out.pop();
        }
        out
    }

    fn fill(&self, width: usize) -> String {
        let text = &self.text;
        let mut out = String::with_capacity(text.len() + 1);
        let mut column = 0;
        let mut start = 0;
        // Whether the last item was a newline, which absorbs breaks after it.
        let mut after_newline = false;
        let mut marks = self.marks.iter().peekable();
        // The end of the text without marks, and whether it is a break.
        let limit = |marks: &mut std::iter::Peekable<std::slice::Iter<(usize, Mark)>>| {
            marks.peek().map_or((text.len(), None), |m| (m.0, Some(m.1)))
        };
        loop {
            let (end, mark) = limit(&mut marks);
            while let Some(i) = text[start..end].find('\n') {
                out.push_str(&text[start..=start + i]);
                start += i + 1;
                column = 0;
                after_newline = true;
            }
            if end > start {
                let word = &text[start..end];
                out.push_str(word);
                column += real_length(word);
                after_newline = false;
                start = end;
            }
            let Some(mark) = mark else { return out };
            marks.next();
            if mark != Mark::Break {
                continue;
            }
            start += 1;
            while marks.next_if(|m| m.0 == start && m.1 == Mark::Break).is_some() {
                start += 1;
            }
            if after_newline && single_newline(&text[start..]) {
                start += 1;
                continue;
            }
            // A break next to a newline or at the end has no effect.
            if after_newline || start == text.len() || text.as_bytes()[start] == b'\n' {
                continue;
            }
            // Width of the text up to the next place where the line may end.
            // Flush parts do not count, as in `Doc`.
            let mut ahead = 0;
            let mut from = start;
            for (pos, kind) in marks.clone().copied().chain([(text.len(), Mark::Break)]) {
                if kind != Mark::EndFlush {
                    let part = &text[from..pos];
                    let newline = part.find('\n');
                    ahead += real_length(&part[..newline.unwrap_or(part.len())]);
                    if newline.is_some() || kind == Mark::Break {
                        break;
                    }
                }
                from = pos;
            }
            if column + 1 + ahead > width {
                out.push('\n');
                column = 0;
            } else if column > 0 {
                out.push(' ');
                column += 1;
            }
        }
    }

    pub fn to_doc(&self) -> Doc {
        self.doc(&mut 0, 0).0
    }

    /// The document from `start` to the next unmatched `EndFlush`, and where it ends.
    fn doc(&self, mark: &mut usize, mut start: usize) -> (Doc, usize) {
        let mut parts = Vec::new();
        let words = |parts: &mut Vec<Doc>, s: &str| {
            for (i, line) in s.split('\n').enumerate() {
                if i > 0 {
                    parts.push(Doc::NewLine);
                }
                if !line.is_empty() {
                    parts.push(Doc::Text(real_length(line), line.to_string()));
                }
            }
        };
        while let Some(&(pos, kind)) = self.marks.get(*mark) {
            words(&mut parts, &self.text[start..pos]);
            start = pos;
            *mark += 1;
            match kind {
                Mark::Break => {
                    start += 1;
                    if matches!(parts.last(), Some(Doc::NewLine)) && single_newline(&self.text[start..]) {
                        start += 1;
                    } else {
                        parts.push(space());
                    }
                }
                Mark::Seam => {}
                Mark::Flush => {
                    let (d, end) = self.doc(mark, start);
                    parts.push(flush(d));
                    start = end;
                }
                Mark::EndFlush => return (concat(parts), start),
            }
        }
        words(&mut parts, &self.text[start..]);
        (concat(parts), self.text.len())
    }
}

/// A line end that is not part of an empty line. After another line end and a
/// blank it has no effect.
fn single_newline(s: &str) -> bool {
    s.starts_with('\n') && !s[1..].starts_with('\n')
}

fn concat(mut parts: Vec<Doc>) -> Doc {
    parts.retain(|d| !d.is_empty());
    match parts.len() {
        0 => Doc::Empty,
        1 => parts.pop().unwrap(),
        _ => Doc::Concat(parts),
    }
}
