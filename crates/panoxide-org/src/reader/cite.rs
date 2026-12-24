//! Citations of org-cite and org-ref.

use super::inline::Pre;
use super::Reader;
use panoxide_core::ast::*;
use panoxide_core::builder::{self, trim_inlines};
use panoxide_core::util::is_alnum;

/// Citation styles that count as normal citations.
const NORMAL_STYLES: &[&str] = &[
    "a", "author", "b", "bare", "bc", "bf", "c", "caps", "f", "ft", "full", "n", "nb", "nil",
    "nocite", "note", "numeric",
];

fn citation(id: &str, mode: CitationMode) -> Citation {
    Citation {
        id: id.into(),
        prefix: vec![],
        suffix: vec![],
        mode,
        note_num: 0,
        hash: 0,
    }
}

/// Length of the citation key at the start of `s`: letters, digits and
/// punctuation between them.
fn key_len(s: &str) -> usize {
    let is_punctuation = |c| matches!(c, '-' | '.' | '_' | ':' | '/' | '\\');
    let mut end = 0;
    for (i, c) in s.char_indices() {
        if is_alnum(c) {
            end = i + c.len_utf8();
        } else if !is_punctuation(c) {
            break;
        }
    }
    end
}

/// Mode of an org-ref link type such as `citep`, and the text after the colon.
fn org_ref_type(s: &str) -> Option<(CitationMode, &str)> {
    let n = s.find(|c: char| !c.is_ascii_alphabetic())?;
    let mode = match &s[..n] {
        "cite" | "citet" => CitationMode::AuthorInText,
        "citep" => CitationMode::NormalCitation,
        "citeyear" => CitationMode::SuppressAuthor,
        _ => return None,
    };
    let rest = &s[n..];
    let rest = rest.strip_prefix('*').unwrap_or(rest);
    Some((mode, rest.strip_prefix(':')?))
}

/// `cite:key1,key2`
pub(super) fn org_ref(s: &str) -> Option<(usize, Inline)> {
    let (mode, keys) = org_ref_type(s)?;
    let mut rest = keys;
    let mut end = s.len() - keys.len();
    let mut citations = Vec::new();
    loop {
        let key = rest.strip_prefix('&').unwrap_or(rest);
        let n = key_len(key);
        if n == 0 {
            break;
        }
        citations.push(citation(&key[..n], mode));
        rest = &key[n..];
        end = s.len() - rest.len();
        match rest.strip_prefix(',') {
            Some(r) => rest = r,
            None => break,
        }
    }
    (!citations.is_empty()).then(|| (end, Inline::Cite(citations, builder::text(&s[..end]))))
}

/// `[[cite:key][prefix::suffix]]`
pub(super) fn org_ref_link(s: &str) -> Option<(usize, Inline)> {
    let (mode, rest) = org_ref_type(s.strip_prefix("[[")?)?;
    let key = rest.strip_prefix('&').unwrap_or(rest);
    let n = key_len(key);
    let description = key[n..].strip_prefix("][").filter(|_| n > 0)?;
    let end = description.find("]]")?;
    let (prefix, suffix) = description[..end].split_once("::")?;
    let mut citation = citation(&key[..n], mode);
    let words = |s: &str| builder::text(s.trim());
    citation.prefix = words(prefix);
    citation.suffix = words(suffix);
    let len = s.len() - description.len() + end + 2;
    Some((len, Inline::Cite(vec![citation], builder::text(&s[..len]))))
}

impl Reader<'_> {
    /// `[cite/style:prefix @key suffix; ...]`
    pub(super) fn org_cite(&mut self, s: &str) -> Option<(usize, Inline)> {
        let rest = s.strip_prefix("[cite")?;
        let (style, body) = match rest.strip_prefix('/') {
            Some(r) => r.split_once(':')?,
            None => ("nil", rest.strip_prefix(':')?),
        };
        let (style, variant) = style.split_once('/').unwrap_or((style, "x"));
        if variant.is_empty()
            || !variant
                .chars()
                .all(|c| is_alnum(c) || matches!(c, '-' | '_'))
        {
            return None;
        }
        let first_mode = match style {
            "t" | "text" => CitationMode::AuthorInText,
            "na" | "noauthor" => CitationMode::SuppressAuthor,
            _ if NORMAL_STYLES.contains(&style) => CitationMode::NormalCitation,
            _ => return None,
        };
        let mut depth = 0;
        let end = body.find(|c| {
            depth += i32::from(c == '[') - i32::from(c == ']');
            depth < 0
        })?;
        let len = s.len() - body.len() + end + 1;

        let mut citations: Vec<Citation> = Vec::new();
        let mut common_prefix = Vec::new();
        let mut common_suffix = Vec::new();
        let mut parts = body[..end].split(';').enumerate().peekable();
        while let Some((i, part)) = parts.next() {
            let Some((at, n)) = find_key(part) else {
                if i == 0 {
                    common_prefix = self.cite_text(part);
                } else if parts.peek().is_none() {
                    common_suffix = self.nested_inlines(part);
                } else {
                    return None;
                }
                continue;
            };
            let mode = if citations.is_empty() {
                first_mode
            } else {
                CitationMode::NormalCitation
            };
            let mut c = citation(&part[at + 1..at + 1 + n], mode);
            c.prefix = self.cite_text(&part[..at]);
            trim_inlines(&mut c.prefix);
            c.suffix = self.nested_inlines(&part[at + 1 + n..]);
            citations.push(c);
        }
        let last = citations.last_mut()?;
        last.suffix.extend(common_suffix);
        for c in citations
            .iter_mut()
            .filter(|c| c.mode == CitationMode::AuthorInText)
        {
            trim_inlines(&mut c.suffix);
        }
        let first = &mut citations[0];
        common_prefix.append(&mut first.prefix);
        first.prefix = common_prefix;
        self.inline.pre = Pre::Anything;
        Some((len, Inline::Cite(citations, builder::text(&s[..len]))))
    }

    fn cite_text(&mut self, text: &str) -> Vec<Inline> {
        let mut content = self.nested_inlines(text);
        trim_inlines(&mut content);
        content
    }
}

/// Position of `@key` in part of a citation, and the length of the key.
fn find_key(s: &str) -> Option<(usize, usize)> {
    s.match_indices('@').find_map(|(at, _)| {
        let key = &s[at + 1..];
        let valid = |c: char| is_alnum(c) || "-.:?!`'/*@+|(){}<>&_^$#%~".contains(c);
        let n = key.find(|c| !valid(c)).unwrap_or(key.len());
        (n > 0).then_some((at, n))
    })
}
