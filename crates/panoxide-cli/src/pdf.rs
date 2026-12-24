//! PDF output: runs a LaTeX, ConTeXt, typst, HTML or roff engine on the output of another writer.

use crate::filters::find_program;
use crate::log::Printer;
use crate::opts::Opts;
use crate::{embed, input, media};
use panoxide_ast::{Inline, Pandoc};
use panoxide_core::sha1::sha1_hex;
use panoxide_core::walk::map_inlines;
use panoxide_core::{util, Env, Error, HtmlMathMethod, Output, Result, WriterOptions};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The `pdf` entry of the format registry; conversions go through [`target`].
pub fn write(_doc: &Pandoc, _opts: &WriterOptions, _env: &mut Env) -> Result<Output> {
    Err(Error::UnknownWriter("pdf".into()))
}

/// Intermediate formats with the engines that read them, the default engine first.
const ENGINES: &[(&[&str], &[&str])] = &[
    (&["latex", "beamer"], &["pdflatex", "lualatex", "xelatex", "latexmk", "tectonic", "pdflatex-dev", "lualatex-dev"]),
    (&["html", "html5"], &["weasyprint", "wkhtmltopdf", "pagedjs-cli", "prince"]),
    (&["ms"], &["groff", "pdfroff"]),
    (&["typst"], &["typst"]),
    (&["context"], &["context"]),
];

/// How a PDF is made.
pub struct Target {
    /// Format specification of the intermediate document.
    pub format: String,
    /// The engine as given by the user.
    pub engine: String,
}

/// The way to produce PDF if the options ask for it. `to` is the output format.
pub fn target(o: &Opts, to: &str) -> Result<Option<Target>> {
    let to_pdf = o.output.as_deref().is_some_and(|f| f.to_lowercase().ends_with(".pdf"));
    if to != "pdf" && !to_pdf {
        return Ok(None);
    }
    let program = o.pdf_engine.as_deref().map(|e| e.rsplit(std::path::is_separator).next().unwrap_or(e));
    let base = to.split(['+', '-']).next().unwrap_or(to);
    let group = match (base, program) {
        ("pdf", None) => &ENGINES[0],
        ("pdf", Some(p)) => ENGINES
            .iter()
            .find(|g| g.1.contains(&p))
            .ok_or_else(|| Error::Other(4, format!("pdf-engine {p} is not known")))?,
        (_, None) => ENGINES
            .iter()
            .find(|g| g.0.contains(&base))
            .ok_or_else(|| Error::Other(4, format!("cannot produce pdf output from {base}")))?,
        (_, Some(p)) => ENGINES
            .iter()
            .find(|g| g.0.contains(&base) && g.1.contains(&p))
            .ok_or_else(|| Error::Other(4, format!("pdf-engine {p} is not compatible with output format {base}")))?,
    };
    let engine = o.pdf_engine.clone().unwrap_or_else(|| group.1[0].to_string());
    if find_program(&engine).is_none() {
        let message = format!("'{engine}' not found. Please select a different --pdf-engine or install '{engine}'");
        return Err(Error::Other(47, message));
    }
    let format = if base == "pdf" { group.0[0].to_string() } else { to.to_string() };
    Ok(Some(Target { format, engine }))
}

fn failed(output: &str) -> Error {
    Error::Other(43, format!("Error producing PDF.\n{output}"))
}

/// Sixteen random hexadecimal digits.
fn random_name() -> String {
    use std::hash::{BuildHasher, Hasher};
    format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish())
}

/// A file or directory that is deleted when it goes out of scope.
struct Temporary(PathBuf);

impl Temporary {
    fn directory(parent: &Path) -> Result<Temporary> {
        let d = Temporary(parent.join(format!("media-{}", random_name())));
        std::fs::create_dir_all(&d.0)?;
        Ok(d)
    }
    fn path(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

fn temporary_directory() -> Result<Temporary> {
    let parent = std::env::temp_dir();
    Temporary::directory(&panoxide_core::paths::canonical(&parent))
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = if self.0.is_dir() { std::fs::remove_dir_all(&self.0) } else { std::fs::remove_file(&self.0) };
    }
}

/// A run of the engine.
struct Run<'a> {
    args: Vec<String>,
    vars: Vec<(&'a str, String)>,
    dir: Option<&'a Path>,
    stdin: Option<&'a str>,
}

impl Target {
    fn program(&self) -> &str {
        self.engine.rsplit(std::path::is_separator).next().unwrap_or(&self.engine)
    }

