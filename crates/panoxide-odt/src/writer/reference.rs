//! The document that provides styles when the user supplies none.

use panoxide_writer::Archive;

pub const MIME_TYPE: &str = "application/vnd.oasis.opendocument.text";

pub fn archive() -> Archive {
    Archive { entries: vec![("styles.xml".into(), include_bytes!("../../data/styles.xml").to_vec())] }
}
