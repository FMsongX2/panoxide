use super::read_org;
use panoxide_core::ast::*;
use panoxide_core::util::{blocks_to_inlines, stringify};
use panoxide_core::{ext, Env, Input, ReaderOptions};

fn read(text: &str) -> Vec<Block> {
    let opts = ReaderOptions {
        extensions: ext::default_extensions("org"),
        ..ReaderOptions::default()
    };
    read_org(&Input::Text(text.into()), &opts, &mut Env::default())
        .unwrap()
        .blocks
}

fn text(blocks: &[Block]) -> String {
    stringify(&blocks_to_inlines(blocks, &[Inline::Space]))
}

#[test]
fn one_paragraph_makes_all_items_loose() {
    let items = |s| match read(s).remove(0) {
        Block::BulletList(items) => items,
        b => panic!("not a list: {b:?}"),
    };
    let loose = |items: Vec<Vec<Block>>| {
        items
            .iter()
            .filter(|i| matches!(i[0], Block::Para(_)))
            .count()
    };
    assert_eq!(loose(items("- a\n- b\n")), 0);
    assert_eq!(loose(items("- a\n\n- b\n")), 2);
    assert_eq!(loose(items("- a\n  - x\n- b\n")), 0);
}

#[test]
fn unknown_notes_stay_text() {
    assert_eq!(
        read("a[fn:x]b\n"),
        vec![Block::Para(vec![Inline::Str("a[fn:x]b".into())])]
    );
}

#[test]
fn notes_may_be_defined_later() {
    let Block::Para(content) = &read("a[fn:x]\n\n[fn:x] b\n")[0] else {
        panic!()
    };
    assert_eq!(
        content[1],
        Inline::Note(vec![Block::Para(vec![Inline::Str("b".into())])])
    );
}

#[test]
fn macros_that_use_themselves_end() {
    read("#+macro: a {{{a}}}{{{a}}}\n{{{a}}}\n");
}

#[test]
fn selected_trees_keep_their_parents() {
    let blocks =
        read("#+select_tags: x\nintro\n* a\n** b :x:\nc\n** d\n* e\n#+options: tags:nil\n");
    let titles: Vec<String> = blocks
        .iter()
        .map(|b| text(std::slice::from_ref(b)))
        .collect();
    assert_eq!(titles, ["a", "b", "c"]);
}

#[test]
fn unclosed_markup_takes_linear_time() {
    // Would run for hours if every marker were tried in all combinations.
    for unit in [" *a", " *a /b _c", " \"a", " =a", "[fn::a "] {
        read(&unit.repeat(3000));
    }
}
