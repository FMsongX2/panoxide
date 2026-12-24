// Ported from asciidoc 0.1.1.1, module AsciiDoc.Parse (https://hackage.haskell.org/package/asciidoc).
// Copyright (c) 2025, John MacFarlane. BSD-3-Clause license; the text is in
// licenses/asciidoc.txt.

//! Tables.

use super::ast::*;
use super::block::{parse_blocks, parse_nested_document, parse_paragraphs};
use super::state::*;
use crate::readers::common::parser::{guard, Fail, R};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Syntax {
    Psv,
    Csv,
    Dsv,
}

struct CellSpec {
    copies: i64,
    align: Option<Align>,
    colspan: i64,
    rowspan: i64,
    style: Option<CellStyle>,
}

fn border(p: &mut P) -> R<Syntax> {
    let syntax = match p.next() {
        Some('|') => Syntax::Psv,
        Some(':') => Syntax::Dsv,
        Some(',') => Syntax::Csv,
        _ => return Err(Fail),
    };
    eat(p, "===")?;
    p.take_while(|c| c == '=');
    blank_line(p)?;
    Ok(syntax)
}

pub fn table(p: &mut P, attr: &mut Attr) -> R<BlockType> {
    let syntax = border(p)?;
    let leading_blank = blank_line(p).is_ok();
    while blank_line(p).is_ok() {}
    let mut specs = match attr.named.remove("cols") {
        Some(c) => Some(column_specs(&c).ok_or(Fail)?),
        None => None,
    };
    guard(specs.as_ref().is_none_or(|s| !s.is_empty()))?;
    let options = attr.named.remove("options").unwrap_or_default();
    let option = |o: &str| options.split_whitespace().any(|x| x == o);
    let (syntax, separator) = match attr.named.remove("format").as_deref() {
        Some("psv") => (Syntax::Psv, '|'),
        Some("csv") => (Syntax::Csv, ','),
        Some("dsv") => (Syntax::Dsv, ':'),
        Some("tsv") => (Syntax::Csv, '\t'),
        _ => (
            syntax,
            match syntax {
                Syntax::Psv => '|',
                Syntax::Csv => ',',
                Syntax::Dsv => ':',
            },
        ),
    };
    let separator = attr.named.remove("separator").and_then(|s| s.chars().next()).unwrap_or(separator);

    let start = p.pos;
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    // Number of rows below for which each column is still taken.
    let mut taken: Vec<i64> = Vec::new();
    while p.attempt(border).is_err() {
        let own: Option<Vec<ColumnSpec>> = specs.as_ref().map(|s| {
            s.iter()
                .enumerate()
                .filter(|(i, _)| taken.get(*i).is_none_or(|n| *n <= 0))
                .map(|(_, s)| *s)
                .collect()
        });
        let row = match syntax {
            Syntax::Psv => psv_row(p, separator, own.as_deref())?,
            _ => separated_row(p, separator, syntax == Syntax::Csv, own.as_deref().unwrap_or_default())?,
        };
        // Rows covered by spans take no input; do not go on after the end.
        guard(!row.is_empty() || (!p.at_end() && rows.len() < 100_000))?;
        let columns: i64 = row.iter().map(|c| c.colspan).sum();
        specs.get_or_insert_with(|| vec![ColumnSpec::default(); columns.max(0) as usize]);
        taken.iter_mut().for_each(|n| *n -= 1);
        let mut i = 0;
        for c in &row {
            for _ in 0..c.colspan {
                while taken.get(i).is_some_and(|n| *n >= 0) {
                    i += 1;
                }
                if i >= taken.len() {
                    taken.push(0);
                }
                taken[i] = c.rowspan - 1;
                i += 1;
            }
        }
        rows.push(row);
    }
    let implied = !leading_blank
        && !rows.is_empty()
        && p.s[start..p.pos].lines().nth(1).is_some_and(|l| l.trim_matches([' ', '\t']).is_empty());
    let mut head = Vec::new();
    if (option("header") || (implied && !option("noheader"))) && !rows.is_empty() {
        head.push(rows.remove(0));
    }
    let mut foot = Vec::new();
    if option("footer") {
        foot.extend(rows.pop());
    }
    Ok(BlockType::Table(Table { specs: specs.unwrap_or_default(), head, body: rows, foot }))
}

