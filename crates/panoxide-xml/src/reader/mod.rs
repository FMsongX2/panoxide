//! The XML-based readers.

mod common;
mod docbook;
mod endnote;
mod fb2;
mod jats;
mod native;
mod opml;
mod table;

pub use docbook::read_docbook;
pub use endnote::read_endnotexml;
pub use fb2::read_fb2;
pub use jats::{read_bits, read_jats};
pub use native::read_xml;
pub use opml::read_opml;
