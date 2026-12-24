//! Options that print information instead of converting: `--version`, `--list-*`, ...

use crate::input::io_error;
use crate::opts::Opts;
use crate::{args, defaults};
use panoxide_core::ext::format_info;
use panoxide_core::format_data::{EXTENSION_NAMES, EXTENSION_ORDER, FORMATS, REFERENCE_PANDOC_VERSION};
use panoxide_core::*;
use std::io::Write;

/// Carries out an informational option; returns false for all others.
pub fn run(name: &str, value: Option<&str>, o: &Opts, env: &mut Env) -> Result<bool> {
    let value = value.unwrap_or_default();
    let text = match name {
        "version" => version(o),
        "help" => format!("{} [OPTIONS] [FILES]\n{}", env!("CARGO_BIN_NAME"), args::usage()),
        "completion" => completion(value)?,
        "bash-completion" => {
            env.warn("Deprecated: --bash-completion. Use --completion=bash instead.");
            completion("bash")?
        }
        "list-input-formats" => lines(FORMATS.iter().filter(|f| f.1).map(|f| f.0)),
        "list-output-formats" => lines(FORMATS.iter().filter(|f| f.2).map(|f| f.0)),
        "list-extensions" => extensions(value)?,
        "list-highlight-styles" => lines(panoxide_highlight::style_names().iter().copied()),
        "list-highlight-languages" => {
            if let Some(d) = defaults::data_dir(o) {
                panoxide_highlight::set_syntax_directory(&d.join("syntax"));
            }
            panoxide_highlight::languages().iter().map(|l| format!("{l}\n")).collect()
        },
        "print-highlight-style" => panoxide_highlight::style_to_json(&load_style(value)?) + "\n",
        "print-default-template" => panoxide_template::default_template(value)
            .ok_or_else(|| missing(&format!("templates/default.{value}")))?
            .to_string(),
        "print-default-data-file" => {
            write(&data_file(value)?, o.output.as_deref())?;
            return Ok(true);
        }
        _ => return Ok(false),
    };
    write(text.as_bytes(), o.output.as_deref().filter(|_| name.starts_with("print-")))?;
    Ok(true)
}

/// Writes to standard output, or to the file of an earlier `--output`.
fn write(bytes: &[u8], output: Option<&str>) -> Result<()> {
    if let Some(f) = output.filter(|f| *f != "-") {
        return std::fs::write(f, bytes).map_err(|e| io_error(f, &e));
    }
    match std::io::stdout().write_all(bytes) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(()),
    }
}

fn lines<'a>(items: impl Iterator<Item = &'a str>) -> String {
    items.flat_map(|i| [i, "\n"]).collect()
}

/// The error of a file that cannot be opened for reading bytes.
pub fn open_error(path: &str, e: &std::io::Error) -> Error {
    Error::Io(io_error(path, e).to_string().replacen("withBinaryFile", "openBinaryFile", 1))
}

/// A built-in style by name, or a theme file.
pub fn load_style(name: &str) -> Result<panoxide_highlight::Style> {
    if name.ends_with(".theme") {
        std::fs::File::open(name).map_err(|e| open_error(name, &e))?;
    }
    panoxide_highlight::style(name).map_err(Error::Option)
}

fn missing(file: &str) -> Error {
    Error::Other(97, format!("Could not find data file '{file}'"))
}

pub fn version(o: &Opts) -> String {
    let dir = defaults::data_dir(o).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    format!(
        "{} {}\nCompatible with pandoc {REFERENCE_PANDOC_VERSION}\nFeatures: +server +lua\n\
         Scripting engine: Lua 5.4\nUser data directory: {dir}\nLicense: MIT OR Apache-2.0\n",
        env!("CARGO_BIN_NAME"),
        env!("CARGO_PKG_VERSION")
    )
}

fn extensions(format: &str) -> Result<String> {
    if format == "pdf" || (!format.is_empty() && format_info(format).is_none()) {
        return Err(Error::Option(format!("{format} is not a recognized reader or writer format")));
    }
    let defaults = ext::default_extensions(if format.is_empty() { "markdown" } else { format });
    let order = EXTENSION_ORDER.iter().find(|(f, _)| *f == format).map(|(_, o)| *o).unwrap_or(&[]);
    let line = |&i: &u32| {
        let sign = if defaults.has(Extension(i)) { '+' } else { '-' };
        format!("{sign}{}\n", EXTENSION_NAMES[i as usize])
    };
    Ok(order.iter().map(line).collect())
}

/// Built-in data files.
fn data_file(name: &str) -> Result<Vec<u8>> {
    let text = |s: &str| Some(s.as_bytes().to_vec());
    let part = |document: Vec<u8>, path: &str| {
        archive::Archive::open(&document).map(|a| a.read(path).filter(|_| !path.ends_with('/'))).map_err(Error::Io)
    };
    let (dir, rest) = name.split_once('/').unwrap_or(("", name));
    let found = match (dir, rest) {
        ("", "abbreviations") => text(&crate::convert::abbreviations_file()),
        ("", "default.csl") => text(panoxide_citeproc::DEFAULT_STYLE),
        ("", "epub.css") => text(panoxide_epub::DEFAULT_CSS),
        ("", "init.lua") => text("-- Runs before every Lua filter, reader and writer.\n"),
        ("", "reference.docx") => Some(panoxide_docx::default_reference_doc()?),
        ("", "reference.odt") => Some(panoxide_odt::default_reference_doc()?),
        ("", "reference.pptx") => Some(panoxide_pptx::default_reference_doc()?),
        ("docx", path) => part(panoxide_docx::default_reference_doc()?, path)?,
        ("odt", path) => part(panoxide_odt::default_reference_doc()?, path)?,
        ("pptx", path) => part(panoxide_pptx::default_reference_doc()?, path)?,
        ("dzslides", "template.html") => text(panoxide_html::DZSLIDES_CORE),
        ("templates", file) => panoxide_template::template_file(file).and_then(text),
        ("translations", file) => {
            file.strip_suffix(".yaml").and_then(translations::yaml).and_then(|t| text(&t))
        }
        _ => None,
    };
    found.ok_or_else(|| missing(name))
}

