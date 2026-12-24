//! Edge cases of the readers whose results are easy to get wrong.

use panoxide_core::ast::*;
use panoxide_core::{Env, Input, ReaderOptions, Result};
use panoxide_wiki::*;

type Reader = fn(&Input, &ReaderOptions, &mut Env) -> Result<Pandoc>;

fn blocks(read: Reader, text: &str) -> Vec<Block> {
    read(&Input::Text(text.into()), &ReaderOptions::default(), &mut Env::default()).unwrap().blocks
}

fn s(text: &str) -> Inline {
    Inline::Str(text.into())
}

#[test]
fn mediawiki_runs_of_quotes() {
    let nested = Inline::Strong(vec![Inline::Emph(vec![s("a")])]);
    assert_eq!(blocks(read_mediawiki, "'''''a'''''\n"), [Block::Para(vec![nested])]);
    let strong_first = Inline::Emph(vec![Inline::Strong(vec![s("a")]), Inline::Space, s("b")]);
    assert_eq!(blocks(read_mediawiki, "'''''a''' b''\n"), [Block::Para(vec![strong_first])]);
    assert_eq!(blocks(read_mediawiki, "'''''a\n"), [Block::Para(vec![s("'''''a")])]);
}

#[test]
fn mediawiki_ref_followed_by_text() {
    let note = Inline::Note(vec![Block::Plain(vec![s("a")])]);
    assert_eq!(blocks(read_mediawiki, "<ref>a</ref>b\n"), [Block::Para(vec![note, s("b")])]);
}

/// Markup that is never closed must neither fail nor take exponential time.
#[test]
fn unclosed_markup_is_text() {
    let readers: [(Reader, &str); 8] = [
        (read_mediawiki, "'''''a [[b| "),
        (read_dokuwiki, "**a //b __c "),
        (read_textile, "*a _b -c "),
        (read_jira, "*a _b {color:red} "),
        (read_tikiwiki, "__a ''b "),
        (read_twiki, "*a __b "),
        (read_creole, "**a //b "),
        (read_djot, "*a _b [c "),
    ];
    for (read, text) in readers {
        assert_eq!(blocks(read, &(text.repeat(60) + "\n")).len(), 1, "{text}");
    }
}

#[test]
fn mediawiki_template_ends_at_call_without_name() {
    // `{{!}}` is not a template of its own, so its braces close the outer one.
    let raw = Inline::RawInline("mediawiki".into(), "{{a {{!}}".into());
    let expected = vec![s("x"), Inline::Space, raw, Inline::Space, s("b}}")];
    assert_eq!(blocks(read_mediawiki, "x {{a {{!}} b}}\n"), [Block::Para(expected)]);
}

#[test]
fn mediawiki_multibyte_text_in_cells_and_templates() {
    let table = blocks(read_mediawiki, "{|\n|…–|第\n|{{é|–第}}…\n|}\n");
    assert!(matches!(table.as_slice(), [Block::Table(..)]), "{table:?}");
}
