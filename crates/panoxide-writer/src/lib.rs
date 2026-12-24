//! Transformations and layouts shared by several writers.

pub mod archive;
pub mod chunks;
pub mod grid;
pub mod identifiers;
pub mod lists;
pub mod meta;
pub mod numbers;
pub mod rows;
pub mod sections;
pub mod simple_table;
pub mod toc;

pub use archive::Archive;
pub use chunks::{split_into_chunks, Chunk, ChunkedDoc};
pub use grid::grid_table;
pub use identifiers::make_identifiers_valid;
pub use lists::{list_marker, list_markers};
pub use meta::{has_title_block, math_warning, meta_inlines};
pub use numbers::{show_dimension, show_double};
pub use rows::{place_rows, PlacedCell};
pub use sections::{make_sections, slide_level, SectionOptions};
pub use simple_table::SimpleTable;
pub use toc::{toc_to_list, toc_tree, TocEntry};

/// Records that a raw block or inline (`kind` is `RawBlock` or `RawInline`)
/// is left out because its format is not that of the output.
pub fn not_rendered(env: &mut panoxide_core::Env, kind: &str, format: &str, text: &str) {
    use panoxide_native::value::show_string;
    env.info(format!("Not rendering {kind} (Format {}) {}", show_string(format), show_string(text)));
}
