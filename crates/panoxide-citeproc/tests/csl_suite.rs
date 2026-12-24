//! Runs the CSL test suite as distributed with the Haskell citeproc package.
//!
//! The tests are not part of this repository. To run them, unpack
//! https://hackage.haskell.org/package/citeproc-0.14.1/citeproc-0.14.1.tar.gz
//! into `target/upstream/`. A test that citeproc itself is known to fail has an
//! `.expected` file with citeproc's output, which must then be matched exactly.

use panoxide_bib::csljson::{render_csl_json, CslJson};
use panoxide_bib::model::{json_int, reference_from_json, Reference};
use panoxide_bib::unicode::fold_case;
use panoxide_citeproc::locale::merge_locales;
use panoxide_citeproc::style::parse_style;
use panoxide_citeproc::types::*;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

type Markup = CslJson;

fn sections(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut cur: Option<(String, Vec<&str>)> = None;
    for line in text.trim_start_matches('\u{feff}').split('\n') {
        match &mut cur {
            None if line.starts_with(">>==") => {
                let name = line.chars().filter(|c| c.is_alphabetic() || *c == '-').collect::<String>();
                cur = Some((name.to_lowercase(), Vec::new()));
            }
            Some(_) if line.starts_with("<<==") => {
                let (name, lines) = cur.take().unwrap();
                out.insert(name, lines.join("\n"));
            }
            Some((_, lines)) => lines.push(line),
            None => {}
        }
    }
    out
}

fn markup(v: Option<&Value>) -> Option<Markup> {
    let s = v?.as_str()?;
    Some(panoxide_bib::markup::parse_csl_json(&Default::default(), None, s))
}

fn as_text(v: &Value) -> Option<String> {
    v.as_str().map(String::from).or_else(|| Some(json_int(v)?.to_string()))
}

fn item(v: &Value) -> CitationItem<Markup> {
    let flag = |k: &str| v.get(k) == Some(&Value::Bool(true));
    let type_ = match v.get("type").and_then(Value::as_str) {
        Some("author-only") => CitationItemType::AuthorOnly,
        Some("suppress-author") => CitationItemType::SuppressAuthor,
        Some(_) => CitationItemType::NormalCite,
        None if flag("suppress-author") => CitationItemType::SuppressAuthor,
        None if flag("author-only") => CitationItemType::AuthorOnly,
        None => CitationItemType::NormalCite,
    };
    CitationItem {
        label: v.get("label").and_then(Value::as_str).map(Into::into),
        locator: v.get("locator").and_then(as_text),
        type_,
        prefix: markup(v.get("prefix")),
        suffix: markup(v.get("suffix")),
        data: v.get("itemData").map(|d| reference_from_json(d).unwrap()),
        ..CitationItem::new(&as_text(&v["id"]).unwrap())
    }
}

fn items(v: &Value) -> Vec<CitationItem<Markup>> {
    v.as_array().expect("citation items").iter().map(item).collect()
}

fn citation(v: &Value) -> Citation<Markup> {
    let (o, note) = match v {
        Value::Array(a) if a.first().is_some_and(|c| c.get("citationItems").is_some()) => {
            (&a[0], a[0].pointer("/properties/noteIndex").and_then(json_int))
        }
        Value::Array(_) => return Citation::new(items(v)),
        _ => (v, v.get("citationNoteNumber").and_then(json_int)),
    };
    Citation {
        id: o.get("citationID").and_then(as_text),
        reset_position: o.get("citationResetPosition") == Some(&Value::Bool(true)),
        note_number: note,
        prefix: markup(o.get("citationPrefix")),
        suffix: markup(o.get("citationSuffix")),
        ..Citation::new(items(&o["citationItems"]))
    }
}

fn citations(v: &Value) -> Vec<Citation<Markup>> {
    v.as_array().expect("citations").iter().map(citation).collect()
}

/// Later citations replace earlier ones with the same id.
fn remove_replaced(cs: Vec<Citation<Markup>>) -> Vec<Citation<Markup>> {
    let mut seen = HashSet::new();
    let mut out: Vec<_> =
        cs.into_iter().rev().filter(|c| c.id.is_none() || seen.insert(c.id.clone())).collect();
    out.reverse();
    out
}

/// Drops the `>>[0]` and `..[1]` markers.
fn remove_citation_numbers(s: &str) -> String {
    let marker = |c: char| matches!(c, '>' | '.' | '[' | ']') || c.is_ascii_digit();
    let lines = s.strip_suffix('\n').unwrap_or(s).split('\n');
    lines.map(|l| l.trim_start_matches(marker).trim_start_matches(' ')).collect::<Vec<_>>().join("\n")
}

