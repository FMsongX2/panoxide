//! Differences between KDE's definition files and the ones pandoc uses,
//! found by comparing highlighted output. Not applied to files given with
//! `--syntax-definition`.

use crate::definition::Element;

/// A Haskell character literal: one character or an escape between quotes.
const HASKELL_CHAR: &str = r"'(?:[^\\]|\\(?:'|[^']+))'";

pub fn adjust(short: &str, highlighting: &mut Element) {
    match short {
        // PHP code need not start with `<?php`.
        "php" => {
            if let Some(start) = highlighting.context("start") {
                start.attrs.set("fallthroughContext", "phpsource");
            }
        }
        // A lone quote does not start a character literal.
        "haskell" | "hamlet" | "purescript" | "literatehaskell" => {
            highlighting.each_rule(&mut |r| {
                if r.name == "DetectChar" && r.attrs.get("char") == Some("'") && r.attrs.get("context") == Some("char")
                {
                    r.name = "RegExpr".into();
                    r.attrs.set("String", HASKELL_CHAR);
                    r.attrs.set("context", "#stay");
                }
            });
        }
        _ => {}
    }
}

impl Element {
    fn child(&mut self, name: &str) -> Option<&mut Element> {
        self.children.iter_mut().find(|c| c.name == name)
    }

    fn context(&mut self, name: &str) -> Option<&mut Element> {
        self.child("contexts")?.children.iter_mut().find(|c| c.attrs.get("name") == Some(name))
    }

    fn each_rule(&mut self, f: &mut dyn FnMut(&mut Element)) {
        let contexts = self.child("contexts").into_iter().flat_map(|c| &mut c.children);
        contexts.flat_map(|c| &mut c.children).for_each(f);
    }
}
