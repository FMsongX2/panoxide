//! The identifiers in use in a document.

use std::collections::HashMap;

/// Numbers tried before a repeated identifier is left as it is.
pub const MAX_NUMBER: usize = 60_000;

/// The identifiers in use in a document. Making one unique takes amortized
/// constant time, also when many are equal.
#[derive(Debug, Clone, Default)]
pub struct UsedIdentifiers(HashMap<String, Entry>);

#[derive(Debug, Clone, Copy, Default)]
struct Entry {
    used: bool,
    /// All identifiers with a number up to this one are in use.
    numbered: usize,
}

impl UsedIdentifiers {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.0.get(id).is_some_and(|e| e.used)
    }

    /// Records an identifier; false when it was in use.
    pub fn insert(&mut self, id: String) -> bool {
        !std::mem::replace(&mut self.0.entry(id).or_default().used, true)
    }

    /// Makes an identifier available again; false when it was not in use.
    pub fn remove(&mut self, id: &str) -> bool {
        let Some(entry) = self.0.get_mut(id).filter(|e| e.used) else { return false };
        entry.used = false;
        let stem = id.trim_end_matches(|c: char| c.is_ascii_digit());
        let number = id[stem.len()..].parse::<usize>().unwrap_or(0);
        let mut base = stem.chars();
        if number > 0 && base.next_back().is_some() {
            if let Some(e) = self.0.get_mut(base.as_str()) {
                e.numbered = e.numbered.min(number - 1);
            }
        }
        true
    }

    /// Makes `base` unique by appending `-1`, `-2`, ... and records it. Like
    /// pandoc, gives up after 60000 numbers and returns `base`.
    pub fn unique(&mut self, base: &str) -> String {
        self.unique_with(base, '-', MAX_NUMBER)
    }

    /// Like [`Self::unique`], with another separator before the number (always
    /// the same one for a document) and another limit.
    pub fn unique_with(&mut self, base: &str, separator: char, limit: usize) -> String {
        if self.insert(base.to_string()) {
            return base.to_string();
        }
        let mut n = self.0[base].numbered;
        let mut id = base.to_string();
        while n < limit {
            n += 1;
            let candidate = format!("{base}{separator}{n}");
            if self.insert(candidate.clone()) {
                id = candidate;
                break;
            }
        }
        if let Some(e) = self.0.get_mut(base) {
            e.numbered = n;
        }
        id
    }
}

impl FromIterator<String> for UsedIdentifiers {
    fn from_iter<I: IntoIterator<Item = String>>(ids: I) -> Self {
        UsedIdentifiers(ids.into_iter().map(|id| (id, Entry { used: true, numbered: 0 })).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_skip_identifiers_in_use() {
        let mut ids: UsedIdentifiers = ["a-2".to_string()].into_iter().collect();
        let got: Vec<_> = ["a", "a", "a", "a-2", "a-1", "a"].iter().map(|b| ids.unique(b)).collect();
        assert_eq!(got, ["a", "a-1", "a-3", "a-2-1", "a-1-1", "a-4"]);
    }

    #[test]
    fn removed_identifiers_are_given_out_again() {
        let mut ids = UsedIdentifiers::new();
        for _ in 0..5 {
            ids.unique("a");
        }
        assert!(ids.remove("a-2") && !ids.remove("a-2") && ids.remove("a"));
        assert!(!ids.contains("a"));
        let got: Vec<_> = (0..3).map(|_| ids.unique("a")).collect();
        assert_eq!(got, ["a", "a-2", "a-5"]);
    }

    #[test]
    fn numbers_run_out() {
        let mut ids = UsedIdentifiers::new();
        let last = (0..=MAX_NUMBER).map(|_| ids.unique("a")).last();
        assert_eq!(last.as_deref(), Some("a-60000"));
        assert_eq!(ids.unique("a"), "a");
    }
}
