//! Short constructors on top of [`panoxide_core::builder`].

use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, table, text, trim_inlines};

/// A sequence of inlines. Appending merges adjacent strings, collapses spaces
/// and joins neighbouring elements of the same emphasis kind.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Inlines(pub Vec<Inline>);

impl Inlines {
    pub fn new() -> Self {
        Inlines(Vec::new())
    }

    pub fn str(s: impl Into<String>) -> Self {
        Inlines(vec![Inline::Str(s.into())])
    }

    /// Splits `s` at whitespace into words and breaks.
    pub fn text(s: &str) -> Self {
        Inlines(text(s))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn push_str(&mut self, s: &str) {
        if let Some(Inline::Str(t)) = self.0.last_mut() {
            t.push_str(s);
        } else {
            self.0.push(Inline::Str(s.to_string()));
        }
    }

    pub fn push_text(&mut self, s: &str) {
        append_inlines(&mut self.0, text(s));
    }

    pub fn push(&mut self, x: Inline) {
        push_inline(&mut self.0, x);
    }

    pub fn append(&mut self, other: impl Into<Vec<Inline>>) {
        append_inlines(&mut self.0, other.into());
    }

    /// Drops leading and trailing spaces and soft breaks.
    pub fn trimmed(mut self) -> Self {
        trim_inlines(&mut self.0);
        self
    }
}

impl From<Inlines> for Vec<Inline> {
    fn from(v: Inlines) -> Self {
        v.0
    }
}

impl From<Inline> for Inlines {
    fn from(v: Inline) -> Self {
        Inlines(vec![v])
    }
}

impl FromIterator<Inline> for Inlines {
    fn from_iter<T: IntoIterator<Item = Inline>>(iter: T) -> Self {
        let mut out = Inlines::new();
        iter.into_iter().for_each(|i| out.push(i));
        out
    }
}

impl FromIterator<Inlines> for Inlines {
    fn from_iter<T: IntoIterator<Item = Inlines>>(iter: T) -> Self {
        let mut out = Inlines::new();
        iter.into_iter().for_each(|i| out.append(i));
        out
    }
}

pub fn attr(id: &str, classes: &[&str], kvs: &[(&str, &str)]) -> Attr {
    Attr(
        id.to_string(),
        classes.iter().map(|c| c.to_string()).collect(),
        kvs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    )
}

pub fn code(s: impl Into<String>) -> Inline {
    Inline::Code(Attr::empty(), s.into())
}

pub fn link(label: impl Into<Vec<Inline>>, url: impl Into<String>, title: impl Into<String>) -> Inline {
    Inline::Link(Attr::empty(), label.into(), Target(url.into(), title.into()))
}

pub fn image(alt: impl Into<Vec<Inline>>, url: impl Into<String>, title: impl Into<String>) -> Inline {
    Inline::Image(Attr::empty(), alt.into(), Target(url.into(), title.into()))
}

/// A `Plain` block, or nothing when there is no content.
pub fn plain(v: impl Into<Vec<Inline>>) -> Vec<Block> {
    let v = v.into();
    if v.is_empty() {
        Vec::new()
    } else {
        vec![Block::Plain(v)]
    }
}

pub fn cell(align: Alignment, rowspan: i64, colspan: i64, blocks: Vec<Block>) -> Cell {
    Cell(Attr::empty(), align, rowspan, colspan, blocks)
}

pub fn row(cells: Vec<Cell>) -> Row {
    Row(Attr::empty(), cells)
}

pub fn default_specs(n: usize) -> Vec<ColSpec> {
    vec![ColSpec(Alignment::AlignDefault, ColWidth::ColWidthDefault); n]
}

/// A table with one body and default column widths, without a caption.
pub fn simple_table(specs: Vec<ColSpec>, head: Vec<Row>, body: Vec<Row>) -> Block {
    table(
        Attr::empty(),
        Caption::default(),
        specs,
        TableHead(Attr::empty(), head),
        vec![TableBody(Attr::empty(), 0, Vec::new(), body)],
        TableFoot(Attr::empty(), Vec::new()),
    )
}
