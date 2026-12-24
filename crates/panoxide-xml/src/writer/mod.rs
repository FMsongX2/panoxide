//! Writers of XML formats.

mod citations;
mod dates;
mod docbook;
mod fb2;
mod icml;
mod jats;
mod markup;
mod native;
mod opml;
mod tei;

pub use docbook::{write_docbook, write_docbook4, write_docbook5};
pub use jats::{write_jats, write_jats_archiving, write_jats_articleauthoring, write_jats_publishing};
pub use fb2::write_fb2;
pub use icml::write_icml;
pub use native::write_xml;
pub use opml::write_opml;
pub use tei::write_tei;
