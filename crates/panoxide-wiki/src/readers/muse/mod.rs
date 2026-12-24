//! Reads Muse markup, by default in the dialect of Amusewiki.

mod block;
mod inline;

use super::common::{in_file, notes::resolve, source, with_deep_stack};
use panoxide_core::ast::*;
use panoxide_core::{ext, Env, Input, ReaderOptions, Result};
use std::collections::HashSet;
use std::rc::Rc;

/// Reads `muse`.
pub fn read_muse(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = source(input, opts);
    let result = with_deep_stack(|| {
        // References to notes that do not exist are plain text, so the notes
        // have to be known in advance.
        let mut known: Rc<HashSet<&str>> =
            Rc::new(text.lines().filter_map(|l| note_marker(l).map(|n| &l[..n])).collect());
        loop {
            let mut r = block::Reader::new(&text, opts, known.clone());
            let mut doc = r.document()?;
            let notes = std::mem::take(&mut r.notes);
            if known.iter().all(|k| notes.contains_key(*k)) {
                resolve(&mut doc, &notes);
                return Ok(doc);
            }
            known = Rc::new(notes.into_keys().collect());
        }
    });
    in_file(result, env)
}

fn is_amuse(opts: &ReaderOptions) -> bool {
    opts.has(ext::AMUSE)
}

/// Length of a note marker such as `[1]` or `{2}` at the start of `s`.
fn note_marker(s: &str) -> Option<usize> {
    let close = match s.as_bytes().first()? {
        b'[' => b']',
        b'{' => b'}',
        _ => return None,
    };
    let n = s[1..].bytes().take_while(u8::is_ascii_digit).count();
    (n > 0 && s.as_bytes()[1] != b'0' && s.as_bytes().get(n + 1) == Some(&close)).then_some(n + 2)
}
