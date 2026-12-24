//! Pretty printer reproducing the layout of pandoc's `native` output.
//!
//! The layout follows the Hughes/Peyton Jones pretty-printing algorithm as
//! observed in pandoc's output: a group (`sep`) is laid out horizontally when
//! its flattened text, together with the text that follows it on the same
//! line, fits both the remaining line width and the ribbon width
//! (`round(columns / 1.2)` characters counted from the line's indentation);
//! otherwise its items are stacked vertically.

/// A layout document, with its flattened width computed once.
#[derive(Debug)]
pub struct Doc {
    width: usize,
    empty: bool,
    node: Node,
}

#[derive(Debug)]
enum Node {
    Text(String),
    /// Horizontal composition; lines after the first of each part are
    /// indented to the column where that part starts.
    Cat(Vec<Doc>),
    /// Indentation applied when the document starts on a new line.
    Nest(usize, Box<Doc>),
    /// Items joined by single spaces if they fit, otherwise one per line.
    Sep(Vec<Doc>),
}

pub fn text(s: impl Into<String>) -> Doc {
    let s = s.into();
    Doc { width: s.chars().count(), empty: s.is_empty(), node: Node::Text(s) }
}

fn cat(ds: Vec<Doc>) -> Doc {
    Doc { width: ds.iter().map(|d| d.width).sum(), empty: ds.iter().all(|d| d.empty), node: Node::Cat(ds) }
}

pub fn sep(ds: Vec<Doc>) -> Doc {
    Doc {
        width: ds.iter().map(|d| d.width).sum::<usize>() + ds.len().saturating_sub(1),
        empty: ds.iter().all(|d| d.empty),
        node: Node::Sep(ds),
    }
}

/// `a <+> b`
pub fn beside_space(a: Doc, b: Doc) -> Doc {
    cat(vec![a, text(" "), b])
}

/// `hang d1 n d2 = sep [d1, nest n d2]`
pub fn hang(d1: Doc, n: usize, d2: Doc) -> Doc {
    let nested = Doc { width: d2.width, empty: d2.empty, node: Node::Nest(n, Box::new(d2)) };
    sep(vec![d1, nested])
}

pub fn parens(d: Doc) -> Doc {
    cat(vec![text("("), d, text(")")])
}

/// pretty-show's `block`: `[ a , b ]` or one item per line.
pub fn block(open: char, close: char, items: Vec<Doc>) -> Doc {
    if items.is_empty() {
        return text(format!("{open}{close}"));
    }
    let mut v = Vec::with_capacity(items.len() + 1);
    for (i, d) in items.into_iter().enumerate() {
        let prefix = if i == 0 { open } else { ',' };
        v.push(beside_space(text(prefix.to_string()), d));
    }
    v.push(text(close.to_string()));
    sep(v)
}

struct Renderer {
    out: String,
    col: usize,
    /// Number of lines finished and indentation of the current one.
    lines: usize,
    indent: usize,
    width: usize,
    ribbon: usize,
}

impl Renderer {
    fn push(&mut self, s: &str, width: usize) {
        self.out.push_str(s);
        self.col += width;
    }

    fn newline(&mut self, indent: usize) {
        // Trailing spaces never occur in this layout, but be safe.
        while self.out.ends_with(' ') {
            self.out.pop();
        }
        self.out.push('\n');
        self.out.extend(std::iter::repeat_n(' ', indent));
        self.col = indent;
        self.indent = indent;
        self.lines += 1;
    }

    fn flat(&mut self, d: &Doc) {
        match &d.node {
            Node::Text(s) => self.push(s, d.width),
            Node::Cat(ds) => ds.iter().for_each(|d| self.flat(d)),
            Node::Nest(_, d) => self.flat(d),
            Node::Sep(ds) => {
                for (i, d) in ds.iter().filter(|d| !d.empty).enumerate() {
                    if i > 0 {
                        self.push(" ", 1);
                    }
                    self.flat(d);
                }
            }
        }
    }

    fn fits(&self, line_base: usize, need: usize) -> bool {
        let avail =
            self.width.saturating_sub(line_base).min(self.ribbon) as isize - (self.col as isize - line_base as isize);
        need as isize <= avail
    }

    /// Lays out `d` starting at the current column. `line_base` is the
    /// indentation of the current line; `trailing` is the width of the text
    /// that follows `d` on its last line.
    fn render(&mut self, d: &Doc, line_base: usize, trailing: usize) {
        match &d.node {
            Node::Text(s) => self.push(s, d.width),
            Node::Nest(_, d) => self.render(d, line_base, trailing),
            Node::Cat(ds) => {
                let mut lb = line_base;
                for (i, part) in ds.iter().enumerate() {
                    let rest = &ds[i + 1..];
                    let texts = rest.iter().take_while(|r| matches!(r.node, Node::Text(_)));
                    let (count, width) = texts.fold((0, 0), |(n, w), r| (n + 1, w + r.width));
                    let follows = if count == rest.len() { width + trailing } else { width };
                    let line = self.lines;
                    self.render(part, lb, follows);
                    if self.lines != line {
                        // A part spanning lines changes the base of the current line.
                        lb = self.indent;
                    }
                }
            }
            Node::Sep(ds) => {
                if self.fits(line_base, d.width + trailing) {
                    self.flat(d);
                    return;
                }
                let start = self.col;
                let mut items = ds.iter().filter(|d| !d.empty).peekable();
                let mut first = true;
                while let Some(item) = items.next() {
                    let t = if items.peek().is_none() { trailing } else { 0 };
                    if first {
                        self.render(item, line_base, t);
                        first = false;
                    } else {
                        let (indent, inner) = match &item.node {
                            Node::Nest(k, inner) => (start + k, &**inner),
                            _ => (start, item),
                        };
                        self.newline(indent);
                        self.render(inner, indent, t);
                    }
                }
            }
        }
    }
}

/// Renders a document for a given number of columns. `trailing` is the width
/// reserved after its last line.
pub fn render(d: &Doc, columns: usize, trailing: usize) -> String {
    // Single precision, like the `ribbonsPerLine` of Haskell's pretty package.
    let ribbon = (columns as f32 / 1.2).round_ties_even() as usize;
    let mut r = Renderer { out: String::new(), col: 0, lines: 0, indent: 0, width: columns, ribbon };
    r.render(d, 0, trailing);
    r.out
}
