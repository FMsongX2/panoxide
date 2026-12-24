//! Normalization of reference labels.

use crate::char_data::FOLD;
use panoxide_core::chars::{is_space, push_lowercase};

/// Normalizes a reference label: collapses white space and folds case.
pub fn normalize_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    for (i, word) in label.split(is_space).filter(|w| !w.is_empty()).enumerate() {
        if i > 0 {
            out.push(' ');
        }
        for c in word.chars() {
            if c.is_ascii() {
                out.push(c.to_ascii_lowercase());
            } else if let Ok(i) = FOLD.binary_search_by_key(&c, |f| f.0) {
                out.push_str(FOLD[i].1);
            } else {
                push_lowercase(c, &mut out);
            }
        }
    }
    out
}
