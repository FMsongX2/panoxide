//! Resolution of square brackets into links, images and spans, ported from
//! commonmark 0.3.1, `processBrackets` in `Commonmark.Inlines`. Copyright
//! John MacFarlane (c) 2018. BSD-3-Clause, see `licenses/commonmark-hs.txt`.

use crate::attributes::{add_to_attr, attributes, Attributes};
use crate::chars::normalize_label;
use crate::chunk::{ranged, token_range, un_chunk, Chunk, ChunkKind};
use crate::cursor::Cur;
use crate::emphasis::process_emphasis;
use crate::inlines::Context;
use crate::link::{inline_link, label_text, link_label, LinkInfo};
use crate::list::{ChunkList, END};
use crate::rebase::rebase_path;
use crate::tokens::Tok;
use panoxide_core::ast::{Attr, Inline, Target};

/// State kept when the text after a link is split into chunks again.
#[derive(Debug, Default)]
pub struct Links {
    /// Links are not nested: brackets opened up to this token contain a link.
    bottom: Option<usize>,
}

/// What a pair of brackets turned out to be.
enum Bracketed {
    Span(Attributes),
    Image(LinkInfo),
    Link(LinkInfo),
}

/// Replaces brackets by the elements they form. If an element ends within a
/// chunk, returns the token where it ends; the chunks up to there are kept in
/// `chunks` and the rest has to be split into chunks again.
pub fn process_brackets(ctx: Context, toks: &[Tok], chunks: &mut Vec<Chunk>, links: &mut Links) -> Option<usize> {
    let is = |c: &Chunk, wanted: char| matches!(c.kind, ChunkKind::Delim { ch, .. } if ch == wanted);
    let first = chunks.iter().position(|c| is(c, '['))?;
    let mut list = ChunkList::new(std::mem::take(chunks));
    let (mut left, mut right) = (first + 1, first + 1);
    let mut bottom = list.get(left).map_or(0, |c| c.pos);
    // Bracket balance of the chunks between the cursors, and whether there are brackets at all.
    let mut balance = 0;
    let mut has_bracket = false;
    // Quotes after a link cannot open a quotation, but this must not affect
    // links whose left bracket is found before the left cursor is reset.
    let mut quotes_after_link: Vec<usize> = Vec::new();
    let close_quotes = |list: &mut ChunkList, quotes: &mut Vec<usize>| {
        for i in quotes.drain(..) {
            if let Some(Chunk { kind: ChunkKind::Delim { can_open, .. }, .. }) = list.get_mut(i) {
                *can_open = false;
            }
        }
    };
    while let Some(r) = list.get(right) {
        let l = match list.get(left) {
            Some(l) if l.pos >= bottom => l,
            _ => {
                bottom = r.pos;
                right = list.next(right);
                left = right;
                (balance, has_bracket) = (0, false);
                close_quotes(&mut list, &mut quotes_after_link);
                continue;
            }
        };
        let number = |c: &Chunk| i32::from(is(c, '[')) - i32::from(is(c, ']'));
        if is(r, '[') {
            left = right;
            right = list.next(right);
            (balance, has_bracket) = (0, false);
            close_quotes(&mut list, &mut quotes_after_link);
            continue;
        }
        if !is(r, ']') {
            right = list.next(right);
            continue;
        }
        if !is(l, '[') {
            balance += number(l);
            has_bracket |= is(l, ']');
            left = list.prev(left);
            continue;
        }
        if balance != 0 {
            balance += 1;
            has_bracket = true;
            left = list.prev(left);
            continue;
        }

        let inside = (l.end, r.start);
        let (opener_pos, after) = (l.pos, r.end);
        let key = if has_bracket { None } else { label_text(&toks[inside.0..inside.1]) };
        let prefix = list.prev(left);
        let is_image = list.get(prefix).is_some_and(|c| is(c, '!') && c.end - c.start == 1);
        let mut cur = Cur::new(toks, after);
        let Some(found) = suffix(ctx, &mut cur, key.as_deref(), is_image, links.bottom.is_none_or(|b| b < opener_pos))
        else {
            // Balanced brackets that stay as they are.
            left = list.prev(left);
            right = list.next(right);
            has_bracket = true;
            mark_quote(&list, right, &mut quotes_after_link);
            continue;
        };
        let end = cur.i;

        let before = if matches!(found, Bracketed::Image(_)) { list.prev(prefix) } else { prefix };
        let start = list.get(list.next(before)).map_or(opener_pos, |c| c.pos);
        let content = list.take_between(left, right);
        list.take_between(before, list.next(right));
        let content = process_emphasis(ctx, toks, content);
        let depth = 1 + content.iter().map(|c| c.depth).max().unwrap_or(0);
        let content = un_chunk(ctx, toks, content);
        let is_link = matches!(found, Bracketed::Link(_));
        let mut element = [build(ctx, found, content, toks[after - 1].pos.src)];
        if ctx.syn.sourcepos {
            let to = Cur::new(toks, end).pos();
            ranged(ctx.names, &token_range(&toks[start..end], to), &mut element);
        }
        let chunk = Chunk { kind: ChunkKind::Parsed(element.into()), pos: start, start, end, depth };
        left = list.insert_after(before, chunk);
        // Remove the chunks used up by the suffix.
        let mut next = list.next(left);
        while list.get(next).is_some_and(|c| c.pos < end) {
            next = list.next(next);
        }
        list.take_between(left, next);
        (balance, has_bracket) = (0, false);
        let complete = match list.get(next) {
            Some(c) => c.pos == end,
            None => end == toks.len(),
        };
        if is_link {
            links.bottom = Some(opener_pos);
        }
        if !complete {
            list.take_between(left, END);
            *chunks = list.into_vec();
            return Some(end);
        }
        right = next;
        quotes_after_link.clear();
        mark_quote(&list, right, &mut quotes_after_link);
    }
    close_quotes(&mut list, &mut quotes_after_link);
    *chunks = list.into_vec();
    None
}

