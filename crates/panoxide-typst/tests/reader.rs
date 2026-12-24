//! Documents whose evaluation or conversion is easy to get wrong. Expected
//! values are what pandoc 3.12.1 produces.

use panoxide_core::{Env, Error, Input, ReaderOptions};
use serde_json::{json, Value};

fn read(text: &str, opts: &ReaderOptions) -> Result<Value, Error> {
    let doc = panoxide_typst::read_typst(&Input::Text(text.into()), opts, &mut Env::default())?;
    Ok(serde_json::to_value(doc.blocks).unwrap())
}

fn blocks(text: &str) -> Value {
    read(text, &ReaderOptions::default()).unwrap()
}

fn s(t: &str) -> Value {
    json!({"t": "Str", "c": t})
}

fn para(c: Value) -> Value {
    json!({"t": "Para", "c": c})
}

#[test]
fn styles_are_split_at_paragraphs() {
    let strong = |t: &str| para(json!([{"t": "Strong", "c": [s(t)]}]));
    assert_eq!(blocks("#strong[a\n\nb]\n"), json!([strong("a"), strong("b")]));
}

#[test]
fn show_rules_and_closures() {
    let got = blocks("#let f(x, n: 2) = x * n\n#show \"ab\": it => [<#it>]\nab #f(\"x\", n: 3)\n");
    assert_eq!(got[0]["c"].as_array().unwrap().last(), Some(&s("xxx")));
}

#[test]
fn label_between_blocks_disappears() {
    assert_eq!(blocks("#line()\n\n<m>\n"), json!([{"t": "HorizontalRule"}]));
}

#[test]
fn first_input_of_a_name_counts() {
    let typst_inputs = vec![("k".to_string(), "1".to_string()), ("k".to_string(), "2".to_string())];
    let opts = ReaderOptions { typst_inputs, ..ReaderOptions::default() };
    assert_eq!(read("#sys.inputs.at(\"k\")\n", &opts).unwrap(), json!([para(json!([s("1")]))]));
}

#[test]
fn errors_are_reported() {
    assert!(matches!(read("#unknown\n", &ReaderOptions::default()), Err(Error::Parse(_))));
    assert!(matches!(read("#f(\n", &ReaderOptions::default()), Err(Error::Parse(_))));
}

#[test]
fn deep_nesting_does_not_overflow() {
    let _ = read(&format!("{}a{}", "#[".repeat(20_000), "]".repeat(20_000)), &ReaderOptions::default());
    let _ = read(&format!("${}a{}$", "(".repeat(20_000), ")".repeat(20_000)), &ReaderOptions::default());
}
