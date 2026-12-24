//! Readers: bibtex, biblatex, csljson, ris. Writers: bibtex, biblatex, csljson.

mod bibtex;
pub mod case;
pub mod csljson;
pub mod inlines;
mod json;
pub mod lang;
pub mod markup;
pub mod meta;
pub mod model;
pub mod output;
mod ris;
pub mod unicode;

use panoxide_core::{ast::Pandoc, Env, Error, Input, Output, ReaderOptions, Result, WriterOptions};

/// Reads `bibtex`.
pub fn read_bibtex(input: &Input, _opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    read_database(input, bibtex::Variant::Bibtex, environment_is_english(), env)
}

/// Reads `biblatex`.
pub fn read_biblatex(input: &Input, _opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    read_database(input, bibtex::Variant::Biblatex, environment_is_english(), env)
}

fn read_database(input: &Input, variant: bibtex::Variant, english: bool, env: &mut Env) -> Result<Pandoc> {
    let refs = bibtex::read(&input.text(), variant, english, env)?;
    Ok(meta::bibliography_document(refs.into_iter().map(meta::reference_to_meta).collect()))
}

/// Whether titles without a language are English. Only languages with a CSL locale count as others.
fn environment_is_english() -> bool {
    const LOCALES: &[&str] = &[
        "af", "ar", "bal", "bg", "brh", "ca", "cs", "cy", "da", "de", "el", "es", "et", "eu",
        "fa", "fi", "fr", "gl", "he", "hi", "hr", "hu", "id", "is", "it", "ja", "km", "ko",
        "la", "lij", "lt", "lv", "mn", "ms", "nb", "nl", "nn", "pa", "pl", "pt", "ro", "ru",
        "sk", "sl", "sr", "sv", "th", "tr", "uk", "vi", "zh",
    ];
    let lang = std::env::var("LANG").unwrap_or_default();
    let language = lang.split(['.', '_', '-', '@']).next().unwrap_or_default();
    !LOCALES.contains(&language)
}

/// Reads `csljson`.
pub fn read_csljson(input: &Input, _opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    Ok(meta::bibliography_document(json::read(&input.text())?))
}

/// Reads `ris`.
pub fn read_ris(input: &Input, _opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let refs = ris::read(&input.text())?;
    Ok(meta::bibliography_document(refs.into_iter().map(meta::reference_to_meta).collect()))
}

/// Writes `bibtex`.
pub fn write_bibtex(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write_database(doc, bibtex::Variant::Bibtex, opts, env)
}

/// Writes `biblatex`.
pub fn write_biblatex(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    write_database(doc, bibtex::Variant::Biblatex, opts, env)
}

fn write_database(doc: &Pandoc, variant: bibtex::Variant, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let refs = doc.meta.get("references").map(meta::references_from_meta).unwrap_or_default();
    if refs.is_empty() && opts.template.is_none() {
        return Ok(Output::Text(String::new()));
    }
    bibtex::write(&refs, variant, opts, env).map(Output::Text)
}

/// Writes `csljson`.
pub fn write_csljson(doc: &Pandoc, _opts: &WriterOptions, _env: &mut Env) -> Result<Output> {
    Ok(Output::Text(json::write(doc)))
}

/// Reads a bibliography file; its format follows from the file extension.
/// `lang` is the language of BibTeX and BibLaTeX entries that do not have one.
pub fn read_bibliography(
    path: &str,
    bytes: &[u8],
    lang: Option<&lang::Lang>,
    env: &mut Env,
) -> Result<Vec<panoxide_core::ast::MetaValue>> {
    let english = lang.is_none_or(|l| l.language == "en");
    let input = Input::Text(decode(path, bytes)?);
    let opts = ReaderOptions::default();
    let ext = path.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
    let failed = |message: &str| Error::Other(25, format!("Error reading bibliography file '{path}':\n{message}"));
    let database = |variant, env: &mut Env| {
        read_database(&input, variant, english, env).map_err(|e| match e {
            // Without the offending line.
            Error::Parse(m) => {
                let lines: Vec<&str> = m.trim_start_matches("Error at ").lines().take(2).collect();
                failed(&lines.join("\n"))
            }
            e => e,
        })
    };
    let mut doc = match ext.as_str() {
        "bib" => database(bibtex::Variant::Biblatex, env)?,
        "bibtex" => database(bibtex::Variant::Bibtex, env)?,
        "json" => read_csljson(&input, &opts, env).map_err(|e| match e {
            Error::Parse(m) => failed(&m),
            e => e,
        })?,
        "ris" => read_ris(&input, &opts, env)?,
        "yaml" => {
            let extensions = panoxide_core::ext::default_extensions("markdown");
            let opts = ReaderOptions { format: "markdown".into(), extensions, ..opts };
            let meta = panoxide_markdown_reader::parse_yaml_metadata(&input.text(), &opts, env);
            let meta = meta.or_else(|e| match e {
                Error::Parse(m) if m == "expected YAML object" => Ok(Default::default()),
                Error::Parse(m) => {
                    Err(Error::Parse(m.trim_start_matches("Error parsing YAML metadata:\n").to_string()))
                }
                e => Err(e),
            })?;
            Pandoc::new(meta, Vec::new())
        }
        _ => return Err(failed("Could not determine bibliography format")),
    };
    Ok(match doc.meta.remove("references") {
        Some(panoxide_core::ast::MetaValue::MetaList(l)) => l,
        _ => Vec::new(),
    })
}

fn decode(path: &str, bytes: &[u8]) -> Result<String> {
    let text = panoxide_core::resource::decode_utf8(path, bytes.to_vec())?;
    Ok(text.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
}

/// Journal abbreviations by variable and title, with case-folded keys.
pub type Abbreviations = std::collections::HashMap<String, std::collections::HashMap<String, String>>;

/// Reads a file for `citation-abbreviations`.
pub fn read_abbreviations(bytes: &[u8]) -> Result<Abbreviations> {
    let fail = |e: String| Error::Other(24, format!("CiteprocParseError: {e}"));
    let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| fail(e.to_string()))?;
    let default = v.get("default").and_then(|d| d.as_object()).ok_or_else(|| fail("key \"default\" not found".into()))?;
    Ok(default
        .iter()
        .map(|(var, m)| {
            let entries = m.as_object().into_iter().flatten();
            let entries = entries.filter_map(|(k, v)| Some((unicode::fold_case(k), v.as_str()?.to_string())));
            (unicode::fold_case(var), entries.collect())
        })
        .collect())
}
