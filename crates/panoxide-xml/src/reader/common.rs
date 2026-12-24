//! Helpers shared by the document readers.

use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline};

/// Flattens blocks to inlines, separated by line breaks.
pub fn blocks_to_inlines(blocks: Vec<Block>) -> Vec<Inline> {
    join_lines(blocks.into_iter().map(block_to_inlines))
}

fn join_lines(parts: impl Iterator<Item = Vec<Inline>>) -> Vec<Inline> {
    let mut out = Vec::new();
    for (i, part) in parts.enumerate() {
        if i > 0 {
            push_inline(&mut out, Inline::LineBreak);
        }
        append_inlines(&mut out, part);
    }
    out
}

fn concat(parts: impl Iterator<Item = Vec<Inline>>) -> Vec<Inline> {
    let mut out = Vec::new();
    parts.for_each(|p| append_inlines(&mut out, p));
    out
}

fn block_to_inlines(b: Block) -> Vec<Inline> {
    match b {
        Block::Plain(i) | Block::Para(i) | Block::Header(_, _, i) => i,
        Block::LineBlock(lines) => join_lines(lines.into_iter()),
        Block::CodeBlock(_, code) => join_lines(code.split('\n').map(|l| match l {
            "" => Vec::new(),
            l => vec![Inline::Str(l.to_string())],
        })),
        Block::RawBlock(f, t) => vec![Inline::RawInline(f, t)],
        Block::BlockQuote(bs) | Block::Div(_, bs) | Block::Figure(_, _, bs) => blocks_to_inlines(bs),
        Block::OrderedList(_, items) | Block::BulletList(items) => {
            concat(items.into_iter().map(blocks_to_inlines))
        }
        Block::DefinitionList(items) => concat(items.into_iter().map(|(mut term, defs)| {
            push_inline(&mut term, Inline::Str(":".to_string()));
            push_inline(&mut term, Inline::Space);
            defs.into_iter().for_each(|d| append_inlines(&mut term, blocks_to_inlines(d)));
            term
        })),
        Block::HorizontalRule => Vec::new(),
        Block::Table(_, _, _, TableHead(_, head), bodies, TableFoot(_, foot)) => {
            let body_rows = bodies.into_iter().flat_map(|TableBody(_, _, h, b)| h.into_iter().chain(b));
            join_lines(
                head.into_iter()
                    .chain(body_rows)
                    .chain(foot)
                    .map(|Row(_, cells)| concat(cells.into_iter().map(|c| blocks_to_inlines(c.4)))),
            )
        }
    }
}

/// An integer as Haskell's `read` accepts it: decimal, hexadecimal, octal or
/// binary, possibly negated, in parentheses or surrounded by white space.
/// Large values wrap to 64 bits.
pub fn read_int(s: &str) -> Option<i64> {
    let mut s = s.trim();
    while let Some(inner) = s.strip_prefix('(') {
        s = inner.strip_suffix(')')?.trim();
    }
    let (negative, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, s),
    };
    let prefixed = |p: [&str; 2]| s.strip_prefix(p[0]).or(s.strip_prefix(p[1]));
    let (digits, radix) = if let Some(d) = prefixed(["0x", "0X"]) {
        (d, 16)
    } else if let Some(d) = prefixed(["0o", "0O"]) {
        (d, 8)
    } else if let Some(d) = prefixed(["0b", "0B"]) {
        (d, 2)
    } else {
        (s, 10)
    };
    if digits.is_empty() {
        return None;
    }
    let mut n = 0i64;
    for c in digits.chars() {
        n = n.wrapping_mul(i64::from(radix)).wrapping_add(i64::from(c.to_digit(radix)?));
    }
    Some(if negative { n.wrapping_neg() } else { n })
}

#[cfg(test)]
mod tests {
    use super::read_int;

    #[test]
    fn reads_integers_like_haskell() {
        for (s, n) in [("3", 3), (" ( -3 ) ", -3), ("- 3", -3), ("0x1F", 31), ("0b11", 3), ("007", 7)] {
            assert_eq!(read_int(s), Some(n), "{s}");
        }
        for s in ["", "+3", "3.", "(3", "3)", "--3", "-(3)", "1e3", "0x", "\u{661}"] {
            assert_eq!(read_int(s), None, "{s}");
        }
    }
}