    /// Runs the engine and returns whether it succeeded and what it printed.
    fn run(&self, run: &Run) -> Result<(bool, Vec<u8>)> {
        let mut command = Command::new(find_program(&self.engine).unwrap_or_else(|| self.engine.clone().into()));
        command.args(&run.args).envs(run.vars.iter().map(|v| (v.0, &v.1))).stdout(Stdio::piped());
        command.stdin(if run.stdin.is_some() { Stdio::piped() } else { Stdio::null() });
        if let Some(d) = run.dir {
            command.current_dir(d);
        }
        let mut child = command.spawn().map_err(|e| input::io_error(&self.engine, &e))?;
        let stdin = child.stdin.take();
        let out = std::thread::scope(|s| {
            if let (Some(mut pipe), Some(text)) = (stdin, run.stdin) {
                s.spawn(move || pipe.write_all(text.as_bytes()));
            }
            child.wait_with_output()
        })?;
        Ok((out.status.success(), out.stdout))
    }

    /// Reports the command, its environment and the document with `--verbose`.
    fn report(&self, run: &Run, source: &str, env: &mut Env, printer: &mut Printer) {
        let args: String = run.args.iter().map(|a| format!(" {a:?}")).collect();
        env.info(format!("[makePDF] Command line:\n  {}{args}", self.engine));
        let mut vars = String::new();
        let inherited = ["PKGDATADIR", "TMPDIR", "PATH", "PWD", "LANG", "HOME", "LUAINPUTS", "TYPST_FONT_PATHS"];
        let inherited = inherited.iter().filter_map(|k| Some((*k, std::env::var(k).ok()?)));
        for (k, v) in run.vars.iter().cloned().chain(inherited) {
            vars.push_str(&format!("\n  ({k:?},{v:?})"));
        }
        env.info(format!("[makePDF] Relevant environment variables:{vars}"));
        env.info(format!("[makePDF] Source:\n  {}", source.trim_end().replace('\n', "\n  ")));
        printer.flush(env);
    }

    /// Renders the document and turns the result into PDF.
    pub fn produce(
        &self,
        doc: Pandoc,
        opts: &WriterOptions,
        o: &Opts,
        env: &mut Env,
        printer: &mut Printer,
    ) -> Result<Vec<u8>> {
        let render = |doc: &Pandoc, env: &mut Env| -> Result<String> {
            let write =
                crate::registry::writer(&opts.format).ok_or_else(|| Error::UnknownWriter(opts.format.clone()))?;
            match write(doc, opts, env)? {
                Output::Text(s) => Ok(s),
                Output::Bytes(b) => Ok(String::from_utf8_lossy(&b).into_owned()),
            }
        };
        match self.program() {
            "weasyprint" | "wkhtmltopdf" | "pagedjs-cli" | "prince" => {
                let title = doc.meta.get("title").map(util::stringify_meta);
                let mut doc = media::fill(doc, env)?;
                map_inlines(&mut doc, |i| {
                    if let Inline::Image(_, _, target) = i {
                        if let Some(item) = env.media.get(&target.0) {
                            target.0 = embed::data_uri(&item.mime_type, &item.contents);
                        }
                    }
                });
                let mut html = render(&doc, env)?;
                if !env.media.is_empty() {
                    html = embed::make_self_contained(&html, env)?;
                }
                printer.flush(env);
                self.html(&html, title, opts, o, env, printer)
            }
            "typst" => {
                let doc = media::fill(doc, env)?;
                // Typst reads files below the working directory only.
                let dir = if env.media.is_empty() { None } else { Some(Temporary::directory(Path::new("."))?) };
                let doc = match &dir {
                    Some(d) => media::extract(doc, &d.path(), env)?,
                    None => doc,
                };
                let source = render(&doc, env)?;
                printer.flush(env);
                self.via_files(&source, "typ", |i, o| vec!["compile".into(), i, o], o, env, printer)
            }
            "groff" | "pdfroff" => {
                let dir = temporary_directory()?;
                let doc = media::extract(doc, &dir.path(), env)?;
                let source = render(&doc, env)?;
                printer.flush(env);
                let mut args: Vec<String> = if self.program() == "groff" {
                    ["-ms", "-Tpdf", "-e", "-t", "-k", "-KUTF-8"].map(String::from).to_vec()
                } else {
                    ["-ms", "-mpdfmark", "-mspdf", "-e", "-t", "-k", "-KUTF-8", "-i"].map(String::from).to_vec()
                };
                args.extend(o.pdf_engine_opts.iter().cloned());
                let run = Run { args, vars: vec![], dir: None, stdin: Some(&source) };
                self.report(&run, &source, env, printer);
                match self.run(&run)? {
                    (true, pdf) => Ok(pdf),
                    (false, out) => Err(failed(&String::from_utf8_lossy(&out))),
                }
            }
            program => {
                let dir = temporary_directory()?;
                let mut doc = media::extract(doc, &dir.path(), env)?;
                printer.flush(env);
                convert_images(&mut doc, &dir.0, o.dpi, env);
                let source = render(&doc, env)?;
                env.info(format!("[makePDF] Temp dir:\n  {}", dir.path()));
                printer.flush(env);
                if program == "context" {
                    self.context(&source, &dir, o, env, printer)
                } else {
                    self.latex(&source, &dir, o, env, printer)
                }
            }
        }
    }

