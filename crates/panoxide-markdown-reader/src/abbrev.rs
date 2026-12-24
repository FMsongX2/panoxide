//! Abbreviations after which `smart` inserts a non-breaking space.

/// Default list, determined by running pandoc on every candidate word.
const DEFAULT: &[&str] = &[
    "Capt.", "Dr.", "Gen.", "Gov.", "Hon.", "M.A.", "M.D.", "Mr.", "Mrs.", "Ms.", "Ph.D.", "Pres.", "Prof.",
    "Rep.", "Rev.", "Sen.", "Sgt.", "St.", "cf.", "ch.", "cp.", "e.g.", "i.e.", "p.", "pp.", "sec.", "vol.",
    "vs.",
];

/// Whether `word` is in the user's list, or in the default one when that is empty.
pub fn is_abbreviation(word: &str, user: &[String]) -> bool {
    if user.is_empty() {
        DEFAULT.contains(&word)
    } else {
        user.iter().any(|w| w == word)
    }
}
