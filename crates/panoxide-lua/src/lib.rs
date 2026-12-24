//! Lua filters and custom Lua readers/writers with pandoc's documented Lua API.

pub mod classic;
pub mod ctx;
mod dates;
mod engine;
pub mod error;
mod filepath;
pub mod func;
mod json;
pub mod lua;
mod modules;
mod normalize;
pub mod options;
pub mod peek;
pub mod push;
pub mod show;
mod template;
pub mod types;
pub mod userdata;
pub mod walk;
mod ziparchive;

pub use ctx::{set_host, Data, Host};
pub use dates::normalize_date;
pub use engine::{run_filter, run_interpreter, CustomFormat, Globals};
pub use modules::pandoc::{writer_text, BINARY_READERS, BINARY_WRITERS};

/// A number as pandoc writes it in JSON and in template variables.
pub fn number_text(n: f64) -> String {
    let mut s = String::new();
    json::encode_number(n, &mut s);
    s
}

/// A zip archive with the given files.
pub fn zip_archive(files: Vec<(String, Vec<u8>)>) -> Vec<u8> {
    // pandoc stamps extracted media with the earliest time zip can represent.
    let entries: Vec<_> = files.into_iter().map(|(name, data)| ziparchive::Entry::new(&name, 0, data)).collect();
    ziparchive::write(&entries)
}