    /// Runs an engine that converts one file to another; both live in the
    /// working directory, so that relative paths in the document work.
    fn via_files(
        &self,
        source: &str,
        extension: &str,
        arrange: impl Fn(String, String) -> Vec<String>,
        o: &Opts,
        env: &mut Env,
        printer: &mut Printer,
    ) -> Result<Vec<u8>> {
        let name = format!("panoxide{}", std::process::id());
        let from = Temporary(format!("./{name}-0.{extension}").into());
        let to = Temporary(format!("./{name}-1.pdf").into());
        std::fs::write(&from.0, source).map_err(|e| input::io_error(&from.path(), &e))?;
        let mut args = arrange(from.path(), to.path());
        let at = args.iter().position(|a| *a == from.path()).unwrap_or(0);
        args.splice(at..at, o.pdf_engine_opts.iter().cloned());
        let run = Run { args, vars: vec![], dir: None, stdin: None };
        self.report(&run, source, env, printer);
        let (success, out) = self.run(&run)?;
        match std::fs::read(&to.0) {
            Ok(pdf) if success && !pdf.is_empty() => Ok(pdf),
            _ => Err(failed(&String::from_utf8_lossy(&out))),
        }
    }

    fn html(
        &self,
        html: &str,
        title: Option<String>,
        opts: &WriterOptions,
        o: &Opts,
        env: &mut Env,
        printer: &mut Printer,
    ) -> Result<Vec<u8>> {
        let mut settings: Vec<String> = Vec::new();
        if self.program() == "wkhtmltopdf" {
            if matches!(opts.html_math_method, HtmlMathMethod::MathJax(_)) {
                let wait =
                    "MathJax.Hub.Register.StartupHook('End Typeset', function() { window.status = 'mathjax_loaded' });";
                settings.extend(["--run-script", wait, "--window-status", "mathjax_loaded"].map(String::from));
            }
            let variable = |k: &str| match opts.variables.get(k)? {
                Value::String(s) => Some(s.clone()),
                Value::Array(l) => l.first().and_then(Value::as_str).map(String::from),
                _ => None,
            };
            let mut set = |option: &str, value: Option<String>| {
                if let Some(v) = value {
                    settings.extend([format!("--{option}"), v]);
                }
            };
            set("page-size", variable("papersize"));
            set("title", variable("title").or(title));
            for (side, default) in [("bottom", "1.2in"), ("top", "1.25in"), ("right", "1.25in"), ("left", "1.25in")] {
                let option = format!("margin-{side}");
                let value = variable(&option).unwrap_or_else(|| default.into());
                set(&option, Some(value));
            }
            set("footer-html", variable("footer-html"));
            set("header-html", variable("header-html"));
            settings.push("--enable-local-file-access".into());
        }
        let with_flag = matches!(self.program(), "prince" | "pagedjs-cli");
        let arrange = |from: String, to: String| {
            let mut args = settings.clone();
            args.push(from);
            if with_flag {
                args.push("-o".into());
            }
            args.push(to);
            args
        };
        self.via_files(html, "html", arrange, o, env, printer)
    }

