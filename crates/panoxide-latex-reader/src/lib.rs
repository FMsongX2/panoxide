//! Reader: latex.
//!
//! The input is turned into tokens ([`token`]), macros are expanded while
//! tokens are fetched ([`parser`], [`macros`], [`xparse`]), and a recursive
//! descent parser builds the document ([`block`], [`inline`] and the modules
//! for tables, math, citations and so on).

mod block;
mod case;
mod cite;
mod expr;
mod files;
mod inline;
mod lang;
mod macros;
mod math;
mod misc;
mod parser;
mod raw;
mod siunitx;
mod symbols;
mod table;
mod theorem;
mod token;
mod verbatim;
mod xparse;

pub use raw::{
    apply_macros, parse_macro_definitions, raw_block, raw_inline, raw_latex_block, raw_latex_inline, Macros, RawTex,
};

use panoxide_core::ast::{Attr, Block, Pandoc};
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::walk::{walk_doc, Visitor};
use panoxide_core::{util, Env, Error, Input, ReaderOptions, Result};
use parser::{Fail, P};

/// Stack for the recursive descent parser; only touched as far as needed.
const STACK_SIZE: usize = 512 << 20;

/// Reads `latex`.
pub fn read_latex(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = input.text();
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(STACK_SIZE)
            .spawn_scoped(s, || read(&text, opts, env))
            .map_err(|e| Error::Io(e.to_string()))?
            .join()
            .unwrap_or_else(|_| Err(Error::Parse("internal error in the LaTeX reader".into())))
    })
}

fn read(text: &str, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = if opts.preserve_tabs { text.into() } else { files::expand_tabs(text, opts.tab_stop) };
    let mut p = P::new(token::tokenize(&text), opts, env);
    let mut blocks = Vec::new();
    let parsed = p.blocks(&mut blocks).and_then(|_| {
        if p.ended || p.peek()?.is_none() {
            return Ok(());
        }
        p.note_position()?;
        Err(Fail::Parse)
    });
    match parsed {
        Ok(()) => {}
        Err(Fail::Fatal(e)) => return Err(e),
        Err(Fail::Parse) => return Err(syntax_error(&text, &p)),
    }
    fix_headers(&mut blocks);
    let P { meta, notes, labels, .. } = p;
    let mut head = Pandoc::new(meta, Vec::new());
    walk_doc(&mut misc::KeepMarks, &mut head);
    let mut doc = Pandoc::new(head.meta, blocks);
    walk_doc(&mut Identifiers { opts, used: UsedIdentifiers::new() }, &mut doc);
    let mut body = Pandoc::new(Default::default(), std::mem::take(&mut doc.blocks));
    walk_doc(&mut misc::Resolve { notes: &notes, labels: &labels }, &mut body);
    // References in the metadata stay unresolved.
    walk_doc(&mut misc::Resolve { notes: &notes, labels: &Default::default() }, &mut doc);
    doc.blocks = body.blocks;
    Ok(doc)
}

fn syntax_error(text: &str, p: &P) -> Error {
    let (line, col, what) = if p.hit_eof && p.remaining() == 0 {
        (text.matches('\n').count() + 1, 2, "end of input".to_string())
    } else {
        let t = p.raw_top().map(|t| t.text().trim_end().to_string()).unwrap_or_default();
        (p.furthest.0 as usize, p.furthest.1 as usize, t)
    };
    let source = text.lines().nth(line - 1).unwrap_or("");
    let caret = " ".repeat(col.saturating_sub(1));
    Error::Parse(format!("Error at (line {line}, column {col}):\nunexpected {what}\n{source}\n{caret}^"))
}

/// Moves header levels so that the largest division used has level 1.
fn fix_headers(blocks: &mut [Block]) {
    struct Min(i64);
    impl Visitor for Min {
        fn block(&mut self, b: &mut Block) {
            if let Block::Header(l, ..) = b {
                self.0 = self.0.min(*l);
            }
        }
    }
    struct Shift(i64);
    impl Visitor for Shift {
        fn block(&mut self, b: &mut Block) {
            if let Block::Header(l, ..) = b {
                *l += self.0;
            }
        }
    }
    let mut m = Min(1);
    blocks.iter_mut().for_each(|b| visit(&mut m, b));
    if m.0 < 1 {
        let mut s = Shift(1 - m.0);
        blocks.iter_mut().for_each(|b| visit(&mut s, b));
    }
}

fn visit<V: Visitor>(v: &mut V, b: &mut Block) {
    panoxide_core::walk::walk_block(v, b);
}

/// Gives headers without a label an identifier.
struct Identifiers<'a> {
    opts: &'a ReaderOptions,
    used: UsedIdentifiers,
}

impl Visitor for Identifiers<'_> {
    fn block(&mut self, b: &mut Block) {
        let Block::Header(_, Attr(id, ..), content) = b else { return };
        if !id.is_empty() {
            self.used.insert(id.clone());
            return;
        }
        if let Some(base) = util::heading_identifier(content, self.opts.extensions) {
            *id = self.used.unique(&base);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoxide_core::ast::{Inline, QuoteType};

    fn blocks(s: &str) -> Result<Vec<Block>> {
        let info = panoxide_core::ext::default_extensions("latex");
        let opts = ReaderOptions { extensions: info, ..ReaderOptions::default() };
        read_latex(&Input::Text(s.into()), &opts, &mut Env::default()).map(|d| d.blocks)
    }

    fn text(s: &str) -> String {
        blocks(s)
            .unwrap()
            .iter()
            .map(|b| match b {
                Block::Para(v) => util::stringify(v),
                b => format!("{b:?}"),
            })
            .collect::<Vec<_>>()
            .join("|")
    }

    #[test]
    fn definitions_are_local_to_groups() {
        assert_eq!(text("\\def\\x{a}{\\def\\x{b}\\x}\\x{\\gdef\\x{c}}\\x"), "bac");
    }

    #[test]
    fn unclosed_quotes_are_text() {
        let b = blocks("``a `b'' c'' d").unwrap();
        let Block::Para(v) = &b[0] else { panic!() };
        assert!(matches!(&v[0], Inline::Quoted(QuoteType::DoubleQuote, _)));
    }

    #[test]
    fn environments_that_cannot_be_read_are_skipped() {
        assert_eq!(text("a\n\n\\begin{foo}\\emph{b\n\nc}\\end{foo}\n\nd"), "a|d");
    }

    #[test]
    fn malformed_input_is_an_error() {
        for s in ["{a", "a}", "\\begin{foo}a", "\\end{foo}", "\\emph{a", "$a", "\\newcommand"] {
            assert!(blocks(s).is_err(), "{s}");
        }
    }

    #[test]
    fn deep_nesting_and_unclosed_brackets_take_no_time() {
        assert!(blocks(&"{".repeat(3000)).is_err());
        assert!(blocks(&"\\foo[ ".repeat(20_000)).is_ok());
        assert!(blocks(&"\\emph{".repeat(100_000)).is_err());
    }
}