fn mark_quote(list: &ChunkList, i: usize, quotes: &mut Vec<usize>) {
    if list.get(i).is_some_and(|c| matches!(c.kind, ChunkKind::Delim { ch: '\'', .. })) {
        quotes.push(i);
    }
}

/// Parses what follows a closing bracket. `key` is the label for shortcut references.
fn suffix(ctx: Context, c: &mut Cur, key: Option<&str>, is_image: bool, link_allowed: bool) -> Option<Bracketed> {
    if ctx.syn.bracketed_spans {
        if let Some(attrs) = c.attempt(attributes) {
            return Some(Bracketed::Span(attrs));
        }
    }
    if !is_image && !link_allowed {
        return None;
    }
    let info = c.attempt(inline_link).or_else(|| {
        let label = c.attempt(|c| link_label(c));
        let label = label.as_deref().filter(|l| !l.is_empty()).or(key).unwrap_or("");
        ctx.links.get(&normalize_label(label)).cloned()
    })?;
    Some(if is_image { Bracketed::Image(info) } else { Bracketed::Link(info) })
}

fn build(ctx: Context, found: Bracketed, content: Vec<Inline>, src: u32) -> Inline {
    let target = |info: &mut LinkInfo| {
        let mut dest = std::mem::take(&mut info.dest);
        if ctx.syn.rebase_relative_paths {
            let source = ctx.names.get(info.src.unwrap_or(src) as usize);
            dest = rebase_path(source.map_or("", String::as_str), dest);
        }
        Target(dest, std::mem::take(&mut info.title))
    };
    let mut attr = Attr::empty();
    match found {
        Bracketed::Span(attrs) => {
            add_to_attr(&attrs, &mut attr);
            Inline::Span(attr, content)
        }
        Bracketed::Image(mut info) => {
            add_to_attr(&info.attrs, &mut attr);
            Inline::Image(attr, content, target(&mut info))
        }
        Bracketed::Link(mut info) => {
            add_to_attr(&info.attrs, &mut attr);
            Inline::Link(attr, content, target(&mut info))
        }
    }
}
