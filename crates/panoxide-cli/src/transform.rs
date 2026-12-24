//! Changes to the document between reader and writer.

use panoxide_ast::*;
use panoxide_core::util::stringify;
use panoxide_core::walk::{map_blocks, map_inlines, walk_doc, walk_inline, Visitor};
use panoxide_layout::char_width;

/// `--shift-heading-level-by`: headings shifted out of range become the title
/// (a level-1 heading at the start, shifted by -1) or paragraphs.
pub fn shift_headings(doc: &mut Pandoc, by: i64) {
    if by == 0 {
        return;
    }
    if by == -1 {
        // Some readers wrap sections in divs.
        let section = |a: &Attr| a.1.iter().any(|c| c == "section");
        let blocks = match doc.blocks.first_mut() {
            Some(Block::Div(a, inner)) if section(a) => inner,
            _ => &mut doc.blocks,
        };
        if matches!(blocks.first(), Some(Block::Header(1, ..))) {
            if let Block::Header(_, _, title) = blocks.remove(0) {
                doc.meta.insert("title".into(), MetaValue::MetaInlines(title));
            }
        }
    }
    map_blocks(doc, |b| {
        if let Block::Header(level, _, text) = b {
            *level += by;
            if *level < 1 {
                *b = Block::Para(std::mem::take(text));
            }
        }
    });
}

/// The `east_asian_line_breaks` extension: line breaks between wide characters disappear.
pub fn join_east_asian_lines(doc: &mut Pandoc) {
    struct Joiner;
    impl Visitor for Joiner {
        fn inlines(&mut self, v: &mut Vec<Inline>) {
            v.iter_mut().for_each(|i| walk_inline(self, i));
            let wide = |c: Option<char>| c.is_some_and(|c| char_width(c) == 2);
            // Raw content does not count as text.
            let first = |i: &Inline| stringify(std::slice::from_ref(i)).chars().next();
            let last = |i: &Inline| stringify(std::slice::from_ref(i)).chars().next_back();
            let mut dropped = Vec::new();
            for i in 1..v.len().saturating_sub(1) {
                if v[i] == Inline::SoftBreak && wide(last(&v[i - 1])) && wide(first(&v[i + 1])) {
                    dropped.push(i);
                }
            }
            let mut dropped = dropped.into_iter().peekable();
            let mut at = 0;
            v.retain(|_| {
                at += 1;
                dropped.next_if_eq(&(at - 1)).is_none()
            });
        }
    }
    walk_doc(&mut Joiner, doc);
}

/// `--strip-comments` for readers that keep HTML comments as raw HTML.
pub fn strip_comments(doc: &mut Pandoc) {
    let strip = |f: &str, s: &mut String| {
        if !f.eq_ignore_ascii_case("html") || !s.contains("<!--") {
            return;
        }
        let mut out = String::with_capacity(s.len());
        let mut rest = s.as_str();
        while let Some(i) = rest.find("<!--") {
            out.push_str(&rest[..i]);
            match rest[i..].find("-->") {
                Some(n) => rest = &rest[i + n + 3..],
                None => break,
            }
        }
        out.push_str(rest);
        *s = out;
    };
    map_inlines(doc, |i| {
        if let Inline::RawInline(f, s) = i {
            strip(f, s);
        }
    });
    map_blocks(doc, |b| {
        if let Block::RawBlock(f, s) = b {
            strip(f, s);
        }
    });
}

/// `--file-scope`: makes the identifiers of a file unique by prefixing them
/// with its name, and turns links to other input files into internal links.
pub fn scope_identifiers(doc: &mut Pandoc, file: &str, files: &[String]) {
    let identifier = |path: &str| {
        let mut out = String::new();
        for (i, part) in path.split('/').enumerate() {
            out.push_str(if i > 0 { "__" } else { "" });
            out.extend(part.chars().map(|c| if c.is_whitespace() { '-' } else { c }));
        }
        out
    };
    let prefix = identifier(file);
    let scope = |a: &mut Attr| {
        if !a.0.is_empty() {
            a.0 = format!("{prefix}__{}", a.0);
        }
    };
    map_blocks(doc, |b| match b {
        Block::CodeBlock(a, _)
        | Block::Header(_, a, _)
        | Block::Table(a, ..)
        | Block::Figure(a, ..)
        | Block::Div(a, _) => scope(a),
        _ => {}
    });
    map_inlines(doc, |i| match i {
        Inline::Link(a, _, target) => {
            scope(a);
            let (path, fragment) = target.0.split_once('#').map_or((target.0.as_str(), None), |(p, f)| (p, Some(f)));
            let to = if path.is_empty() && fragment.is_some() {
                Some(prefix.clone())
            } else {
                files.iter().find(|f| *f == path).map(|f| identifier(f))
            };
            if let Some(to) = to {
                target.0 = match fragment {
                    Some(f) => format!("#{to}__{f}"),
                    None => format!("#{to}"),
                };
            }
        }
        Inline::Code(a, _) | Inline::Image(a, ..) | Inline::Span(a, _) => scope(a),
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t: &str) -> Inline {
        Inline::Str(t.into())
    }

    #[test]
    fn first_heading_becomes_the_title() {
        let h = |n, t| Block::Header(n, Attr::default(), vec![s(t)]);
        let mut d = Pandoc::new(Meta::new(), vec![h(1, "a"), h(2, "b"), h(1, "c")]);
        shift_headings(&mut d, -1);
        assert_eq!(d.meta.get("title"), Some(&MetaValue::MetaInlines(vec![s("a")])));
        assert_eq!(d.blocks, [h(1, "b"), Block::Para(vec![s("c")])]);
    }

    #[test]
    fn breaks_between_wide_characters_disappear() {
        let line = |v| Pandoc::new(Meta::new(), vec![Block::Para(v)]);
        let em = || Inline::Emph(vec![s("本")]);
        let mut d = line(vec![s("日"), Inline::SoftBreak, em(), Inline::SoftBreak, s("a")]);
        join_east_asian_lines(&mut d);
        assert_eq!(d, line(vec![s("日"), em(), Inline::SoftBreak, s("a")]));
    }
}