fn column_specs(s: &str) -> Option<Vec<ColumnSpec>> {
    let mut p = P::new(s, State::new(""));
    let p = &mut p;
    let mut out = Vec::new();
    loop {
        let copies = p.attempt(multiplier).unwrap_or(1);
        let align = alignment(p);
        let _ = p.attempt(vertical_alignment);
        let width = p.attempt(decimal).ok();
        if width.is_some() {
            p.eat("%");
        } else {
            p.eat("~");
        }
        let style = p.eat_if(|c| cell_style(c).is_some()).and_then(cell_style);
        out.extend(std::iter::repeat_n(ColumnSpec { align, width, style }, usize::try_from(copies).ok()?.min(10_000)));
        if !p.eat(",") {
            break;
        }
        p.take_while(char::is_whitespace);
    }
    Some(out)
}

fn multiplier(p: &mut P) -> R<i64> {
    let n = decimal(p)?;
    eat(p, "*")?;
    Ok(n)
}

fn alignment(p: &mut P) -> Option<Align> {
    p.eat_if(|c| matches!(c, '<' | '^' | '>')).map(|c| match c {
        '<' => Align::Left,
        '^' => Align::Center,
        _ => Align::Right,
    })
}

fn vertical_alignment(p: &mut P) -> R<()> {
    eat(p, ".")?;
    alignment(p).map(|_| ()).ok_or(Fail)
}

fn cell_style(c: char) -> Option<CellStyle> {
    Some(match c {
        'a' => CellStyle::AsciiDoc,
        'd' => CellStyle::Default,
        'e' => CellStyle::Emphasis,
        'h' => CellStyle::Header,
        'l' => CellStyle::Literal,
        'm' => CellStyle::Monospace,
        's' => CellStyle::Strong,
        _ => return None,
    })
}

/// A cell separator with its specifiers, such as `2.3+^.>s|`.
fn cell_start(p: &mut P, sep: char) -> R<CellSpec> {
    p.skip_spaces();
    let copies = p.attempt(multiplier).unwrap_or(1);
    let (colspan, rowspan) = p
        .attempt(|p| {
            let a = p.attempt(decimal).ok();
            let b = p
                .attempt(|p| {
                    eat(p, ".")?;
                    decimal(p)
                })
                .ok();
            guard(a.is_some() || b.is_some())?;
            eat(p, "+")?;
            Ok((a.unwrap_or(1), b.unwrap_or(1)))
        })
        .unwrap_or((1, 1));
    let align = alignment(p);
    let _ = p.attempt(vertical_alignment);
    let style = p.eat_if(|c| cell_style(c).is_some()).and_then(cell_style);
    guard(!p.check(border))?;
    guard(p.next() == Some(sep))?;
    Ok(CellSpec { copies, align, colspan, rowspan, style })
}

fn psv_row(p: &mut P, sep: char, specs: Option<&[ColumnSpec]>) -> R<Vec<Cell>> {
    let mut row = Vec::new();
    match specs {
        Some(mut specs) => {
            while !specs.is_empty() {
                let cells = psv_cells(p, sep, true, specs)?;
                while blank_line(p).is_ok() {}
                let n: i64 = cells.iter().map(|c| c.colspan).sum();
                row.extend(cells);
                specs = specs.get(usize::try_from(n).unwrap_or(0)..).unwrap_or_default();
            }
        }
        None => {
            while let Ok(cells) = p.attempt(|p| psv_cells(p, sep, false, &[])) {
                row.extend(cells);
            }
            guard(!row.is_empty())?;
            while blank_line(p).is_ok() {}
        }
    }
    Ok(row)
}

