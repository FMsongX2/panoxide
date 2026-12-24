//! Reference links and their definitions.

use crate::attributes::{breakable_attributes, markdown_attributes};
use crate::writer::Writer;
use panoxide_core::ast::{Attr, Target};
use panoxide_core::ext::{ATTRIBUTES, LINK_ATTRIBUTES};
use panoxide_core::{Result, WrapOption};
use panoxide_layout::{cr, literal, nest, space, vcat, Doc};
use std::collections::HashMap;

#[derive(Default)]
pub struct References {
    /// Definitions not written yet.
    pub pending: Vec<(String, Attr, Target)>,
    /// Labels by the targets of these definitions.
    current: HashMap<String, String>,
    /// First target of every label used in the document, by the label in lowercase.
    labels: HashMap<String, String>,
    /// Number of numeric labels used so far.
    numbered: usize,
    /// The number of the label first given to a text (in lowercase) and target,
    /// 0 if that was the text itself.
    known: HashMap<(String, String), usize>,
}

impl References {
    /// The label for a link target: that of an equal target, else the link
    /// text if it is still free, else a number.
    pub fn label(&mut self, text: &str, attr: &Attr, target: &Target) -> String {
        let key = format!("{}\n{}\n{}", target.0, target.1, markdown_attributes("", attr));
        if let Some(label) = self.current.get(&key) {
            return label.clone();
        }
        let known = (text.to_lowercase(), key.clone());
        if let Some(&n) = self.known.get(&known) {
            // Defined in an earlier section.
            let label = if n == 0 { text.to_string() } else { format!("{text}{n}") };
            self.current.insert(key, label.clone());
            self.pending.push((label.clone(), attr.clone(), target.clone()));
            return label;
        }
        let inner = text.strip_prefix('[').and_then(|t| t.strip_suffix(']')).unwrap_or(text);
        let usable = !text.is_empty() && !inner.contains(['[', ']']);
        let label = if usable && self.labels.get(&inner.to_lowercase()).is_none_or(|t| *t == key) {
            self.labels.insert(inner.to_lowercase(), key.clone());
            self.known.insert(known, 0);
            text.to_string()
        } else {
            loop {
                self.numbered += 1;
                let label = self.numbered.to_string();
                if !self.labels.contains_key(&label) {
                    self.known.insert(known, self.numbered);
                    break label;
                }
            }
        };
        self.current.insert(key, label.clone());
        self.pending.push((label.clone(), attr.clone(), target.clone()));
        label
    }
}

impl Writer<'_> {
    pub fn link_definitions(&mut self) -> Result<Doc> {
        let prefix = &self.opts.identifier_prefix;
        let refs = &mut self.references;
        refs.current.clear();
        let definitions = std::mem::take(&mut refs.pending);
        Ok(vcat(definitions.into_iter().map(|(label, attr, Target(url, title))| {
            let mut out = literal(&format!("[{label}]:"));
            if !(url.is_empty() && title.is_empty()) {
                // The address only goes on a new line if the label fills the line.
                let full = self.opts.wrap == WrapOption::Auto && 2 + out.offset() >= self.opts.columns;
                let address = literal(&link_address(&url));
                out += if full { nest(2, cr() + address) } else { literal(" ") + address };
            }
            if !title.is_empty() {
                out += nest(2, space() + literal(&format!("\"{title}\"")));
            }
            if (self.opts.has(LINK_ATTRIBUTES) || self.opts.has(ATTRIBUTES)) && !attr.is_empty() {
                out += space() + breakable_attributes(prefix, &attr);
            }
            nest(2, out)
        })))
    }
}

/// An address, in angle brackets if it contains spaces.
pub fn link_address(url: &str) -> std::borrow::Cow<'_, str> {
    if url.contains(char::is_whitespace) {
        format!("<{url}>").into()
    } else {
        url.into()
    }
}
