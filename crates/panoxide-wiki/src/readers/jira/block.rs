// Ported from jira-wiki-markup 1.5.1, module Text.Jira.Parser.Block
// (https://hackage.haskell.org/package/jira-wiki-markup).
// Copyright (c) 2019-2023 Albert Krewinkel. MIT license; the text is in
// licenses/jira-wiki-markup.txt.

//! Block parser.

use super::inline::*;
use crate::readers::common::parser::{guard, Fail, R};

pub fn parse_document(text: &str) -> Vec<Block> {
    let mut p = P::new(text, State::default());
    while blankline(&mut p).is_ok() {}
    blocks(&mut p)
}

fn blocks(p: &mut P) -> Vec<Block> {
    let mut out = Vec::new();
    while let Ok(b) = block(p) {
        out.push(b);
    }
    out
}

fn eat(p: &mut P, lit: &str) -> R<()> {
    guard(p.eat(lit))
}

/// Parses one block and the blank lines after it. Consumes nothing when it
/// fails.
fn block(p: &mut P) -> R<Block> {
    let b = p
        .attempt(header)
        .or_else(|_| list(p))
        .or_else(|_| p.attempt(table))
        .or_else(|_| once(p, Construct::Quote, block_quote))
        .or_else(|_| horizontal_rule(p).map(|_| Block::HorizontalRule))
        .or_else(|_| p.attempt(code))
        .or_else(|_| p.attempt(noformat))
        .or_else(|_| once(p, Construct::Panel, panel))
        .or_else(|_| once(p, Construct::Color, color))
        .or_else(|_| p.attempt(para))?;
    if p.st.in_list {
        let _ = blankline(p);
    } else if p.st.in_table {
        skip_spaces(p);
    } else {
        while blankline(p).is_ok() {}
    }
    Ok(b)
}

fn para(p: &mut P) -> R<Block> {
    if p.st.in_list {
        guard(blankline(p).is_err() && horizontal_rule(p).is_err())?;
    }
    let ils = inlines(p);
    guard(!ils.is_empty())?;
    Ok(Block::Para(normalize(ils)))
}

/// Inlines up to the end of the line, which is skipped.
fn line_inlines(p: &mut P) -> R<Vec<Inline>> {
    let mut out = Vec::new();
    while !(p.eat("\n") || p.at_end()) {
        out.push(inline(p)?);
    }
    Ok(out)
}

fn header(p: &mut P) -> R<Block> {
    eat(p, "h")?;
    let level = p.eat_if(|c| ('1'..='6').contains(&c)).ok_or(Fail)?;
    eat(p, ".")?;
    skip_spaces(p);
    Ok(Block::Header(i64::from(level as u8 - b'0'), normalize(line_inlines(p)?)))
}

fn bullet(p: &mut P) -> R<char> {
    p.eat_if(|c| matches!(c, '*' | '-' | '#')).ok_or(Fail)
}

fn list(p: &mut P) -> R<Block> {
    guard(!p.st.in_list)?;
    guard(p.rest().trim_start_matches(' ').starts_with(['*', '-', '#']))?;
    with_flag(p, |s| &mut s.in_list, |p| list_at_depth(p, 0))
}

/// Skips the markers of the enclosing lists.
fn at_depth(p: &mut P, depth: usize) -> R<()> {
    skip_spaces(p);
    for _ in 0..depth {
        bullet(p)?;
    }
    Ok(())
}

fn list_at_depth(p: &mut P, depth: usize) -> R<Block> {
    p.attempt(|p| {
        at_depth(p, depth)?;
        list_body(p, depth)
    })
}

fn list_body(p: &mut P, depth: usize) -> R<Block> {
    once(p, Construct::List(depth), |p| {
        let c = bullet(p)?;
        let first = match list_content(p, depth + 1) {
            Ok(x) => x,
            Err(Fail) => {
                let mut content = non_list_content(p, depth)?;
                while let Ok(l) = list_at_depth(p, depth + 1) {
                    content.push(l);
                }
                content
            }
        };
        let mut items = vec![first];
        while let Ok(i) = p.attempt(|p| list_item(p, depth, c)) {
            items.push(i);
        }
        Ok(Block::List(c, items))
    })
}

fn list_item(p: &mut P, depth: usize, c: char) -> R<Vec<Block>> {
    at_depth(p, depth)?;
    let same = p.attempt(|p| {
        guard(p.eat_if(|x| x == c).is_some())?;
        non_list_content(p, depth)
    });
    same.or_else(|_| {
        p.attempt(|p| {
            bullet(p)?;
            list_content(p, depth)
        })
    })
}

