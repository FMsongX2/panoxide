//! Golden tests of doctemplates 0.12 (`test/*.test`): JSON context, template and
//! expected output, separated by lines containing a single period.
//! Copyright (C) 2009-2019 John MacFarlane. License: BSD-3-Clause.

use panoxide_template::{compile, Context, Val};
use std::path::Path;

fn render(path: &str, template: &str, json: &str) -> String {
    let Val::Map(ctx) = Val::from(&serde_json::from_str::<serde_json::Value>(json).unwrap()) else {
        panic!("context is not a map")
    };
    compile(path, template, None).unwrap().render(&ctx).render(None)
}

#[test]
fn golden() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/doctemplates");
    let mut failures = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "test") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let mut parts = text.splitn(3, "\n.\n");
        let (json, template, expected) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
        let actual = render(path.with_extension("txt").to_str().unwrap(), &format!("{template}\n"), json);
        if actual != expected {
            failures.push(format!("{}\n--- expected\n{expected}\n--- actual\n{actual}", path.display()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn errors_and_reflow() {
    for (template, position) in [
        ("$if(x$and$endif$", "(line 1, column 6)"),
        ("$foo/nope$", "(line 1, column 10)"),
        ("$foo/left a$", "(line 1, column 11)"),
    ] {
        let e = compile("", template, None).unwrap_err().to_string();
        assert!(e.contains(position), "{e}");
    }
    let t = compile("foo", "not breakable and$~$ this is breakable\nok? $foo$$~$", None).unwrap();
    let ctx: Context = [("foo", "42")].into_iter().collect();
    assert_eq!(t.render(&ctx).render(Some(10)), "not breakable and\nthis is\nbreakable\nok? 42");
}

#[test]
fn bundled_templates_compile() {
    for (name, text) in panoxide_template::TEMPLATE_FILES {
        if name.starts_with("default.") {
            compile(&format!("templates/{name}"), text, None).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
}
