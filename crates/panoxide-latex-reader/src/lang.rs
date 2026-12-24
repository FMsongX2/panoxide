//! Babel and polyglossia language names.

/// Babel names and their BCP 47 tags, sorted by name.
#[rustfmt::skip]
const LANGUAGES: &[(&str, &str)] = &[
    ("afrikaans", "af"),
    ("albanian", "sq"),
    ("american", "en-US"),
    ("amharic", "am"),
    ("arabic", "ar"),
    ("armenian", "hy"),
    ("assamese", "as"),
    ("asturian", "ast"),
    ("australian", "en-AU"),
    ("austrian", "de-AT-1901"),
    ("basque", "eu"),
    ("bengali", "bn"),
    ("breton", "br"),
    ("british", "en-GB"),
    ("bulgarian", "bg"),
    ("canadian", "en-CA"),
    ("catalan", "ca"),
    ("classiclatin", "la-x-classic"),
    ("coptic", "cop"),
    ("croatian", "hr"),
    ("czech", "cs"),
    ("danish", "da"),
    ("divehi", "dv"),
    ("dutch", "nl"),
    ("english", "en"),
    ("esperanto", "eo"),
    ("estonian", "et"),
    ("ethiopic", "gez"),
    ("farsi", "fa"),
    ("finnish", "fi"),
    ("french", "fr"),
    ("friulan", "fur"),
    ("galician", "gl"),
    ("german", "de-DE-1901"),
    ("greek", "el"),
    ("gujarati", "gu"),
    ("hebrew", "he"),
    ("hindi", "hi"),
    ("icelandic", "is"),
    ("indonesian", "id"),
    ("interlingua", "ia"),
    ("irish", "ga"),
    ("italian", "it"),
    ("japanese", "ja"),
    ("kannada", "kn"),
    ("khmer", "km"),
    ("korean", "ko"),
    ("kurmanji", "kmr"),
    ("lao", "lo"),
    ("latin", "la"),
    ("latvian", "lv"),
    ("lithuanian", "lt"),
    ("lowersorbian", "dsb"),
    ("lsorbian", "dsb"),
    ("magyar", "hu"),
    ("malayalam", "ml"),
    ("marathi", "mr"),
    ("mongolian", "mn"),
    ("naustrian", "de-AT"),
    ("newzealand", "en-NZ"),
    ("ngerman", "de-DE"),
    ("nko", "nqo"),
    ("norsk", "no"),
    ("nswissgerman", "de-CH"),
    ("nynorsk", "nn"),
    ("occitan", "oc"),
    ("oriya", "or"),
    ("piedmontese", "pms"),
    ("pinyin", "zh-Latn-pinyin"),
    ("polish", "pl"),
    ("polutonikogreek", "el-polyton"),
    ("portuguese", "pt"),
    ("punjabi", "pa"),
    ("romanian", "ro"),
    ("romansh", "rm"),
    ("russian", "ru"),
    ("samin", "se"),
    ("sanskrit", "sa"),
    ("scottish", "gd"),
    ("serbian", "sr"),
    ("serbianc", "sr-Cyrl"),
    ("slovak", "sk"),
    ("slovene", "sl"),
    ("slovenian", "sl"),
    ("spanish", "es"),
    ("swedish", "sv"),
    ("swissgerman", "de-CH-1901"),
    ("syriac", "syr"),
    ("tamil", "ta"),
    ("telugu", "te"),
    ("thai", "th"),
    ("tibetan", "bo"),
    ("turkish", "tr"),
    ("turkmen", "tk"),
    ("ukrainian", "uk"),
    ("uppersorbian", "hsb"),
    ("urdu", "ur"),
    ("usorbian", "hsb"),
    ("vietnamese", "vi"),
    ("welsh", "cy"),
];

/// Names that polyglossia knows, sorted.
#[rustfmt::skip]
const POLYGLOSSIA: &[&str] = &[
    "afrikaans", "albanian", "amharic", "arabic", "armenian", "assamese", "asturian", "basque", "bengali",
    "breton", "bulgarian", "catalan", "coptic", "croatian", "czech", "danish", "divehi", "dutch", "english",
    "esperanto", "estonian", "ethiopic", "farsi", "finnish", "french", "friulan", "galician", "german",
    "greek", "gujarati", "hebrew", "hindi", "icelandic", "indonesian", "interlingua", "irish", "italian",
    "japanese", "kannada", "khmer", "korean", "kurmanji", "lao", "latin", "latvian", "lithuanian",
    "lsorbian", "magyar", "malayalam", "marathi", "mongolian", "nko", "norsk", "nynorsk", "occitan",
    "oriya", "piedmontese", "pinyin", "polish", "portuguese", "punjabi", "romanian", "romansh", "russian",
    "samin", "sanskrit", "scottish", "serbian", "serbianc", "slovak", "slovenian", "spanish", "swedish",
    "syriac", "tamil", "telugu", "thai", "tibetan", "turkish", "turkmen", "ukrainian", "urdu", "usorbian",
    "vietnamese", "welsh",
];

/// The tag for a babel language name.
pub(crate) fn babel_to_bcp47(name: &str) -> Option<String> {
    LANGUAGES.binary_search_by_key(&name, |l| l.0).ok().map(|i| LANGUAGES[i].1.to_string())
}

/// The tag for a polyglossia language name with options such as
/// `variant=british`.
pub(crate) fn polyglossia_to_bcp47(name: &str, opts: &str) -> Option<String> {
    POLYGLOSSIA.binary_search(&name).ok()?;
    let opt = |key: &str| {
        opts.split(',').filter_map(|o| o.split_once('=')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim())
    };
    let variant = opt("variant").unwrap_or("");
    let tag = match name {
        "arabic" => match opt("locale").unwrap_or("") {
            "algeria" => "ar-DZ",
            "libya" => "ar-LY",
            "mashriq" => "ar-SY",
            "morocco" => "ar-MA",
            "tunisia" => "ar-TN",
            "mauritania" => "ar-MR",
            _ => "ar",
        },
        "english" => match variant {
            "american" => "en-US",
            "british" => "en-GB",
            "australian" => "en-AU",
            "newzealand" => "en-NZ",
            "canadian" => "en-CA",
            _ => "en",
        },
        "german" => {
            let old = opt("spelling") == Some("old");
            match (variant, old) {
                ("austrian", false) => "de-AT",
                ("austrian", true) => "de-AT-1901",
                ("swiss", false) => "de-CH",
                ("swiss", true) => "de-CH-1901",
                (_, false) => "de",
                (_, true) => "de-DE-1901",
            }
        }
        "greek" => match variant {
            "poly" => "el-polyton",
            "ancient" => "grc",
            _ => "el",
        },
        "latin" if variant == "classic" => "la-x-classic",
        _ => return babel_to_bcp47(name),
    };
    Some(tag.to_string())
}