fn list_content(p: &mut P, depth: usize) -> R<Vec<Block>> {
    let mut out = vec![list_body(p, depth)?];
    while let Ok(l) = list_at_depth(p, depth) {
        out.push(l);
    }
    Ok(out)
}

fn non_list_content(p: &mut P, depth: usize) -> R<Vec<Block>> {
    p.attempt(|p| {
        eat(p, " ")?;
        let mut out = vec![block(p)?];
        while !p.rest().trim_start_matches(' ').starts_with(['#', '-', '*']) {
            match block(p) {
                Ok(b) => out.push(b),
                Err(Fail) => break,
            }
        }
        while let Ok(l) = list_at_depth(p, depth + 1) {
            out.push(l);
        }
        Ok(out)
    })
}

fn table(p: &mut P) -> R<Block> {
    guard(!p.st.in_table)?;
    with_flag(
        p,
        |s| &mut s.in_table,
        |p| {
            let mut rows = Vec::new();
            while let Ok(r) = p.attempt(row) {
                rows.push(r);
            }
            guard(!rows.is_empty())?;
            Ok(Block::Table(rows))
        },
    )
}

fn row(p: &mut P) -> R<Vec<(bool, Vec<Block>)>> {
    let mut cells = Vec::new();
    while let Ok(c) = p.attempt(cell) {
        cells.push(c);
    }
    guard(!cells.is_empty())?;
    let rest = p.take_while(|c| c == ' ' || c == '|');
    guard(p.eat("\n") || rest.is_empty())?;
    Ok(cells)
}

fn cell(p: &mut P) -> R<(bool, Vec<Block>)> {
    skip_spaces(p);
    eat(p, "|")?;
    let header = !p.take_while(|c| c == '|').is_empty();
    skip_spaces(p);
    guard(p.peek() != Some('\n'))?;
    Ok((header, blocks(p)))
}

/// Text up to `end`, which is skipped and has to be accepted by `after`.
fn text_until(p: &mut P, end: &str, after: impl Fn(&mut P) -> R<()>) -> R<String> {
    let start = p.pos;
    loop {
        p.until(end).ok_or(Fail)?;
        let stop = p.pos - end.len();
        if p.attempt(&after).is_ok() {
            return Ok(p.s[start..stop].to_string());
        }
        p.pos = stop + 1;
    }
}

fn code(p: &mut P) -> R<Block> {
    eat(p, "{code")?;
    let (lang, params) = parameters(p)?;
    eat(p, "}")?;
    blankline(p)?;
    let text = text_until(p, "{code}", blankline)?;
    Ok(Block::Code(lang.unwrap_or_else(|| "java".into()), params, text))
}

fn noformat(p: &mut P) -> R<Block> {
    eat(p, "{noformat")?;
    let (_, params) = parameters(p)?;
    eat(p, "}")?;
    p.eat("\n");
    let text = text_until(p, "{noformat}", |p| {
        let _ = blankline(p);
        Ok(())
    })?;
    Ok(Block::NoFormat(params, text))
}

fn block_quote(p: &mut P) -> R<Block> {
    if p.eat("bq.") {
        skip_spaces(p);
        return Ok(Block::BlockQuote(vec![Block::Para(line_inlines(p)?)]));
    }
    eat(p, "{quote}")?;
    let _ = blankline(p);
    skip_spaces(p);
    let mut content = Vec::new();
    while !p.eat("{quote}") {
        content.push(block(p)?);
    }
    Ok(Block::BlockQuote(content))
}

/// Blocks up to `end` followed by the end of the line.
fn blocks_until(p: &mut P, end: &str) -> R<Vec<Block>> {
    let mut out = Vec::new();
    loop {
        let ended = p.attempt(|p| {
            eat(p, end)?;
            blankline(p)
        });
        if ended.is_ok() {
            return Ok(out);
        }
        out.push(block(p)?);
    }
}

fn panel(p: &mut P) -> R<Block> {
    eat(p, "{panel")?;
    let (_, params) = parameters(p)?;
    eat(p, "}\n")?;
    Ok(Block::Panel(params, blocks_until(p, "{panel}")?))
}

fn color(p: &mut P) -> R<Block> {
    eat(p, "{color:")?;
    let name = color_name(p)?;
    eat(p, "}")?;
    Ok(Block::Color(name, blocks_until(p, "{color}")?))
}
