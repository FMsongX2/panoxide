//! Included files, packages and the preamble.

use crate::block::Blocks;
use crate::parser::{Fail, P, R};
use crate::token::{tokenize, untokenize, Kind, Tok};
use panoxide_core::Error;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Replaces tabs by spaces up to the next tab stop.
pub(crate) fn expand_tabs(s: &str, stop: usize) -> std::borrow::Cow<'_, str> {
    if !s.contains('\t') || stop == 0 {
        return s.into();
    }
    let mut out = String::with_capacity(s.len() + 16);
    let mut col = 0;
    for c in s.chars() {
        match c {
            '\t' => {
                let n = stop - col % stop;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            '\n' => {
                out.push(c);
                col = 0;
            }
            c => {
                out.push(c);
                col += 1;
            }
        }
    }
    out.into()
}

impl P<'_> {
    fn read_text(&self, path: &Path) -> Option<String> {
        let bytes = self.env.read_file(path).ok()?;
        let s = String::from_utf8_lossy(&bytes).replace('\r', "");
        Some(s)
    }

    /// Looks a file up in the working directory and the resource path.
    fn find_file(&self, name: &str) -> Option<String> {
        if let Some(t) = self.files.get(name) {
            return Some(t.clone());
        }
        let p = Path::new(name);
        if let Some(t) = self.read_text(p) {
            return Some(t);
        }
        if p.is_absolute() {
            return None;
        }
        let tex_inputs = std::env::var("TEXINPUTS").unwrap_or_default();
        let dirs = self.env.resource_path.iter().cloned();
        let dirs = dirs.chain(tex_inputs.split(':').filter(|s| !s.is_empty()).map(PathBuf::from));
        dirs.map(|d| d.join(p)).find_map(|f| self.read_text(&f))
    }

    pub fn listing_file(&mut self, name: &str) -> Option<String> {
        let t = self.find_file(name);
        if t.is_none() {
            self.env.warn(format!("Could not load include file {name}"));
        }
        t
    }

    /// Commands that read files, and `\endinput`.
    pub fn file_command(&mut self, name: &str, out: &mut Blocks) -> R<bool> {
        if name == "endinput" {
            self.next()?;
            let floor = self.st.open_files.iter().rev().find(|f| f.1 < self.remaining()).map_or(0, |f| f.1);
            while self.remaining() > floor {
                self.raw_pop();
            }
            return Ok(true);
        }
        let t = self.next()?.unwrap();
        if self.raw_tex {
            let raw = self.raw_command(&t)?;
            let raw = if raw == t.text() { raw.trim_end().to_string() } else { raw };
            self.push_raw_block(&t, raw, out);
            return Ok(true);
        }
        self.skip_opts()?;
        if !self.peek_sym('{')? {
            return self.fail_here();
        }
        let arg = untokenize(&self.braced()?);
        let mut names = arg.split(',').map(|s| s.trim().trim_matches('"')).filter(|s| !s.is_empty());
        if name == "usepackage" {
            for n in names {
                let file = if n.ends_with(".sty") { n.to_string() } else { format!("{n}.sty") };
                if let Some(text) = self.find_file(&file) {
                    self.package(&file, &text)?;
                } else {
                    self.env.info(format!("Could not load include file {file} at line {} column {}", t.line, t.col));
                }
            }
            return Ok(true);
        }
        // Several names: pandoc keeps only the last file.
        let Some(n) = names.next_back() else { return Ok(true) };
        let Some((file, text)) = self.include_file(n, &t) else { return Ok(true) };
        if name == "subfile" {
            self.isolated(&file, &text, |p| {
                let r = p.blocks(out);
                if p.ended {
                    p.ended = false;
                    while p.raw_pop().is_some() {}
                }
                r
            })?;
            return Ok(true);
        }
        self.insert_file(&file, &text)?;
        Ok(true)
    }

    fn include_file(&mut self, name: &str, t: &Tok) -> Option<(String, String)> {
        let has_ext = Path::new(name).extension().is_some();
        let file = if has_ext { name.to_string() } else { format!("{name}.tex") };
        match self.find_file(&file) {
            Some(text) => Some((file, text)),
            None => {
                let col = self.raw_top().filter(|n| n.line == t.line).map_or(t.col, |n| n.col);
                self.env.warn(format!("Could not load include file {file} at line {} column {col}", t.line));
                None
            }
        }
    }

    /// Continues reading with the file's contents.
    fn insert_file(&mut self, file: &str, text: &str) -> R<()> {
        let floor = self.remaining();
        let mut open: Vec<(String, usize)> = self.st.open_files.iter().filter(|f| f.1 < floor).cloned().collect();
        if open.iter().filter(|f| f.0 == file).count() > 0 || open.len() > 200 {
            return Err(Fail::Fatal(Error::Parse(format!("Include file loop at {file}"))));
        }
        open.push((file.to_string(), floor));
        self.st.open_files = Rc::new(open);
        self.push_all(tokenize(text).into_iter());
        self.no_bracket = 0;
        Ok(())
    }

    /// Reads the definitions and metadata of a package, up to the first thing
    /// that cannot be read.
    fn package(&mut self, file: &str, text: &str) -> R<()> {
        self.push_back(Tok::new(Kind::End, ""));
        self.insert_file(file, text)?;
        let mut ignored = Vec::new();
        loop {
            self.broken = false;
            match self.attempt(|p| p.nested(|p| p.block(&mut ignored)))? {
                Some(true) => {}
                None if self.broken => {
                    // For a package that loads this one it is a plain failure.
                    self.broken = false;
                    return self.fail();
                }
                _ => break,
            }
        }
        self.ended = false;
        self.skip_all_ws()?;
        if let Some(t) = self.raw_top().filter(|t| !t.is_blank()) {
            let (line, col) = (t.line, t.col);
            let name = file.trim_end_matches(".sty");
            self.env.warn(format!("Parsing include file {name} failed at {file} line {line} column {col}"));
        }
        self.drop_part();
        Ok(())
    }

    /// Runs `f` on the file alone.
    fn isolated<T>(&mut self, file: &str, text: &str, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        self.push_back(Tok::new(Kind::End, ""));
        self.insert_file(file, text)?;
        let v = self.nested(f)?;
        if self.peek()?.is_some() {
            return self.fail_here();
        }
        self.drop_part();
        Ok(v)
    }

    /// `\input` inside a paragraph.
    pub fn input_inline(&mut self, name: &str, out: &mut crate::inline::Inlines) -> R<bool> {
        self.drop_star(name);
        if self.raw_tex {
            return self.raw_inline(out);
        }
        let mut none = Vec::new();
        self.file_command(name, &mut none)
    }

    /// Everything before `\begin{document}`: only definitions and metadata count.
    pub fn preamble(&mut self, out: &mut Blocks) -> R<()> {
        loop {
            self.skip_all_ws()?;
            let Some(t) = self.peek()? else { return Ok(()) };
            match t.kind {
                Kind::Symbol if t.is_sym('{') => {
                    self.braced()?;
                }
                Kind::Ctrl => {
                    let name = t.name().to_string();
                    if crate::macros::is_definition(&name) {
                        if !self.definition()? {
                            let t = self.next()?.unwrap();
                            let raw = self.raw_command(&t)?;
                            if !self.macros_on {
                                out.push(panoxide_core::ast::Block::RawBlock("latex".into(), raw));
                            }
                        }
                        continue;
                    }
                    match name.as_str() {
                        "begin" => match self.raw_env_name(1) {
                            Some((env, _)) if env == "document" => return Ok(()),
                            Some((env, len)) if env.starts_with("filecontents") => {
                                for _ in 0..len {
                                    self.next()?;
                                }
                                self.file_contents(&env)?;
                            }
                            _ => {
                                self.next()?;
                            }
                        },
                        "title" | "subtitle" | "subject" | "address" | "publishers" | "dedication" | "extratitle"
                        | "frontispiece" | "titlehead" | "uppertitleback" | "lowertitleback" | "date" | "author"
                        | "bibliography" | "addbibresource" | "newtheorem" | "theoremstyle" | "setmainlanguage"
                        | "setdefaultlanguage" | "input" | "include" | "subfile" | "usepackage" | "endinput"
                        | "graphicspath" | "ExplSyntaxOn" => {
                            let mut ignored = Vec::new();
                            if self.attempt(|p| p.block(&mut ignored))?.is_none() {
                                self.next()?;
                            }
                        }
                        "newtoggle" | "toggletrue" | "togglefalse" | "iftoggle" | "DeclareTitlecaseExclusions" => {
                            self.inline(&mut Vec::new())?;
                        }
                        _ => {
                            self.next()?;
                            // `\protected\def` has no effect.
                            if self
                                .raw_top()
                                .is_some_and(|t| t.kind == Kind::Ctrl && crate::macros::is_definition(t.name()))
                            {
                                self.attempt(|p| p.definition_text())?;
                            }
                        }
                    }
                }
                _ => {
                    self.next()?;
                }
            }
        }
    }

    /// `\begin{filecontents}[...]{name}` in the preamble defines a file.
    pub fn file_contents(&mut self, env: &str) -> R<()> {
        self.unexpanded(|p| {
            p.key_values()?;
            if !p.raw_top().is_some_and(|t| t.is_sym('{')) {
                return p.fail_here();
            }
            let name = untokenize(&p.captured_group()?);
            let mut blocks = Vec::new();
            p.verbatim_environment(env, &mut blocks)?;
            if let Some(panoxide_core::ast::Block::CodeBlock(_, text)) = blocks.pop() {
                p.files.insert(name.trim().to_string(), text + "\n");
            }
            Ok(())
        })
    }
}
