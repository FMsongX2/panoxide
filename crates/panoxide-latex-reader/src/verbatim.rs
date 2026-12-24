//! Verbatim text and program listings.

use crate::inline::Inlines;
use crate::parser::{P, R};
use crate::token::{untokenize, Kind};
use panoxide_core::ast::*;
use panoxide_core::builder::push_inline;

/// Language names of the listings package that pandoc maps to its own.
#[rustfmt::skip]
const LISTINGS_LANGUAGES: &[(&str, &str)] = &[
    ("ABAP", "abap"), ("ACM", "acm"), ("ACMscript", "acmscript"), ("ACSL", "acsl"), ("Ada", "ada"),
    ("Algol", "algol"), ("Ant", "ant"), ("Assembler", "gnuassembler"), ("Awk", "awk"),
    ("Basic", "purebasic"), ("C", "objectivec"), ("C++", "c++"), ("CIL", "cil"), ("Caml", "ocaml"),
    ("Clean", "clean"), ("Cobol", "cobol"), ("Comal80", "comal80"), ("Delphi", "delphi"),
    ("Eiffel", "eiffel"), ("Elan", "elan"), ("Euphoria", "euphoria"), ("Fortran", "fortran"),
    ("GAP", "gap"), ("GCL", "gcl"), ("Gnuplot", "gnuplot"), ("HTML", "html"), ("Haskell", "haskell"),
    ("IDL", "idl"), ("JVMIS", "jvmis"), ("Java", "java"), ("LLVM", "llvm"), ("Lingo", "lingo"),
    ("Lisp", "commonlisp"), ("Logo", "logo"), ("Lua", "lua"), ("ML", "ml"), ("Mathematica", "mathematica"),
    ("Matlab", "matlab"), ("Mercury", "mercury"), ("MetaPost", "metapost"), ("Miranda", "miranda"),
    ("Mizar", "mizar"), ("Modula-2", "modula2"), ("MuPAD", "mupad"), ("NASTRAN", "nastran"), ("OCL", "ocl"),
    ("Oberon-2", "oberon2"), ("Octave", "octave"), ("Oz", "oz"), ("PHP", "php"), ("PL/I", "pli"),
    ("POV", "pov"), ("PSTricks", "pstricks"), ("Pascal", "pascal"), ("Perl", "perl"), ("Plasm", "plasm"),
    ("PostScript", "postscript"), ("Prolog", "prolog"), ("Promela", "promela"), ("Python", "python"),
    ("R", "r"), ("RSL", "rsl"), ("Reduce", "reduce"), ("Rexx", "rexx"), ("Ruby", "ruby"), ("S", "s"),
    ("SAS", "sas"), ("SHELXL", "shelxl"), ("SPARQL", "sparql"), ("SQL", "sql"), ("Scala", "scala"),
    ("Scilab", "scilab"), ("Simula", "simula"), ("Swift", "swift"), ("TeX", "latex"),
    ("VBScript", "vbscript"), ("VHDL", "vhdl"), ("VRML", "vrml"), ("Verilog", "verilog"), ("XML", "xml"),
    ("XSLT", "xslt"), ("make", "makefile"),
];

