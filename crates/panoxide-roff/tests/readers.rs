//! Documents whose structure is easy to get wrong. Expected values are what
//! pandoc 3.12.1 produces.

use panoxide_core::{ast::Pandoc, Env, Input, ReaderOptions, Result};
use serde_json::{json, Value};

type Reader = fn(&Input, &ReaderOptions, &mut Env) -> Result<Pandoc>;

fn blocks(read: Reader, text: &str) -> Value {
    let doc = read(&Input::Text(text.into()), &ReaderOptions::default(), &mut Env::default()).unwrap();
    serde_json::to_value(doc.blocks).unwrap()
}

fn fails(read: Reader, text: &str) -> bool {
    read(&Input::Text(text.into()), &ReaderOptions::default(), &mut Env::default()).is_err()
}

fn s(t: &str) -> Value {
    json!({"t": "Str", "c": t})
}

fn sp() -> Value {
    json!({"t": "Space"})
}

fn para(c: Value) -> Value {
    json!({"t": "Para", "c": c})
}

#[test]
fn man_previous_font_outlives_the_line() {
    let got = blocks(panoxide_roff::read_man, "\\fIa\\fR b\n\\fPc\n");
    let emph = |t: &str| json!({"t": "Emph", "c": [s(t)]});
    assert_eq!(got, json!([para(json!([emph("a"), sp(), s("b"), sp(), emph("c")]))]));
}

#[test]
fn man_tagged_paragraph_without_body_is_text() {
    let got = blocks(panoxide_roff::read_man, ".TP\nterm\n\n");
    assert_eq!(got, json!([para(json!([s("term")]))]));
}

#[test]
fn man_macro_arguments() {
    let got = blocks(panoxide_roff::read_man, ".de X\nsee \\\\$1\n..\n.X \"a b\"\n");
    assert_eq!(got, json!([para(json!([s("see"), sp(), s("a"), sp(), s("b")]))]));
}

#[test]
fn man_recursive_macros_end() {
    // What the result is does not matter as long as there is one.
    let text = ".de X\n.X\n.X\n..\n".to_string() + &".X\n".repeat(50);
    let _ = panoxide_roff::read_man(&Input::Text(text), &ReaderOptions::default(), &mut Env::default());
}

#[test]
fn mdoc_delimiters_stay_outside() {
    let got = blocks(panoxide_roff::read_mdoc, ".Op Fl a Ar b , .\n.Pq x .\n");
    let code = |class: &str, t: &str| json!({"t": "Code", "c": [["", [class], []], t]});
    assert_eq!(
        got,
        json!([para(json!([s("["), code("Fl", "-a"), sp(), code("variable", "b"), s(",.]"), sp(), s("(x).")]))])
    );
}

#[test]
fn mdoc_closing_macro_inside_enclosure_is_an_error() {
    assert!(fails(panoxide_roff::read_mdoc, ".Op a Oc b\n"));
}

#[test]
fn pod_brackets_need_blanks_to_nest() {
    let got = blocks(panoxide_roff::read_pod, "=pod\n\nB<< a > b >> B<<a>>\n");
    let strong = |c: Value| json!({"t": "Strong", "c": c});
    assert_eq!(
        got,
        json!([para(json!([
            strong(json!([s("a"), sp(), s(">"), sp(), s("b")])),
            sp(),
            strong(json!([s("<a")])),
            s(">")
        ]))])
    );
}

#[test]
fn pod_unclosed_codes_fail_quickly() {
    assert!(fails(panoxide_roff::read_pod, &format!("=pod\n\n{}\n", "B<< I< ".repeat(90))));
}

#[test]
fn pod_list_kind_can_change_late() {
    let got = blocks(panoxide_roff::read_pod, "=over\n\n=item *\n\na\n\n=item x\n\nb\n\n=back\n\n");
    let item = |t: &str, d: &str| json!([[{"t": "Span", "c": [["", [], []], [s(t)]]}], [[para(json!([s(d)]))]]]);
    assert_eq!(got, json!([{"t": "DefinitionList", "c": [item("*", "a"), item("x", "b")]}]));
}