fn psv_cells(p: &mut P, sep: char, multiline: bool, specs: &[ColumnSpec]) -> R<Vec<Cell>> {
    let spec = cell_start(p, sep)?;
    let mut text = String::new();
    while let Some(c) = p.peek() {
        let may_separate =
            c == sep || matches!(c, ' ' | '\t' | '.' | '<' | '^' | '>') || c.is_ascii_digit() || cell_style(c).is_some();
        if may_separate && p.check(|p| cell_start(p, sep)) {
            break;
        }
        if matches!(c, '|' | ':' | ',') && p.check(border) {
            break;
        }
        if c == ' ' || c == '\t' {
            text.push_str(p.take_while(|c| c == ' ' || c == '\t'));
            continue;
        }
        if c == '\n' && !multiline {
            let more = !p.check(|p| {
                p.pos += 1;
                cell_start(p, sep)
            });
            if !more {
                break;
            }
        }
        p.next();
        if c == '\\' && p.peek() == Some(sep) {
            p.next();
            text.push(sep);
        } else {
            text.push(c);
        }
    }
    let mut out = Vec::new();
    let mut column = 0;
    for _ in 0..spec.copies {
        let style = spec.style.or_else(|| specs.get(column).and_then(|s| s.style)).unwrap_or(CellStyle::Default);
        column += usize::try_from(spec.colspan).unwrap_or(0);
        out.push(Cell {
            content: cell_content(p, style, &text)?,
            align: spec.align,
            colspan: spec.colspan,
            rowspan: spec.rowspan,
        });
    }
    Ok(out)
}

/// A row of comma, tab or colon separated values.
fn separated_row(p: &mut P, sep: char, quotes: bool, specs: &[ColumnSpec]) -> R<Vec<Cell>> {
    let mut texts = Vec::new();
    loop {
        if quotes {
            p.take_while(|c| c == ' ');
        }
        if quotes && p.looking_at("\"") {
            texts.push(p.attempt(quoted_cell)?);
        } else if quotes {
            texts.push(p.take_while(|c| c != sep && c != '\n').replace("\"\"", "\"").trim().to_string());
        } else {
            let start = p.pos;
            while let Some(c) = p.eat_if(|c| c != sep && c != '\n') {
                if c == '\\' {
                    // The escaped character is taken together with the backslash.
                    guard(p.next().is_some())?;
                }
            }
            texts.push(p.s[start..p.pos].trim().to_string());
        }
        if p.peek() != Some(sep) {
            break;
        }
        p.next();
    }
    blank_line(p)?;
    while blank_line(p).is_ok() {}
    let mut row = Vec::new();
    for (i, t) in texts.iter().enumerate() {
        let style = specs.get(i).and_then(|s| s.style).unwrap_or(CellStyle::Default);
        row.push(Cell { content: cell_content(p, style, t)?, align: None, colspan: 1, rowspan: 1 });
    }
    Ok(row)
}

/// A quoted value; it ends at the next quote.
fn quoted_cell(p: &mut P) -> R<String> {
    eat(p, "\"")?;
    p.until("\"").map(str::to_string).ok_or(Fail)
}

fn cell_content(p: &mut P, style: CellStyle, text: &str) -> R<Vec<Block>> {
    let wrap: fn(Vec<Inline>) -> InlineType = match style {
        CellStyle::AsciiDoc => return parse_nested_document(p, text),
        CellStyle::Default => return parse_paragraphs(p, text),
        CellStyle::Literal => return Ok(vec![Block::plain(BlockType::Literal(text.to_string()))]),
        CellStyle::Header => return parse_blocks(p, text),
        CellStyle::Emphasis => InlineType::Italic,
        CellStyle::Strong => InlineType::Bold,
        CellStyle::Monospace => InlineType::Monospace,
    };
    let mut bs = parse_blocks(p, text)?;
    for b in &mut bs {
        if let BlockType::Paragraph(ils) = &mut b.x {
            *ils = vec![Inline::plain(wrap(std::mem::take(ils)))];
        }
    }
    Ok(bs)
}
