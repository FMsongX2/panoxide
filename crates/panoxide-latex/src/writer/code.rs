//! Code blocks and inline code.

use super::escape::{label, Context as Esc};
use super::*;
use panoxide_core::ast::Attr;
use panoxide_core::util::is_alnum;
use panoxide_core::{ext, Highlighting};
use panoxide_highlight::{self as highlight, Target};
use panoxide_layout::{cr, flush, literal};

/// Names of languages in the listings package, by class in lower case.
const LISTINGS_LANGUAGES: &[(&str, &str)] = &[
    ("abap", "ABAP"),
    ("acsl", "ACSL"),
    ("ada", "Ada"),
    ("algol", "Algol"),
    ("ant", "Ant"),
    ("assembler", "Assembler"),
    ("awk", "Awk"),
    ("bash", "bash"),
    ("c", "C"),
    ("c++", "{C++}"),
    ("cil", "CIL"),
    ("clean", "Clean"),
    ("cobol", "Cobol"),
    ("commonlisp", "Lisp"),
    ("comsol", "Comsol"),
    ("cpp", "{C++}"),
    ("cs", "C"),
    ("csh", "csh"),
    ("delphi", "Delphi"),
    ("eiffel", "Eiffel"),
    ("elan", "Elan"),
    ("elisp", "elisp"),
    ("erlang", "erlang"),
    ("euphoria", "Euphoria"),
    ("fortran", "Fortran"),
    ("gap", "GAP"),
    ("gcl", "GCL"),
    ("gnuassembler", "Assembler"),
    ("gnuplot", "Gnuplot"),
    ("go", "Go"),
    ("haskell", "Haskell"),
    ("html", "HTML"),
    ("idl", "IDL"),
    ("inform", "inform"),
    ("java", "Java"),
    ("jvmis", "JVMIS"),
    ("ksh", "ksh"),
    ("latex", "TeX"),
    ("lingo", "Lingo"),
    ("lisp", "Lisp"),
    ("llvm", "LLVM"),
    ("logo", "Logo"),
    ("lua", "Lua"),
    ("make", "make"),
    ("makefile", "make"),
    ("mathematica", "Mathematica"),
    ("matlab", "Matlab"),
    ("mercury", "Mercury"),
    ("metapost", "MetaPost"),
    ("miranda", "Miranda"),
    ("mizar", "Mizar"),
    ("ml", "ML"),
    ("modula2", "{Modula-2}"),
    ("monobasic", "Basic"),
    ("mupad", "MuPAD"),
    ("nastran", "NASTRAN"),
    ("oberon2", "{Oberon-2}"),
    ("objectivec", "C"),
    ("ocaml", "Caml"),
    ("octave", "Octave"),
    ("oorexx", "OORexx"),
    ("oz", "Oz"),
    ("pascal", "Pascal"),
    ("perl", "Perl"),
    ("php", "PHP"),
    ("plasm", "Plasm"),
    ("pli", "{PL/I}"),
    ("postscript", "PostScript"),
    ("pov", "POV"),
    ("prolog", "Prolog"),
    ("promela", "Promela"),
    ("pstricks", "PSTricks"),
    ("purebasic", "Basic"),
    ("python", "Python"),
    ("r", "R"),
    ("reduce", "Reduce"),
    ("rexx", "Rexx"),
    ("rsl", "RSL"),
    ("ruby", "Ruby"),
    ("s", "S"),
    ("sas", "SAS"),
    ("scala", "Scala"),
    ("scilab", "Scilab"),
    ("sh", "sh"),
    ("shelxl", "SHELXL"),
    ("simula", "Simula"),
    ("sparql", "SPARQL"),
    ("sql", "SQL"),
    ("swift", "Swift"),
    ("tcl", "tcl"),
    ("tex", "TeX"),
    ("vbscript", "VBScript"),
    ("verilog", "Verilog"),
    ("vhdl", "VHDL"),
    ("vrml", "VRML"),
    ("xml", "XML"),
    ("xslt", "XSLT"),
];

fn listings_language(classes: &[String]) -> Option<&'static str> {
    classes.iter().find_map(|c| {
        let c = c.to_ascii_lowercase();
        LISTINGS_LANGUAGES.iter().find(|(class, _)| *class == c).map(|(_, name)| *name)
    })
}

