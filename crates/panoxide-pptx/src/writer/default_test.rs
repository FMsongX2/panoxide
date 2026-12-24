use super::reference::{Archive, Reference};
use super::xml::parse;
use super::*;

/// A part named by a relationship of `source`.
fn resolve(source: &str, target: &str) -> String {
    let mut path: Vec<&str> = source.split('/').collect();
    path.pop();
    for step in target.split('/') {
        match step {
            ".." => {
                path.pop();
            }
            s => path.push(s),
        }
    }
    path.join("/")
}

#[test]
fn built_in_reference_is_complete() {
    let archive = default::reference();
    for (name, data) in &archive.0 {
        let root = parse(data).unwrap_or_else(|e| panic!("{name}: {e}"));
        let Some(source) = name.strip_suffix(".rels").map(|n| n.replace("_rels/", "")) else { continue };
        for r in root.elems() {
            let target = resolve(&source, r.attr("Target").unwrap());
            assert!(archive.get(&target).is_some(), "{name} points to {target}");
        }
    }
    let types = parse(archive.get("[Content_Types].xml").unwrap()).unwrap();
    let typed: Vec<&str> = types.elems().filter_map(|e| e.attr("PartName")).collect();
    for name in archive.names().filter(|n| n.ends_with(".xml") && !n.starts_with('[')) {
        assert!(typed.contains(&format!("/{name}").as_str()), "{name} has no content type");
    }
    let mut env = Env::default();
    let reference = Reference::load(None, Archive(archive.0), &mut env).unwrap();
    assert_eq!(reference.layouts.len(), 7);
}