    fn context(
        &self,
        source: &str,
        dir: &Temporary,
        o: &Opts,
        env: &mut Env,
        printer: &mut Printer,
    ) -> Result<Vec<u8>> {
        std::fs::write(dir.0.join("input.tex"), source)?;
        let mut args = vec!["--batchmode".to_string()];
        args.extend(o.pdf_engine_opts.iter().cloned());
        args.push("input.tex".into());
        let run = Run { args, vars: vec![], dir: Some(&dir.0), stdin: None };
        self.report(&run, source, env, printer);
        let (success, out) = self.run(&run)?;
        match std::fs::read(dir.0.join("input.pdf")) {
            Ok(pdf) if success => Ok(pdf),
            _ => Err(failed(&String::from_utf8_lossy(&out))),
        }
    }

    fn latex(&self, source: &str, dir: &Temporary, o: &Opts, env: &mut Env, printer: &mut Printer) -> Result<Vec<u8>> {
        let tmp = dir.path();
        let file = format!("{tmp}/input.tex");
        let user_dir = o.pdf_engine_opts.iter().rev().find_map(|a| {
            ["-output-directory=", "--output-directory=", "-outdir=", "--outdir="]
                .iter()
                .find_map(|p| a.strip_prefix(p))
        });
        let out_dir = user_dir.unwrap_or(&tmp).to_string();
        let texinputs = format!("{tmp}:{}", std::env::var("TEXINPUTS").unwrap_or_default());
        let tex_vars = vec![("TEXINPUTS", texinputs), ("TEXMFOUTPUT", out_dir.clone())];
        let text = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (mut args, last, vars) = match self.program() {
            "latexmk" => {
                let args =
                    ["-interaction=batchmode", "-halt-on-error", "-pdf", "-quiet", &format!("-outdir={out_dir}")];
                (text(&args), file.clone(), tex_vars)
            }
            "tectonic" => (text(&["--outdir", &out_dir]), "-".to_string(), vec![]),
            _ => {
                let args = ["-halt-on-error", "-interaction", "nonstopmode", "-output-directory", &out_dir];
                (text(&args), file.clone(), tex_vars)
            }
        };
        args.extend(o.pdf_engine_opts.iter().cloned());
        args.push(last);
        // Tectonic reads the document from standard input and reruns on its own.
        let tectonic = self.program() == "tectonic";
        if !tectonic {
            std::fs::write(&file, source)?;
        }
        let run = Run { args, vars, dir: None, stdin: tectonic.then_some(source) };
        self.report(&run, source, env, printer);
        let base = format!("{out_dir}/{}", if tectonic { "texput" } else { "input" });
        for n in 1.. {
            env.info(format!("[makePDF] LaTeX run number {n}"));
            printer.flush(env);
            let (success, out) = self.run(&run)?;
            let out = String::from_utf8_lossy(&out).into_owned();
            env.info(format!("[makePDF] LaTeX output\n  {}", out.trim_end().replace('\n', "\n  ")).trim_end());
            printer.flush(env);
            let log = std::fs::read(format!("{base}.log")).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
            if !success {
                return Err(self.latex_error(log.as_deref().unwrap_or(&out)));
            }
            let log = log.unwrap_or_default();
            let again = Path::new(&format!("{base}.toc")).is_file()
                || log.lines().any(|l| l.split_once("Warning:").is_some_and(|w| w.1.contains("Rerun")));
            if n < 4 && again && !tectonic && self.program() != "latexmk" {
                continue;
            }
            missing_characters(&log, env);
            printer.flush(env);
            return std::fs::read(format!("{base}.pdf")).map_err(|_| failed(&out));
        }
        unreachable!("the loop returns after at most four runs")
    }

