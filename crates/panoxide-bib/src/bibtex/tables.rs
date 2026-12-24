//! Tables for BibTeX and BibLaTeX data.

use crate::lang::Lang;
use std::collections::HashMap;

/// CSL type of an entry type.
pub fn csl_type(kind: &str, subtype: Option<&str>) -> &'static str {
    match kind {
        "article" | "periodical" | "suppperiodical" => match subtype {
            Some("magazine") => "article-magazine",
            Some("newspaper") => "article-newspaper",
            _ => "article-journal",
        },
        "artwork" | "image" => "graphic",
        "audio" | "music" => "song",
        "book" | "bookinbook" | "collection" | "commentary" | "manual" | "mvbook" | "mvcollection"
        | "mvproceedings" | "mvreference" | "proceedings" | "reference" => "book",
        "booklet" => "pamphlet",
        "dataset" => "dataset",
        "electronic" | "online" | "www" => "webpage",
        "inbook" | "incollection" | "suppbook" | "suppcollection" => "chapter",
        "inproceedings" => "paper-conference",
        "inreference" => "entry-encyclopedia",
        "jurisdiction" => "legal_case",
        "legal" => "treaty",
        "legislation" | "standard" => "legislation",
        "letter" => "personal_communication",
        "mastersthesis" | "phdthesis" | "thesis" => "thesis",
        "movie" | "video" => "motion_picture",
        "patent" => "patent",
        "performance" => "speech",
        "report" | "techreport" => "report",
        "review" => "review",
        "software" => "software",
        "unpublished" => "manuscript",
        _ => "",
    }
}

/// Language tags for the language names of babel, sorted.
const LANGUAGES: &[(&str, &str)] = &[
    ("acadian", "fr-CA"),
    ("afrikaans", "af-ZA"),
    ("american", "en-US"),
    ("arabic", "ar"),
    ("australian", "en-GB"),
    ("austrian", "de-AT"),
    ("basque", "eu"),
    ("brazil", "pt-BR"),
    ("brazilian", "pt-BR"),
    ("british", "en-GB"),
    ("bulgarian", "bg-BG"),
    ("canadian", "en-US"),
    ("canadien", "fr-CA"),
    ("catalan", "ca-AD"),
    ("croatian", "hr-HR"),
    ("czech", "cs-CZ"),
    ("danish", "da-DK"),
    ("dutch", "nl-NL"),
    ("english", "en-US"),
    ("estonian", "et-EE"),
    ("farsi", "fa-IR"),
    ("finnish", "fi-FI"),
    ("francais", "fr-FR"),
    ("french", "fr-FR"),
    ("german", "de-DE"),
    ("germanb", "de-DE"),
    ("greek", "el-GR"),
    ("hebrew", "he-IL"),
    ("hungarian", "hu-HU"),
    ("icelandic", "is-IS"),
    ("italian", "it-IT"),
    ("japanese", "ja-JP"),
    ("latin", "la"),
    ("latvian", "lv-LV"),
    ("lithuanian", "lt-LT"),
    ("magyar", "hu-HU"),
    ("mongolian", "mn-MN"),
    ("naustrian", "de-AT"),
    ("newzealand", "en-GB"),
    ("ngerman", "de-DE"),
    ("norsk", "nb-NO"),
    ("nynorsk", "nn-NO"),
    ("polish", "pl-PL"),
    ("polutonikogreek", "el-GR"),
    ("polytonicgreek", "el-GR"),
    ("portuguese", "pt-PT"),
    ("romanian", "ro-RO"),
    ("russian", "ru-RU"),
    ("serbian", "sr-RS"),
    ("serbianc", "sr-RS"),
    ("slovak", "sk-SK"),
    ("slovene", "sl-SL"),
    ("spanish", "es-ES"),
    ("swedish", "sv-SE"),
    ("thai", "th-TH"),
    ("turkish", "tr-TR"),
    ("ukenglish", "en-GB"),
    ("ukrainian", "uk-UA"),
    ("usenglish", "en-US"),
    ("vietnamese", "vi-VN"),
];

static STRINGS: &str = include_str!("../../data/strings.txt");

/// Localization strings of a language by their keys.
pub struct Strings(HashMap<&'static str, &'static str>);

impl Strings {
    /// Strings for the language of a CSL locale, English ones by default.
    pub fn new(lang: Option<&Lang>) -> Strings {
        let language = lang.map_or("en", |l| l.language.as_str());
        Strings::section(language).unwrap_or_else(|| Strings(HashMap::new()))
    }

    fn section(language: &str) -> Option<Strings> {
        let mut lines =
            STRINGS.lines().skip_while(|l| l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) != Some(language));
        lines.next()?;
        Some(Strings(lines.take_while(|l| !l.starts_with('[')).filter_map(|l| l.split_once('\t')).collect()))
    }

    /// The string of a key, or the key itself.
    pub fn resolve<'k>(&self, key: &'k str) -> &'k str {
        self.get(key).unwrap_or(key)
    }

    pub fn get(&self, key: &str) -> Option<&'static str> {
        self.0.get(key).copied()
    }

    pub fn ordinal(&self, number: &str) -> String {
        let ending =
            self.get(&format!("ordinal-{}", number.trim_start_matches('0'))).or(self.get("ordinal")).unwrap_or("");
        format!("{number}{ending}")
    }
}

fn lookup(table: &[(&str, &'static str)], key: &str) -> Option<&'static str> {
    table.binary_search_by(|(k, _)| (*k).cmp(key)).ok().map(|i| table[i].1)
}

pub fn language_tag(name: &str) -> Option<&'static str> {
    lookup(LANGUAGES, name)
}

#[cfg(test)]
mod tests {
    #[test]
    fn languages_are_sorted() {
        assert!(super::LANGUAGES.windows(2).all(|w| w[0].0 < w[1].0));
    }
}
