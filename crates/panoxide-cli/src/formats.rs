//! Formats inferred from file names.

/// Format specification for a file name, judging by its extension.
pub fn from_path(path: &str) -> Option<&'static str> {
    let name = path.rsplit(std::path::is_separator).next()?;
    let ext = name.rsplit_once('.')?.1.to_lowercase();
    Some(match ext.as_str() {
        "md" | "markdown" | "mkd" | "mdown" | "mkdn" | "mdwn" | "text" | "txt" => "markdown",
        "lhs" => "markdown+lhs",
        "htm" | "html" | "xhtml" => "html",
        "tex" | "latex" | "ltx" => "latex",
        "context" | "ctx" => "context",
        "typ" => "typst",
        "bib" => "biblatex",
        "db" => "docbook",
        "wiki" => "mediawiki",
        "texi" | "texinfo" => "texinfo",
        "ms" | "roff" => "ms",
        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => "man",
        "adoc" | "asciidoc" => "asciidoc",
        "dj" => "djot",
        "pod" | "pm" => "pod",
        "docx" => "docx",
        "odt" => "odt",
        "fodt" => "fodt",
        "epub" => "epub",
        "pptx" => "pptx",
        "xlsx" => "xlsx",
        "rst" => "rst",
        "org" => "org",
        "json" => "json",
        "native" => "native",
        "ipynb" => "ipynb",
        "csv" => "csv",
        "tsv" => "tsv",
        "rtf" => "rtf",
        "ris" => "ris",
        "xml" => "xml",
        "textile" => "textile",
        "t2t" => "t2t",
        "muse" => "muse",
        "fb2" => "fb2",
        "opml" => "opml",
        "icml" => "icml",
        "pdf" => "pdf",
        "s5" => "s5",
        "tei" => "tei",
        "markua" => "markua",
        "dokuwiki" => "dokuwiki",
        _ => return None,
    })
}

/// The extension of a file name with its dot, or nothing.
pub fn extension(path: &str) -> &str {
    let name = path.rsplit(std::path::is_separator).next().unwrap_or(path);
    name.rfind('.').map_or("", |i| &name[i..])
}
