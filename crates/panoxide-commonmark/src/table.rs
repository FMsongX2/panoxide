//! Rows of pipe tables, ported from commonmark-extensions 0.2.7.3,
//! `Commonmark.Extensions.PipeTable`. Copyright John MacFarlane (c) 2018.
//! BSD-3-Clause, see `licenses/commonmark-hs.txt`.

use crate::cursor::Cur;
use crate::tokens::{Tok, Ty};
use panoxide_core::ast::Alignment;

/// Splits the rest of the line into cells at unescaped pipes. Needs at least one pipe.
pub fn table_cells<'a>(c: &mut Cur<'_, 'a>) -> Option<Vec<Vec<Tok<'a>>>> {
    let mut has_pipe = c.sym('|').is_some();
    let mut cells = Vec::new();
    loop {
        let start = *c;
        let mut cell = Vec::new();
        while let Some(t) = c.peek() {
            match t.ty {
                Ty::LineEnd | Ty::Sym('|') => break,
                Ty::Sym('\\') if c.toks.get(c.i + 1).is_some_and(|t| t.is_sym('|')) => c.advance(),
                _ => {}
            }
            cell.extend(c.next_tok());
        }
        if c.sym('|').is_some() {
            has_pipe = true;
            cells.push(cell);
            continue;
        }
        // The text after the last pipe is a cell unless it is blank.
        let mut rest = start;
        rest.skip_spaces();
        cell.drain(..rest.i - start.i);
        if !cell.is_empty() {
            cells.push(cell);
        }
        break;
    }
    (has_pipe && !cells.is_empty() && c.at_blank_line()).then_some(cells)
}

/// Parses the delimiter row. Needs at least one pipe.
pub fn dividers(c: &mut Cur) -> Option<Vec<Alignment>> {
    let mut has_pipe = c.sym('|').is_some();
    let mut aligns = Vec::new();
    loop {
        c.skip_spaces();
        if c.at(Ty::LineEnd) {
            break;
        }
        aligns.push(divider(c)?);
        if c.sym('|').is_none() {
            break;
        }
        has_pipe = true;
    }
    (has_pipe && !aligns.is_empty() && c.at_blank_line()).then_some(aligns)
}

fn divider(c: &mut Cur) -> Option<Alignment> {
    let left = c.sym(':').is_some();
    if c.count_sym('-') == 0 {
        return None;
    }
    let right = c.sym(':').is_some();
    c.skip_spaces();
    Some(match (left, right) {
        (true, true) => Alignment::AlignCenter,
        (true, false) => Alignment::AlignLeft,
        (false, true) => Alignment::AlignRight,
        (false, false) => Alignment::AlignDefault,
    })
}
