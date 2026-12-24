use std::fmt;

/// Errors carry the exit code pandoc uses for the same failure.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Generic I/O failure (exit 1).
    Io(String),
    /// Parse failure in a reader (exit 64).
    Parse(String),
    /// Unknown reader (exit 21).
    UnknownReader(String),
    /// Unknown writer (exit 22).
    UnknownWriter(String),
    /// Extension not supported by the format (exit 23).
    UnsupportedExtension(String, String),
    /// Bad option or option value (exit 6 = PandocOptionError).
    Option(String),
    /// Template error (exit 5).
    Template(String),
    /// Filter failure (exit 83).
    Filter(String),
    /// Lua error (exit 84).
    Lua(String),
    /// Feature recognized but not implemented by panoxide yet (exit 99).
    NotImplemented(String),
    /// Any other error with an explicit exit code.
    Other(i32, String),
}

impl Error {
    pub fn exit_code(&self) -> i32 {
        match self {
            Error::Io(_) => 1,
            Error::Parse(_) => 64,
            Error::UnknownReader(_) => 21,
            Error::UnknownWriter(_) => 22,
            Error::UnsupportedExtension(..) => 23,
            Error::Option(_) => 6,
            Error::Template(_) => 5,
            Error::Filter(_) => 83,
            Error::Lua(_) => 84,
            Error::NotImplemented(_) => 99,
            Error::Other(c, _) => *c,
        }
    }

    pub fn not_implemented(what: impl Into<String>) -> Self {
        Error::NotImplemented(what.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(m) | Error::Parse(m) | Error::Option(m) | Error::Template(m) => f.write_str(m),
            Error::Filter(m) | Error::Lua(m) | Error::Other(_, m) => f.write_str(m),
            Error::UnknownReader(n) => {
                write!(f, "Unknown input format '{n}'")?;
                if n == "pdf" {
                    f.write_str("\nPandoc can convert to PDF, but not from PDF.")?;
                }
                Ok(())
            },
            Error::UnknownWriter(n) => {
                write!(f, "Unknown output format '{n}'")?;
                if n == "pdf" {
                    f.write_str(
                        "To create a pdf using pandoc, use -t latex|beamer|context|ms|html5|typst\n\
                         and specify an output file with .pdf extension (-o filename.pdf).",
                    )?;
                }
                Ok(())
            },
            Error::UnsupportedExtension(e, fmt_) => {
                write!(
                    f,
                    "The extension '{e}' is not supported for {fmt_}.\nUse --list-extensions={fmt_} to list supported extensions."
                )
            }
            Error::NotImplemented(m) => write!(f, "panoxide: not implemented yet: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