impl Writer<'_> {
    pub(super) fn code_block(&mut self, attr: &Attr, code: &str) -> Doc {
        let Attr(id, classes, _) = attr;
        if self.opts.has(ext::LITERATE_HASKELL)
            && classes.iter().any(|c| c == "haskell")
            && classes.iter().any(|c| c == "literate")
        {
            return flush(
                self.code_anchor(id) + literal("\\begin{code}") + cr() + literal(code) + cr() + literal("\\end{code}"),
            ) + cr();
        }
        if self.opts.highlighting == Highlighting::Idiomatic {
            return self.listing(attr, code);
        }
        let env = if self.in_note {
            self.features.code_in_note = true;
            "Verbatim"
        } else {
            "verbatim"
        };
        let end = format!("\\end{{{env}}}");
        // The code would end a verbatim environment.
        let highlighted = if code.contains(&end) {
            let classes = if classes.is_empty() { vec![String::new()] } else { classes.clone() };
            self.highlighted(Target::LatexBlock, &Attr(String::new(), classes, attr.2.clone()), code)
        } else if matches!(self.opts.highlighting, Highlighting::Style(_)) {
            self.highlighted(Target::LatexBlock, attr, code)
        } else {
            None
        };
        let body = match highlighted {
            // The text ends its own line, which shows at the end of a standalone document.
            Some(text) => literal(&text) + Doc::NewLine,
            None => literal(&format!("\\begin{{{env}}}")) + cr() + literal(code) + cr() + literal(&end),
        };
        flush(self.code_anchor(id) + body) + cr()
    }

    fn code_anchor(&self, id: &str) -> Doc {
        let anchor = self.anchor(id);
        if anchor.is_empty() {
            anchor
        } else {
            anchor + literal("%") + cr()
        }
    }

    fn listing(&mut self, Attr(id, classes, kvs): &Attr, code: &str) -> Doc {
        self.features.listings = true;
        self.features.code_in_note |= self.in_note;
        let mut options = Vec::new();
        if let Some(language) = listings_language(classes) {
            options.push(format!("language={language}"));
        }
        if classes.iter().any(|c| matches!(c.as_str(), "numberLines" | "number" | "number-lines")) {
            options.push("numbers=left".into());
        }
        for (k, v) in kvs {
            options.push(match k.as_str() {
                "startFrom" => format!("firstnumber={v}"),
                _ if v.chars().all(is_alnum) => format!("{k}={v}"),
                _ => format!("{k}={{{}}}", self.escaper.escape(Esc::Text, v)),
            });
        }
        if !id.is_empty() {
            options.push(format!("label={}", label(id)));
        }
        let options = if options.is_empty() { String::new() } else { format!("[{}]", options.join(", ")) };
        flush(
            literal(&format!("\\begin{{lstlisting}}{options}"))
                + cr()
                + literal(code)
                + cr()
                + literal("\\end{lstlisting}"),
        ) + cr()
            + cr()
    }

    pub(super) fn inline_code(&mut self, attr: &Attr, code: &str) -> Doc {
        let protect = if self.in_caption && !self.in_soul { "\\protect" } else { "" };
        if self.in_heading || self.in_term {
            return literal(&self.escaper.escape(Esc::Code, code)).in_command("\\texttt");
        }
        match self.opts.highlighting {
            Highlighting::Idiomatic => {
                self.features.listings = true;
                let mut options = Vec::new();
                if let Some(language) = listings_language(&attr.1) {
                    options.push(format!("language={language}"));
                }
                options.extend(attr.2.iter().map(|(k, v)| format!("{k}={v}")));
                let options = if options.is_empty() { String::new() } else { format!("[{}]", options.join(", ")) };
                let delimiter = "!\"'()*,-./:;?@".chars().find(|c| !code.contains(*c)).unwrap_or('!');
                let mut text = String::with_capacity(code.len());
                for c in code.chars() {
                    if matches!(c, '\\' | '%' | '{' | '}' | '#' | '&' | '_' | '~' | '^') {
                        text.push('\\');
                    }
                    text.push(c);
                }
                literal(&format!("{protect}\\passthrough{{\\lstinline{options}{delimiter}{text}{delimiter}}}"))
            }
            Highlighting::Style(_) => match self.highlighted(Target::LatexInline, attr, code) {
                Some(text) => literal(&format!("{protect}{text}")),
                None => literal(protect) + literal(&self.escaper.escape(Esc::Code, code)).in_command("\\texttt"),
            },
            Highlighting::None => {
                literal(protect) + literal(&self.escaper.escape(Esc::Code, code)).in_command("\\texttt")
            }
        }
    }

    fn highlighted(&mut self, target: Target, attr: &Attr, code: &str) -> Option<String> {
        match highlight::try_format(target, attr, code, "") {
            Ok(text) => {
                self.features.highlighting |= text.is_some();
                text
            }
            Err(e) => {
                self.env.warn(format!("Could not highlight code block:\n{e}"));
                None
            }
        }
    }
}

trait InCommand {
    fn in_command(self, name: &str) -> Doc;
}

impl InCommand for Doc {
    fn in_command(self, name: &str) -> Doc {
        literal(name) + panoxide_layout::braces(self)
    }
}