/// Class of an included listing by file name extension.
#[rustfmt::skip]
const EXTENSIONS: &[(&str, &str)] = &[
    ("R", "r script"), ("abc", "abc"), ("ada", "ada"), ("adb", "ada"), ("ado", "stata"), ("ads", "ada"),
    ("asm", "intel x86 (fasm)"), ("asp", "asp"), ("awk", "awk"), ("bash", "bash"), ("bat", "ms-dos batch"),
    ("bib", "bibtex"), ("c", "c"), ("cc", "c++"), ("cfg", "ini files"), ("clj", "clojure"),
    ("cls", "latex"), ("cmake", "cmake"), ("coffee", "coffeescript"), ("conf", "toml"), ("cpp", "c++"),
    ("cs", "c#"), ("css", "css"), ("csv", "csv"), ("d", "d"), ("dart", "dart"), ("diff", "diff"),
    ("do", "stata"), ("dtd", "dtd"), ("el", "common lisp"), ("erl", "erlang"), ("ex", "elixir"),
    ("exs", "elixir"), ("f", "fortran (fixed format)"), ("f90", "fortran (free format)"),
    ("f95", "fortran (free format)"), ("for", "fortran (fixed format)"), ("fs", "fsharp"), ("go", "go"),
    ("gradle", "groovy"), ("graphql", "graphql"), ("groovy", "groovy"), ("h", "c"), ("hpp", "c++"),
    ("hs", "haskell"), ("htm", "django html template"), ("html", "django html template"),
    ("ini", "ini files"), ("java", "java"), ("jl", "julia"), ("js", "javascript"), ("json", "json"),
    ("jsp", "jsp"), ("kt", "kotlin"), ("lhs", "literate haskell"), ("lisp", "common lisp"),
    ("log", "log file (simplified)"), ("ltx", "latex"), ("lua", "lua"), ("m", "matlab"),
    ("markdown", "markdown"), ("md", "markdown"), ("mk", "makefile"), ("ml", "objective caml"),
    ("mli", "objective caml"), ("mm", "objective-c++"), ("nim", "nim"), ("org", "org mode"),
    ("pas", "pascal"), ("patch", "diff"), ("pl", "perl"), ("pm", "perl"), ("pp", "pascal"),
    ("proto", "protobuf"), ("ps1", "powershell"), ("py", "python"), ("r", "r script"), ("rb", "ruby"),
    ("rkt", "racket"), ("rnc", "relaxng-compact"), ("rs", "rust"), ("rst", "restructuredtext"),
    ("s", "gnu assembler"), ("sas", "sas"), ("sass", "sass"), ("scala", "scala"), ("scm", "scheme"),
    ("scss", "scss"), ("sed", "sed"), ("sh", "bash"), ("sql", "sql"), ("stan", "stan"), ("sty", "latex"),
    ("sv", "systemverilog"), ("svg", "xml"), ("swift", "swift"), ("tcl", "tcl/tk"), ("tex", "latex"),
    ("tf", "terraform"), ("toml", "toml"), ("ts", "typescript"), ("txt", "default"), ("v", "verilog"),
    ("vb", "monobasic"), ("vhd", "vhdl"), ("vhdl", "vhdl"), ("xml", "xml"), ("xsl", "xslt"),
    ("xslt", "xslt"), ("yaml", "yaml"), ("yml", "yaml"), ("zsh", "zsh"),
];

fn language_class(name: &str) -> String {
    match LISTINGS_LANGUAGES.binary_search_by_key(&name, |l| l.0) {
        Ok(i) => LISTINGS_LANGUAGES[i].1.to_string(),
        Err(_) => name.to_string(),
    }
}

/// Attributes from the options of a listing.
fn listing_attr(opts: &[(String, String)]) -> Attr {
    let get = |k: &str| opts.iter().find(|o| o.0 == k).map(|o| o.1.clone());
    let mut classes = Vec::new();
    if get("numbers").is_some_and(|v| v == "left") {
        classes.push("numberLines".to_string());
    }
    if let Some(l) = get("language") {
        classes.push(language_class(&l));
    }
    let kvs = opts
        .iter()
        .map(|(k, v)| (if k == "firstnumber" { "startFrom".to_string() } else { k.clone() }, v.clone()))
        .collect();
    Attr(String::new(), classes, kvs)
}

