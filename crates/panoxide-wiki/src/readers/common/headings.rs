//! Heading identifiers.

use panoxide_core::ast::{Attr, Block, Inline};
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::util::heading_identifier;
use panoxide_core::ReaderOptions;

/// Assigns identifiers to headings as the `auto_identifiers`,
/// `gfm_auto_identifiers` and `ascii_identifiers` extensions ask for.
#[derive(Debug, Clone, Default)]
pub struct HeadingIds {
    used: UsedIdentifiers,
}

impl HeadingIds {
    /// A heading that keeps the identifier in `attr`, if there is one.
    pub fn heading(&mut self, opts: &ReaderOptions, level: i64, mut attr: Attr, content: Vec<Inline>) -> Block {
        if !attr.0.is_empty() {
            self.used.insert(attr.0.clone());
        } else if let Some(base) = heading_identifier(&content, opts.extensions) {
            attr.0 = self.used.unique(&base);
        }
        Block::Header(level, attr, content)
    }
}
