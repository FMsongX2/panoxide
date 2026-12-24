//! Readers: man, mdoc, pod. Writers: man, ms, texinfo, ansi.

mod readers;
mod writers;

pub use readers::{read_man, read_mdoc, read_pod};
pub use writers::{write_ansi, write_man, write_ms, write_texinfo};
