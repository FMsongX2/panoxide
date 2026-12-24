//! Shared infrastructure for panoxide readers, writers and the CLI.
//!
//! Every reader has the signature [`ReadFn`] and every writer [`WriteFn`]; the
//! CLI dispatches to them by format name through the registry in
//! `panoxide-cli`.

pub mod archive;
pub mod builder;
mod char_data;
pub mod chars;
pub mod emoji;
mod emoji_data;
mod entity_data;
pub mod error;
pub mod ext;
pub mod format_data;
pub mod gridtable;
pub mod identifiers;
pub mod image;
pub mod lang;
pub mod media;
mod mime_data;
pub mod options;
pub mod paths;
pub mod resource;
pub mod sha1;
pub mod time;
pub mod translations;
pub mod uri;
pub mod util;
pub mod walk;
pub mod xml;
pub mod yaml;

pub use error::{Error, Result};
pub use ext::{Extension, Extensions};
pub use media::MediaBag;
pub use options::*;
pub use panoxide_ast as ast;

/// Reader input: text formats get decoded UTF-8, binary formats raw bytes.
#[derive(Debug, Clone)]
pub enum Input {
    Text(String),
    Bytes(Vec<u8>),
}

impl Input {
    /// The input as text, decoding bytes as UTF-8 (lossily) when needed.
    pub fn text(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Input::Text(s) => std::borrow::Cow::Borrowed(s),
            Input::Bytes(b) => String::from_utf8_lossy(b),
        }
    }
    pub fn bytes(&self) -> &[u8] {
        match self {
            Input::Text(s) => s.as_bytes(),
            Input::Bytes(b) => b,
        }
    }
}

/// Writer output.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    Text(String),
    Bytes(Vec<u8>),
}

/// Which messages are printed; everything is recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Verbosity {
    Error,
    #[default]
    Warning,
    Info,
}

/// Downloads a URL: contents and MIME type, or the reason of the failure.
pub type HttpFetch = fn(&str, &Env) -> std::result::Result<(Vec<u8>, Option<String>), String>;

/// State shared by readers and writers during one conversion.
#[derive(Debug, Default)]
pub struct Env {
    /// Images and other resources collected or embedded during conversion.
    pub media: MediaBag,
    /// Warnings in pandoc's `[WARNING] ...` wording, printed by the CLI.
    pub warnings: Vec<String>,
    /// Directories searched for resources (`--resource-path`).
    pub resource_path: Vec<std::path::PathBuf>,
    /// User data directory (`--data-dir`).
    pub data_dir: Option<std::path::PathBuf>,
    /// Input file names, for writers that need them (e.g. `sourcefile` variable).
    pub input_files: Vec<String>,
    /// Name of each input file (empty for stdin) and the byte offset where it
    /// starts in [`Input::Text`]. Empty when the text has no known origin.
    pub sources: Vec<(String, usize)>,
    /// Output file name, if any.
    pub output_file: Option<String>,
    /// `lang` given with `-M`/`--metadata`, for readers that insert localized words.
    pub lang: Option<String>,
    /// Informational messages (`[INFO] ...`), each with the number of warnings
    /// that preceded it.
    pub infos: Vec<(usize, String)>,
    pub verbosity: Verbosity,
    /// `--trace`
    pub trace: bool,
    /// `--request-header`
    pub request_headers: Vec<(String, String)>,
    /// `--no-check-certificate`
    pub no_check_certificate: bool,
    /// Set by the CLI; `None` when no HTTP client is available.
    pub http: Option<HttpFetch>,
    /// With `--sandbox`, the only files readers and writers may see. The keys are [`normal_path`]s.
    pub sandbox: Option<std::collections::BTreeMap<String, Vec<u8>>>,
}

/// A path without `.` components and with `..` resolved lexically.
pub fn normal_path(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." if parts.last().is_some_and(|l| *l != "..") => {
                parts.pop();
            }
            ".." if absolute => {}
            p => parts.push(p),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

impl Env {
    /// Reads a file named by a document (includes, images, ...). Readers must
    /// use this instead of `std::fs` so that `--sandbox` is respected.
    pub fn read_file(&self, path: impl AsRef<std::path::Path>) -> std::io::Result<Vec<u8>> {
        let path = path.as_ref();
        match &self.sandbox {
            Some(files) => files.get(&normal_path(&path.to_string_lossy())).cloned().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "No such file or directory (os error 2)")
            }),
            None => std::fs::read(path),
        }
    }

    /// Records a message shown only with `--verbose` (and in `--log`).
    pub fn info(&mut self, msg: impl Into<String>) {
        self.infos.push((self.warnings.len(), msg.into()));
    }

    /// A data file such as `reference.docx` supplied by the user: from
    /// `--data-dir`, or from the directory named by `PANOXIDE_DATA_DIR`.
    /// `None` means the built-in default applies.
    pub fn data_file(&self, name: &str) -> Option<Vec<u8>> {
        let from_env = std::env::var_os("PANOXIDE_DATA_DIR").map(std::path::PathBuf::from);
        self.data_dir.iter().chain(&from_env).find_map(|d| std::fs::read(d.join(name)).ok())
    }

    pub fn warn(&mut self, msg: impl Into<String>) {
        self.warnings.push(msg.into());
    }
}

pub type ReadFn = fn(&Input, &ReaderOptions, &mut Env) -> Result<ast::Pandoc>;
pub type WriteFn = fn(&ast::Pandoc, &WriterOptions, &mut Env) -> Result<Output>;