fn cases(root: &Path) -> Vec<PathBuf> {
    let list = |dir: &str| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(root.join(dir))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "txt"))
            .collect();
        v.sort();
        v
    };
    let overrides = list("overrides");
    let mut out: Vec<PathBuf> = list("csl")
        .into_iter()
        .map(|p| overrides.iter().find(|o| o.file_name() == p.file_name()).cloned().unwrap_or(p))
        .collect();
    out.extend(list("extra"));
    out
}

fn run(path: &Path) -> (String, String) {
    let s = sections(&std::fs::read_to_string(path).unwrap());
    let json = |k: &str| s.get(k).map(|t| serde_json::from_str::<Value>(t).unwrap_or_else(|e| panic!("{k}: {e}")));
    let mode = s["mode"].as_str();
    let refs: Vec<Reference<Markup>> =
        json("input").unwrap().as_array().unwrap().iter().map(|r| reference_from_json(r).unwrap()).collect();
    let mut style = parse_style::<String>(&s["csl"], |_| Err("no parent".into())).unwrap();
    style.abbreviations = json("abbreviations").map(|a| {
        let fold = |v: &Value| -> HashMap<String, String> {
            v.as_object().unwrap().iter().map(|(k, v)| (fold_case(k), v.as_str().unwrap().into())).collect()
        };
        a["default"].as_object().unwrap().iter().map(|(k, v)| (fold_case(k), fold(v))).collect()
    });
    let opts = json("options").unwrap_or_default();
    let opts = CiteprocOptions {
        link_citations: opts["linkCitations"] == true,
        link_bibliography: opts["linkBibliography"] == true,
    };
    let explicit = json("citations").map(|v| remove_replaced(citations(&v)));
    let numbered = explicit.is_some();
    let cites = explicit.or_else(|| json("citation-items").map(|v| citations(&v))).unwrap_or_else(|| {
        let mut seen = HashSet::new();
        let ids = refs.iter().map(|r| &r.id).filter(|id| seen.insert(*id)).map(|id| CitationItem::new(id));
        if mode == "citation" {
            vec![Citation::new(ids.collect())]
        } else {
            ids.map(|i| Citation::new(vec![i])).collect()
        }
    });
    let quotes = merge_locales(None, &style).quotes();
    let result = panoxide_citeproc::citeproc(opts, &style, None, refs, &cites);
    let render = |x: &Markup| match render_csl_json(true, &quotes, x) {
        t if t.is_empty() => "[CSL STYLE ERROR: reference with no printed form.]".into(),
        t => t,
    };
    let actual: Vec<String> = if mode == "citation" {
        result.citations.iter().map(render).collect()
    } else {
        let entry = |t: String| {
            if t.starts_with("<div") {
                format!("  <div class=\"csl-entry\">\n    {t}\n  </div>")
            } else if t.ends_with("</div>") {
                format!("  <div class=\"csl-entry\">{t}\n  </div>")
            } else {
                format!("  <div class=\"csl-entry\">{t}</div>")
            }
        };
        std::iter::once("<div class=\"csl-bib-body\">".into())
            .chain(result.bibliography.iter().map(|(_, x)| entry(render(x))))
            .chain(["</div>".into()])
            .collect()
    };
    let expected = &s["result"];
    let expected =
        if mode == "citation" && numbered { remove_citation_numbers(expected) } else { expected.clone() };
    (actual.join("\n"), expected)
}

#[test]
fn csl_test_suite() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/upstream/citeproc-0.14.1/test");
    if !root.exists() {
        eprintln!("skipped: {} not found", root.display());
        return;
    }
    let filter = std::env::var("CSL_TEST").unwrap_or_default();
    let (mut passed, mut known, mut wrong) = (0, 0, Vec::new());
    for path in cases(&root) {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        if !name.contains(&filter) {
            continue;
        }
        let known_output = std::fs::read_to_string(path.with_extension("expected")).ok();
        match std::panic::catch_unwind(|| run(&path)) {
            Ok((actual, expected)) if known_output.is_none() && actual == expected => passed += 1,
            Ok((actual, _)) if known_output.as_ref().is_some_and(|k| k.trim_end_matches('\n') == actual) => known += 1,
            Ok((actual, expected)) => {
                let expected = known_output.unwrap_or(expected);
                wrong.push(format!("{name}\n--- expected\n{expected}\n--- actual\n{actual}\n"));
            }
            Err(_) => wrong.push(format!("{name}: panicked")),
        }
    }
    eprintln!("passed {passed}, failing exactly like citeproc {known}, wrong {}", wrong.len());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
