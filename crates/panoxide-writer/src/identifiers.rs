//! Identifiers for formats that restrict them.

use panoxide_core::ast::{Attr, Block, Inline, Pandoc, Row, TableBody, TableFoot, TableHead, Target};
use panoxide_core::util::is_alpha;
use panoxide_core::walk::{walk_doc, Visitor};

/// Puts `id_` before identifiers that do not start with a letter, as XML
/// requires, and adjusts internal links.
pub fn make_identifiers_valid(doc: &mut Pandoc) {
    walk_doc(&mut Valid, doc);
}

struct Valid;

fn needs_prefix(id: &str) -> bool {
    id.starts_with(|c| !is_alpha(c))
}

fn fix(attr: &mut Attr) {
    if needs_prefix(&attr.0) {
        attr.0.insert_str(0, "id_");
    }
}

fn fix_rows(rows: &mut [Row]) {
    for Row(attr, cells) in rows {
        fix(attr);
        cells.iter_mut().for_each(|c| fix(&mut c.0));
    }
}

impl Visitor for Valid {
    fn block(&mut self, b: &mut Block) {
        match b {
            Block::Header(_, a, _) | Block::Div(a, _) | Block::CodeBlock(a, _) | Block::Figure(a, ..) => fix(a),
            Block::Table(a, _, _, TableHead(head, rows), bodies, TableFoot(foot, foot_rows)) => {
                fix(a);
                fix(head);
                fix_rows(rows);
                for TableBody(a, _, head, rows) in bodies {
                    fix(a);
                    fix_rows(head);
                    fix_rows(rows);
                }
                fix(foot);
                fix_rows(foot_rows);
            }
            _ => {}
        }
    }

    fn inline(&mut self, i: &mut Inline) {
        if let Inline::Span(a, _) | Inline::Code(a, _) | Inline::Image(a, ..) | Inline::Link(a, ..) = i {
            fix(a);
        }
        if let Inline::Link(_, _, Target(url, _)) = i {
            if url.strip_prefix('#').is_some_and(needs_prefix) {
                url.insert_str(1, "id_");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes() {
        let link = |url: &str| Inline::Link(Attr::default(), vec![], Target(url.into(), String::new()));
        let span = |id: &str| Inline::Span(Attr(id.into(), vec![], vec![]), vec![]);
        let mut doc = Pandoc::new(
            Default::default(),
            vec![Block::Para(vec![link("#1"), link("#é"), link("#"), link("a#1"), span("_a"), span("")])],
        );
        make_identifiers_valid(&mut doc);
        let want = vec![link("#id_1"), link("#é"), link("#"), link("a#1"), span("id__a"), span("")];
        assert_eq!(doc.blocks, vec![Block::Para(want)]);
    }
}
