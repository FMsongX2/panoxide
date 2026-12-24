//! `--ipynb-output`: which representation of each cell output is kept.

use panoxide_core::ast::*;
use panoxide_core::walk::map_blocks;

/// Reduces notebook outputs for the writer `to` (a format name without
/// extensions) and strips terminal colours from the text that is kept. `mode` is the value of `--ipynb-output`: `all`, `none` or `best`.
/// Runs after filters, on documents read from `ipynb`.
pub fn filter_output(doc: &mut Pandoc, mode: &str, to: &str) {
    if mode == "all" || (mode == "best" && to == "ipynb") {
        return;
    }
    map_blocks(doc, |b| {
        let Block::Div(Attr(_, classes, _), blocks) = b else { return };
        if !classes.iter().any(|c| c == "output") {
            return;
        }
        let best = if mode == "none" { None } else { (0..blocks.len()).min_by_key(|&i| rank(&blocks[i], to)) };
        *blocks = best.map(|i| blocks.swap_remove(i)).into_iter().collect();
        if let [Block::CodeBlock(_, text)] = &mut blocks[..] {
            strip_colours(text);
        }
    });
}

/// Removes everything from `ESC [` up to the next `m`, or to the end.
fn strip_colours(text: &mut String) {
    const START: &str = "\u{1b}[";
    if !text.contains(START) {
        return;
    }
    let mut parts = text.split(START);
    let mut out = parts.next().unwrap_or("").to_string();
    for part in parts {
        if let Some((_, rest)) = part.split_once('m') {
            out.push_str(rest);
        }
    }
    *text = out;
}

fn rank(b: &Block, to: &str) -> u8 {
    match b {
        Block::RawBlock(f, _) => match f.as_str() {
            f if f == to => 0,
            "html" if matches!(to, "html4" | "html5" | "s5" | "slidy" | "slideous" | "dzslides" | "revealjs") => 0,
            "latex" if to == "beamer" => 0,
            "html" | "latex" if to == "markdown" => 2,
            _ => 3,
        },
        Block::Para(i) if matches!(i[..], [Inline::Image(..)]) => 1,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(mode: &str, to: &str) -> Vec<Block> {
        let raw = |f: &str| Block::RawBlock(f.into(), "x".into());
        let image = Inline::Image(Attr::empty(), vec![], Target("a.png".into(), "".into()));
        let blocks = vec![raw("html"), raw("latex"), Block::Para(vec![image]), Block::Para(vec![])];
        let output = Block::Div(Attr("".into(), vec!["output".into()], vec![]), blocks);
        let mut doc = Pandoc::new(Meta::new(), vec![output]);
        filter_output(&mut doc, mode, to);
        match doc.blocks.pop() {
            Some(Block::Div(_, blocks)) => blocks,
            b => panic!("{b:?}"),
        }
    }

    #[test]
    fn colours_are_stripped() {
        let mut s = "a\u{1b}[1;31mb\u{1b}[0mc\u{1b}[2K".to_string();
        strip_colours(&mut s);
        assert_eq!(s, "abc");
    }

    #[test]
    fn best_depends_on_the_writer() {
        let format = |b: &[Block]| match b {
            [Block::RawBlock(f, _)] => f.as_str().to_string(),
            [Block::Para(i)] => format!("para {}", i.len()),
            b => panic!("{b:?}"),
        };
        assert_eq!(format(&kept("best", "html5")), "html");
        assert_eq!(format(&kept("best", "beamer")), "latex");
        assert_eq!(format(&kept("best", "docx")), "para 1");
        assert_eq!(kept("best", "ipynb").len(), 4);
        assert_eq!(kept("all", "html").len(), 4);
        assert_eq!(kept("none", "html").len(), 0);
    }
}