/// Possible values of options, for completion.
fn choices(name: &str, arg: args::Arg) -> Vec<&'static str> {
    let formats = |f: fn(&(&'static str, bool, bool, Extensions, Extensions)) -> bool| {
        FORMATS.iter().filter(|x| f(x)).map(|f| f.0).collect()
    };
    match name {
        "from" => formats(|f| f.1),
        "to" | "print-default-template" => formats(|f| f.2),
        "list-extensions" => formats(|_| true),
        "syntax-highlighting" | "highlight-style" | "print-highlight-style" => panoxide_highlight::style_names().to_vec(),
        "pdf-engine" => args::PDF_ENGINES.to_vec(),
        "math-method" => vec!["plain", "mathml", "webtex", "mathjax", "katex", "gladtex"],
        "completion" => vec!["bash", "zsh", "fish"],
        _ => match arg {
            args::Arg::Required(l) if l.contains('|') && l != "STYLE|FILE" => l.split('|').collect(),
            _ => vec![],
        },
    }
}

/// A completion script for a shell.
fn completion(shell: &str) -> Result<String> {
    use args::{Arg, OPTIONS};
    let program = env!("CARGO_BIN_NAME");
    let mut out = String::new();
    match shell {
        "bash" => {
            let mut cases = String::new();
            let mut all = String::new();
            for s in OPTIONS {
                let names: Vec<String> =
                    s.short.chars().map(|c| format!("-{c}")).chain(s.long.iter().map(|l| format!("--{l}"))).collect();
                all.push_str(&names.join(" "));
                all.push(' ');
                let values = choices(s.long[0], s.arg);
                if !values.is_empty() {
                    cases.push_str(&format!(
                        "        {})\n            COMPREPLY=($(compgen -W \"{}\" -- \"$cur\"))\n            return ;;\n",
                        names.join("|"),
                        values.join(" ")
                    ));
                }
            }
            out.push_str(&format!(
                "# Completion of {program} options in bash. Usage: eval \"$({program} --completion=bash)\"\n\
                 _{program}() {{\n    local cur=\"${{COMP_WORDS[COMP_CWORD]}}\" prev=\"${{COMP_WORDS[COMP_CWORD-1]}}\"\n    \
                 COMPREPLY=()\n    case \"$prev\" in\n{cases}    esac\n    \
                 if [[ \"$cur\" == -* ]]; then\n        COMPREPLY=($(compgen -W \"{}\" -- \"$cur\"))\n    else\n        \
                 COMPREPLY=($(compgen -f -- \"$cur\"))\n    fi\n}}\n\
                 complete -o filenames -o bashdefault -F _{program} {program}\n",
                all.trim_end()
            ));
        }
        "zsh" => {
            out.push_str(&format!("#compdef {program}\n\n_{program}() {{\n  _arguments \\\n"));
            for s in OPTIONS {
                let values = choices(s.long[0], s.arg);
                let action = if values.is_empty() { "_files".to_string() } else { format!("({})", values.join(" ")) };
                let names = s.short.chars().map(|c| format!("-{c}")).chain(s.long.iter().map(|l| format!("--{l}")));
                for n in names {
                    let long = n.starts_with("--");
                    let value = match s.arg {
                        Arg::None => String::new(),
                        Arg::Optional(_) if values.is_empty() => String::new(),
                        Arg::Optional(_) | Arg::Required(_) => format!(":{}:{action}", s.long[0]),
                    };
                    let suffix = if long && s.arg != Arg::None { "=-" } else { "" };
                    let suffix = if value.is_empty() { "" } else { suffix };
                    out.push_str(&format!("    '*{n}{suffix}[{}]{value}' \\\n", s.long[0].replace('-', " ")));
                }
            }
            out.push_str(&format!("    '*:file:_files'\n}}\n\n_{program} \"$@\"\n"));
        }
        "fish" => {
            for s in OPTIONS {
                out.push_str(&format!("complete -c {program}"));
                s.short.chars().for_each(|c| out.push_str(&format!(" -s {c}")));
                s.long.iter().for_each(|l| out.push_str(&format!(" -l {l}")));
                if matches!(s.arg, Arg::Required(_)) {
                    out.push_str(" -r");
                }
                let values = choices(s.long[0], s.arg);
                if !values.is_empty() {
                    out.push_str(&format!(" -a \"{}\"", values.join(" ")));
                }
                out.push('\n');
            }
        }
        s => return Err(Error::Option(format!("Unknown completion shell '{s}'.  Expected one of: bash, zsh, fish."))),
    }
    Ok(out)
}