impl P<'_> {
    /// `[key=value,...]` directly after a command. Without macro expansion.
    pub fn key_values(&mut self) -> R<Option<Vec<(String, String)>>> {
        if !self.raw_top().is_some_and(|t| t.is_sym('[')) {
            return Ok(None);
        }
        self.attempt(|p| {
            p.next()?;
            let mut out = Vec::new();
            loop {
                p.raw_ws()?;
                let mut key = String::new();
                while let Some(t) = p.raw_top() {
                    if t.is_sym('=') || t.is_sym(',') || t.is_sym(']') {
                        break;
                    }
                    if t.is_sym('{') || t.is_sym('}') {
                        return p.fail();
                    }
                    key.push_str(t.text());
                    p.next()?;
                }
                let mut value = String::new();
                if p.raw_top().is_some_and(|t| t.is_sym('=')) {
                    p.next()?;
                    p.raw_ws()?;
                    if p.raw_top().is_some_and(|t| t.is_sym('{')) {
                        value = untokenize(&p.captured_group()?);
                        p.raw_ws()?;
                    } else {
                        let mut depth = 0;
                        while let Some(t) = p.raw_top() {
                            if depth == 0 && (t.is_sym(',') || t.is_sym(']')) {
                                break;
                            }
                            if t.is_sym('{') {
                                depth += 1;
                            } else if t.is_sym('}') {
                                depth -= 1;
                            }
                            value.push_str(t.text());
                            p.next()?;
                        }
                    }
                }
                let key = key.trim().to_string();
                if !key.is_empty() {
                    out.push((key, value.trim().to_string()));
                }
                match p.next()? {
                    Some(t) if t.is_sym(',') => {}
                    Some(t) if t.is_sym(']') => return Ok(out),
                    _ => return p.fail(),
                }
            }
        })
    }

    fn raw_ws(&mut self) -> R<()> {
        while self.raw_top().is_some_and(|t| t.is_blank()) {
            self.next()?;
        }
        Ok(())
    }

    /// Runs `f` without macro expansion.
    pub fn unexpanded<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let old = std::mem::replace(&mut self.expand, false);
        let r = f(self);
        self.expand = old;
        r
    }

    /// The text up to `\end{name}`, which is consumed.
    fn verbatim_text(&mut self, name: &str) -> R<String> {
        let mut s = String::new();
        loop {
            if self.raw_top().is_some_and(|t| t.is_ctrl("end")) {
                if let Some((n, len)) = self.raw_env_name(1) {
                    if n == name {
                        for _ in 0..len {
                            self.next()?;
                        }
                        return Ok(strip_ends(&s));
                    }
                }
            }
            let Some(t) = self.next()? else { return self.fail() };
            s.push_str(t.text());
        }
    }

    /// Verbatim environments, after `\begin{name}`.
    pub fn verbatim_environment(&mut self, name: &str, out: &mut Vec<Block>) -> R<()> {
        self.unexpanded(|p| {
            let attr = match name {
                "Verbatim" | "BVerbatim" => listing_attr(&p.key_values()?.unwrap_or_default()),
                "lstlisting" => {
                    let opts = p.key_values()?.unwrap_or_default();
                    let mut a = listing_attr(&opts);
                    if let Some((_, l)) = opts.iter().find(|o| o.0 == "label") {
                        a.0 = l.clone();
                    }
                    a
                }
                "minted" => {
                    let mut a = listing_attr(&p.key_values()?.unwrap_or_default());
                    if !p.raw_top().is_some_and(|t| t.is_sym('{')) {
                        return p.fail_here();
                    }
                    a.1.push(untokenize(&p.captured_group()?));
                    a
                }
                "code" => Attr(String::new(), vec!["haskell".into(), "literate".into()], vec![]),
                _ => Attr::empty(),
            };
            let text = p.verbatim_text(name)?;
            if name != "comment" {
                out.push(Block::CodeBlock(attr, text));
            }
            Ok(())
        })
    }

    /// Text between two equal delimiters on one line, or `None`.
    pub fn verbatim_delimited(&mut self) -> R<Option<String>> {
        let Some(t) = self.raw_top() else { return Ok(None) };
        if t.is_blank() {
            return Ok(None);
        }
        let c = t.first_char();
        if t.text().len() > c.len_utf8() {
            // The delimiter is only the first character of this token.
            let t = t.clone();
            self.raw_pop();
            let rest = t.retokenize(c.len_utf8(), false);
            self.push_all(rest.into_iter());
        } else {
            self.raw_pop();
        }
        self.verbatim_until(c).map(Some)
    }

    fn verbatim_until(&mut self, close: char) -> R<String> {
        let mut s = String::new();
        loop {
            match self.raw_top() {
                None => return self.fail_here(),
                Some(t) if t.kind == Kind::Newline => return self.fail_here(),
                Some(t) => {
                    if let Some(at) = t.text().find(close) {
                        let t = t.clone();
                        self.raw_pop();
                        s.push_str(&t.text()[..at]);
                        let rest = t.retokenize(at + close.len_utf8(), false);
                        self.push_all(rest.into_iter());
                        return Ok(s);
                    }
                    s.push_str(t.text());
                    self.raw_pop();
                }
            }
        }
    }

    /// `\verb|...|`.
    pub fn verb(&mut self, out: &mut Inlines) -> R<()> {
        self.next()?;
        self.unexpanded(|p| {
            if p.raw_top().is_some_and(|t| t.is_sym('*')) {
                p.next()?;
            }
            match p.verbatim_delimited()? {
                Some(s) => push_inline(out, Inline::Code(Attr::empty(), s)),
                None => return p.fail_here(),
            }
            Ok(())
        })
    }

    /// `\lstinline` and `\mintinline`.
    pub fn inline_listing(&mut self, name: &str, out: &mut Inlines) -> R<()> {
        let v = self.unexpanded(|p| {
            p.next()?;
            let opts = p.key_values()?.unwrap_or_default();
            let class = if name == "mintinline" {
                p.raw_ws()?;
                if !p.raw_top().is_some_and(|t| t.is_sym('{')) {
                    return p.fail_here();
                }
                Some(untokenize(&p.captured_group()?))
            } else {
                opts.iter().find(|o| o.0 == "language").map(|o| language_class(&o.1))
            };
            let text = if p.raw_top().is_some_and(|t| t.is_sym('{')) {
                p.raw_pop();
                p.verbatim_until('}')?
            } else {
                match p.verbatim_delimited()? {
                    Some(t) => t,
                    None => return p.fail_here(),
                }
            };
            Ok(Inline::Code(Attr(String::new(), class.into_iter().collect(), vec![]), text))
        })?;
        push_inline(out, v);
        Ok(())
    }

    /// `\lstinputlisting[...]{file}` and `\inputminted{lang}{file}`.
    pub fn input_listing(&mut self, name: &str, out: &mut Vec<Block>) -> R<()> {
        self.next()?;
        let opts = self.unexpanded(|p| p.key_values())?.unwrap_or_default();
        let mut attr = listing_attr(&opts);
        if name == "inputminted" {
            attr.1.push(self.braced_text()?);
        }
        let file = self.braced_text()?;
        let file = file.trim().trim_matches('"');
        if name != "inputminted" {
            attr.0 = opts.iter().find(|o| o.0 == "label").map(|o| o.1.clone()).unwrap_or_default();
            if !attr.1.iter().any(|c| c != "numberLines") {
                let ext = file.rsplit_once('.').map_or("", |f| f.1);
                if let Ok(i) = EXTENSIONS.binary_search_by_key(&ext, |e| e.0) {
                    attr.1.push(EXTENSIONS[i].1.to_string());
                }
            }
        }
        let text = self.listing_file(file).unwrap_or_default();
        let number = |k: &str| opts.iter().find(|o| o.0 == k).and_then(|o| o.1.parse::<usize>().ok());
        let first = number("firstline").unwrap_or(1).max(1);
        let last = number("lastline").unwrap_or(usize::MAX);
        let lines: Vec<&str> =
            text.lines().skip(first - 1).take((last.saturating_add(1)).saturating_sub(first)).collect();
        out.push(Block::CodeBlock(attr, lines.join("\n")));
        Ok(())
    }

    /// Lines starting with `>` in literate Haskell.
    pub fn bird_track(&mut self, out: &mut Vec<Block>) -> R<bool> {
        let r = self.unexpanded(|p| {
            p.attempt(|p| {
                let mut lines: Vec<String> = Vec::new();
                while p.raw_top().is_some_and(|t| t.is_sym('>') && t.col == 1) {
                    p.next()?;
                    let mut line = String::new();
                    while let Some(t) = p.raw_top() {
                        if t.kind == Kind::Newline {
                            p.next()?;
                            break;
                        }
                        line.push_str(t.text());
                        p.next()?;
                    }
                    lines.push(line);
                }
                Ok(lines)
            })
        })?;
        let Some(mut lines) = r else { return Ok(false) };
        if lines.iter().all(|l| l.is_empty() || l.starts_with(' ')) {
            for l in &mut lines {
                if !l.is_empty() {
                    l.remove(0);
                }
            }
        }
        let attr = Attr(String::new(), vec!["haskell".into(), "literate".into()], vec![]);
        out.push(Block::CodeBlock(attr, lines.join("\n")));
        Ok(true)
    }

    /// The contents of `alltt`: ordinary markup in which blanks count.
    pub fn alltt(blocks: Vec<Block>) -> Vec<Block> {
        blocks
            .into_iter()
            .map(|b| match b {
                Block::Para(v) => Block::Para(alltt_inlines(v)),
                b => b,
            })
            .collect()
    }
}

