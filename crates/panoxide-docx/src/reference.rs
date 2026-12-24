//! The built-in reference document.

use crate::package::Archive;

/// Its parts; see the files for the look they define.
const PARTS: [(&str, &str); 8] = [
    ("word/document.xml", include_str!("reference/document.xml")),
    ("word/styles.xml", include_str!("reference/styles.xml")),
    ("word/numbering.xml", include_str!("reference/numbering.xml")),
    ("word/settings.xml", include_str!("reference/settings.xml")),
    ("word/webSettings.xml", include_str!("reference/webSettings.xml")),
    ("word/fontTable.xml", include_str!("reference/fontTable.xml")),
    ("word/theme/theme1.xml", include_str!("reference/theme1.xml")),
    ("docProps/app.xml", include_str!("reference/app.xml")),
];

pub fn builtin() -> Archive {
    let mut a = Archive::default();
    PARTS.iter().for_each(|(path, text)| a.add(*path, *text));
    a
}