    /// The first error message of a LaTeX log, up to the line that shows its position.
    fn latex_error(&self, log: &str) -> Error {
        let mut message = String::new();
        let mut lines = log.lines().skip_while(|l| !l.starts_with('!')).peekable();
        if lines.peek().is_none() {
            return failed(&format!("{}\n", log.trim_end_matches('\n')));
        }
        for l in lines {
            message.push_str(l);
            message.push('\n');
            if l.starts_with("l.") {
                break;
            }
        }
        if message.contains("Package inputenc Error") && self.program().starts_with("pdflatex") {
            message.push_str("\nTry running pandoc with --pdf-engine=xelatex.");
        }
        failed(&message)
    }
}

/// Warnings about characters without a glyph in the chosen fonts.
fn missing_characters(log: &str, env: &mut Env) {
    for l in log.lines().filter_map(|l| l.strip_prefix("Missing character: ")) {
        let message = match l.strip_prefix("There is no ").and_then(|r| r.split_once(' ')) {
            Some((c, rest)) if c.chars().count() == 1 && !rest.starts_with("(U+") => {
                let code = c.chars().next().map_or(0, u32::from);
                format!("There is no {c} (U+{code:04X}) {rest}")
            }
            _ => l.to_string(),
        };
        env.warn(format!("Missing character: {message}"));
    }
}

/// Converts images that TeX engines cannot read: SVG to PDF, others to PNG.
fn convert_images(doc: &mut Pandoc, dir: &Path, dpi: i64, env: &mut Env) {
    let mut known: HashMap<String, Option<String>> = HashMap::new();
    map_inlines(doc, |i| {
        let Inline::Image(_, _, target) = i else { return };
        let source = target.0.clone();
        let converted = known.entry(source.clone()).or_insert_with(|| match convert(&source, dir, dpi) {
            Ok(new) => new,
            Err(e) => {
                env.warn(format!("Could not convert image {source}: {e}"));
                None
            }
        });
        if let Some(new) = converted {
            target.0.clone_from(new);
        }
    });
}

fn convert(source: &str, dir: &Path, dpi: i64) -> std::result::Result<Option<String>, String> {
    let extension = source.rsplit_once('.').map(|e| e.1.to_lowercase()).unwrap_or_default();
    let new = |ext: &str| dir.join(format!("{}.{ext}", sha1_hex(source.as_bytes()))).to_string_lossy().into_owned();
    match extension.as_str() {
        "svg" => {
            let new = new("pdf");
            let program = find_program("rsvg-convert").ok_or("check that rsvg-convert is in path.")?;
            let dpi = dpi.to_string();
            let args = ["-f", "pdf", "-a", "--dpi-x", &dpi, "--dpi-y", &dpi, "-o", &new, source];
            match Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).status() {
                Ok(s) if s.success() => Ok(Some(new)),
                Ok(_) => Err("conversion from SVG failed".into()),
                Err(e) => Err(e.to_string()),
            }
        }
        "gif" | "bmp" | "tif" | "tiff" | "webp" => {
            let new = new("png");
            let picture = image::open(source).map_err(|e| e.to_string())?;
            picture.save_with_format(&new, image::ImageFormat::Png).map_err(|e| e.to_string())?;
            Ok(Some(new))
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_show_the_relevant_part_of_the_log() {
        let t = Target { format: "latex".into(), engine: "pdflatex".into() };
        let log = "This is pdfTeX\n! Undefined control sequence.\nl.5 \\foo\nmore\n! Second\n";
        assert_eq!(t.latex_error(log).to_string(), "Error producing PDF.\n! Undefined control sequence.\nl.5 \\foo\n");
        assert_eq!(t.latex_error("no error").to_string(), "Error producing PDF.\nno error\n");
    }

    #[test]
    fn engines_must_fit_the_format() {
        let o =
            |engine: &str| Opts { pdf_engine: Some(engine.into()), output: Some("x.pdf".into()), ..Default::default() };
        let error = |e, to| target(&o(e), to).err().unwrap().to_string();
        assert_eq!(error("typst", "latex+smart"), "pdf-engine typst is not compatible with output format latex");
        assert_eq!(error("groff", "man"), "pdf-engine groff is not compatible with output format man");
    }
}