fn alltt_inlines(v: Inlines) -> Inlines {
    v.into_iter()
        .map(|i| match i {
            Inline::Str(s) => Inline::Code(Attr::empty(), s),
            Inline::Space => Inline::RawInline("latex".into(), "\\ ".into()),
            Inline::SoftBreak => Inline::LineBreak,
            Inline::Emph(x) => Inline::Emph(alltt_inlines(x)),
            Inline::Strong(x) => Inline::Strong(alltt_inlines(x)),
            Inline::Underline(x) => Inline::Underline(alltt_inlines(x)),
            Inline::Strikeout(x) => Inline::Strikeout(alltt_inlines(x)),
            Inline::SmallCaps(x) => Inline::SmallCaps(alltt_inlines(x)),
            Inline::Superscript(x) => Inline::Superscript(alltt_inlines(x)),
            Inline::Subscript(x) => Inline::Subscript(alltt_inlines(x)),
            Inline::Quoted(q, x) => Inline::Quoted(q, alltt_inlines(x)),
            Inline::Link(a, x, t) => Inline::Link(a, alltt_inlines(x), t),
            Inline::Span(a, x) => Inline::Span(a, alltt_inlines(x)),
            o => o,
        })
        .collect()
}

/// Drops a blank first line and a blank last line.
fn strip_ends(s: &str) -> String {
    let s = match s.split_once('\n') {
        Some((first, rest)) if first.trim_matches([' ', '\t']).is_empty() => rest,
        _ => s,
    };
    match s.rsplit_once('\n') {
        Some((rest, last)) if last.trim_matches([' ', '\t']).is_empty() => rest.to_string(),
        _ => s.to_string(),
    }
}

/// Undoes the escapes that pandoc's own writer puts into `\passthrough{\lstinline!...!}`.
pub(crate) fn unescape_passthrough(v: &mut Inlines) {
    for i in v {
        if let Inline::Code(_, s) = i {
            if s.contains('\\') {
                let mut out = String::with_capacity(s.len());
                let mut it = s.chars().peekable();
                while let Some(c) = it.next() {
                    match (c, it.peek()) {
                        ('\\', Some(n @ ('\\' | '%' | '{' | '}'))) => {
                            out.push(*n);
                            it.next();
                        }
                        _ => out.push(c),
                    }
                }
                *s = out;
            }
        }
    }
}
