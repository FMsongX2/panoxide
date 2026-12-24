//! Expected outputs were produced with pandoc.

use panoxide_core::ast::Attr;
use panoxide_highlight::*;
use std::path::Path;

fn attr(id: &str, classes: &[&str], pairs: &[(&str, &str)]) -> Attr {
    Attr(
        id.into(),
        classes.iter().map(|c| c.to_string()).collect(),
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    )
}

#[test]
fn custom_definition() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    add_syntax_definition(&data.join("pano-test.xml")).unwrap();
    let code = include_str!("data/pano-test.pano").trim_end();
    let expected = include_str!("data/pano-test.html").trim_end();
    for class in ["pano", "Pano Test", "panotest"] {
        let html = format(Target::HtmlBlock, &attr("x", &[class], &[]), code, "").unwrap();
        assert_eq!(html.replace(&format!("sourceCode {class}\"><code"), "sourceCode pano\"><code"), expected);
    }
}

#[test]
fn numbered_html_block() {
    let a = attr("a", &["rust", "numberLines"], &[("startFrom", "0x10")]);
    assert_eq!(
        format(Target::HtmlBlock, &a, "// a & b\nlet x = 'c';\n", "p-").unwrap(),
        "<div class=\"sourceCode\" id=\"p-a\" data-startFrom=\"0x10\"><pre class=\"sourceCode numberSource rust \
         numberLines\"><code class=\"sourceCode rust\" style=\"counter-reset: source-line 15;\"><span id=\"p-a-16\">\
         <a href=\"#p-a-16\" aria-label=\"16\"></a><span class=\"co\">// a &amp; b</span></span>\n\
         <span id=\"p-a-17\"><a href=\"#p-a-17\" aria-label=\"17\"></a><span class=\"kw\">let</span> x \
         <span class=\"op\">=</span> <span class=\"ch\">&#39;c&#39;</span><span class=\"op\">;</span></span>\
         </code></pre></div>"
    );
}

#[test]
fn latex_and_context_markup() {
    let a = attr("", &["rust"], &[]);
    assert_eq!(
        format(Target::LatexInline, &a, "a  | \"$x_1\\n\"", "").unwrap(),
        "\\VERB|\\NormalTok{a  }\\OperatorTok{\\VerbBar{}} \\StringTok{\"$x\\_1}\\SpecialCharTok{\\textbackslash{}n}\\StringTok{\"}|"
    );
    assert_eq!(
        format(Target::ContextBlock, &a, "let  \"a  b\"", "").unwrap(),
        "\\starthighlighting\n/BTEX\\KeywordTok{let}/ETEX  /BTEX\\StringTok{\"a { }b\"}/ETEX\n\\stophighlighting"
    );
}

#[test]
fn unknown_classes() {
    let a = attr("", &["no-such-language"], &[]);
    assert_eq!(format(Target::HtmlBlock, &a, "x", ""), None);
    assert_eq!(
        format(Target::LatexBlock, &a, "x", "").unwrap(),
        "\\begin{Shaded}\n\\begin{Highlighting}[]\n\\NormalTok{x}\n\\end{Highlighting}\n\\end{Shaded}"
    );
    assert_eq!(syntax_for("no-such-language"), None);
}

#[test]
fn language_lookup() {
    assert_eq!(languages().iter().filter(|l| *l != "panotest").count(), 194);
    for (class, name) in [("hs", "Haskell"), ("C++", "C++"), ("HTM", "Django HTML Template"), ("m", "Matlab")] {
        assert_eq!(syntax_for(class).as_deref(), Some(name), "{class}");
    }
    // Short names are not syntax names.
    assert_eq!(syntax_for("rmarkdown"), None);
}

#[test]
fn styles() {
    for name in style_names() {
        let s = style(name).unwrap();
        assert!(style_to_json(&s).starts_with("{\n    \"text-color\": "));
        assert_eq!(style(&name.to_uppercase()), Ok(s));
    }
    let s = style("tango").unwrap();
    assert!(style_to_latex(&s).contains("\\definecolor{shadecolor}{RGB}{248,248,248}"));
    assert!(style_to_css(&s).contains("\ncode span.al { color: #ef2929; } /* Alert */\n"));
    assert_eq!(style("nope"), Err("Unknown highlight-style nope".into()));
}

#[test]
fn missing_definitions_are_reported_once() {
    // Runs in its own process, because the directory is a global setting.
    if std::env::var_os("PANOXIDE_TEST_CHILD").is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "missing_definitions_are_reported_once"])
            .env("PANOXIDE_TEST_CHILD", "1")
            .env("PANOXIDE_SYNTAX_DIR", "/nonexistent")
            .status();
        assert!(status.unwrap().success());
        return;
    }
    // TypeScript is bundled, but includes JavaScript, which is not.
    for class in ["python", "py", "typescript"] {
        let a = attr("", &[class], &[]);
        assert_eq!(try_format(Target::HtmlBlock, &a, "x", ""), Ok(None));
        assert_eq!(tokenize(&a, "x"), None);
    }
    assert!(tokenize(&attr("", &["rust"], &[]), "x").is_some());
    assert_eq!(take_missing_languages(), ["javascript", "python"]);
    assert!(take_missing_languages().is_empty());
}
