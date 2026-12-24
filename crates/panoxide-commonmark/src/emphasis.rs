//! Resolution of delimiter runs, ported from commonmark 0.3.1,
//! `processEmphasis` in `Commonmark.Inlines`. Copyright John MacFarlane (c)
//! 2018. BSD-3-Clause, see `licenses/commonmark-hs.txt`.

use crate::chunk::{ranged, token_range, un_chunk, Chunk, ChunkKind};
use crate::inlines::Context;
use crate::list::{ChunkList, END};
use crate::tokens::{Pos, Tok};
use panoxide_core::ast::Inline;
use panoxide_core::builder::append_inlines;
use std::collections::HashMap;

/// Replaces matching delimiters and the chunks between them by formatted chunks.
pub fn process_emphasis(ctx: Context, toks: &[Tok], chunks: Vec<Chunk>) -> Vec<Chunk> {
    let Some(first) = chunks.iter().position(|c| matches!(c.kind, ChunkKind::Delim { can_open: true, .. })) else {
        return chunks;
    };
    let mut list = ChunkList::new(chunks);
    let (mut left, mut right) = (first + 1, first + 1);
    // For each kind of closer, the position up to which there is no opener.
    let mut bottoms: HashMap<(char, bool, usize), usize> = HashMap::new();
    while let Some(closer) = list.get(right) {
        let ChunkKind::Delim { ch, can_open, can_close: true, len } = closer.kind else {
            if left == END {
                left = right;
                right = list.next(right);
            } else {
                right = list.next(right);
                left = list.next(left);
            }
            continue;
        };
        let closer_len = closer.end - closer.start;
        let closer_pos = closer.pos;
        let key = (ch, can_open, closer_len % 3);
        let Some(opener) = list.get(left) else {
            bottoms.insert(key, closer_pos);
            left = right;
            right = list.next(right);
            continue;
        };
        let Some(format) = ctx.syn.format(ch) else {
            right = list.next(right);
            left = list.next(left);
            continue;
        };
        let matches = left != right
            && matches!(opener.kind, ChunkKind::Delim { ch: ch2, can_open: true, can_close, len: len2 }
                if ch2 == ch && (!(can_close || can_open) || len % 3 == 0 || (len + len2) % 3 != 0));
        if !matches {
            if bottoms.get(&key).is_some_and(|b| opener.pos <= *b) {
                bottoms.insert(key, closer_pos);
                left = right;
                right = list.next(right);
            } else {
                left = list.prev(left);
            }
            continue;
        }

        let opener_len = opener.end - opener.start;
        let (wrap, used) = match (format.single, format.double) {
            (_, Some(double)) if opener_len.min(closer_len) >= 2 => (Some(double), 2),
            (Some(single), _) => (Some(single), 1),
            _ => (None, 1),
        };
        let (pos, opener_end) = (opener.pos, opener.end);
        let closer_start = closer.start;
        let content = list.take_between(left, right);
        let depth = 1 + content.iter().map(|c| c.depth).max().unwrap_or(0);
        let content = un_chunk(ctx, toks, content);
        let mut inlines = match wrap {
            Some(wrap) => vec![wrap(content)],
            None => {
                let mut out = vec![Inline::Str(ch.into())];
                append_inlines(&mut out, content);
                append_inlines(&mut out, vec![Inline::Str(ch.into())]);
                out
            }
        };
        let (start, end) = (opener_end - used, closer_start + used);
        if ctx.syn.sourcepos {
            let closer = toks[closer_pos].pos;
            let to = Pos { col: closer.col + used as u32, ..closer };
            ranged(ctx.names, &token_range(&toks[start..end], to), &mut inlines);
        }
        let new = list.insert_after(left, Chunk { kind: ChunkKind::Parsed(inlines), pos, start, end, depth });
        // Unused delimiters stay on both sides.
        if opener_len == used {
            list.take_between(list.prev(left), new);
        } else if let Some(opener) = list.get_mut(left) {
            opener.end -= used;
        }
        if closer_len == used {
            list.take_between(new, list.next(right));
        } else if let Some(closer) = list.get_mut(right) {
            closer.start += used;
        }
        left = new;
        right = list.next(new);
    }
    list.into_vec()
}
