//! Block elements and environments.

use crate::inline::{attr, str, Inlines};
use crate::parser::{Fail, P, R};
use crate::token::{untokenize, Kind, Tok};
use panoxide_core::ast::*;
use panoxide_core::builder::trim_inlines;

pub(crate) type Blocks = Vec<Block>;

/// Commands that end a paragraph and are kept as raw TeX.
const RAW_BLOCK_COMMANDS: &[&str] = &[
    "addcontentsline",
    "addtocontents",
    "addtocounter",
    "bibliographystyle",
    "hyperdef",
    "listoffigures",
    "listoftables",
    "makeglossary",
    "makeindex",
    "maketitle",
    "markboth",
    "markleft",
    "markright",
    "pdfannot",
    "pdfstringdef",
    "special",
];

/// Raw commands that stand alone at the beginning of a paragraph but do not
/// interrupt one.
const RAW_EITHER: &[&str] = &["clearpage", "hspace", "newpage", "pagebreak", "vspace"];

/// Other commands with a meaning at the block level that end a paragraph.
const BLOCK_COMMANDS: &[&str] = &[
    "DeclareKeys",
    "DeclareTitlecaseExclusions",
    "ExplSyntaxOff",
    "ExplSyntaxOn",
    "PackageError",
    "ProcessKeyOptions",
    "SetKeys",
    "ShowCommand",
    "addbibresource",
    "address",
    "author",
    "bibliography",
    "blockcquote",
    "blockquote",
    "caption",
    "centerline",
    "chapter",
    "closing",
    "date",
    "dedication",
    "documentclass",
    "endinput",
    "epigraph",
    "extratitle",
    "fancybreak",
    "frontispiece",
    "lowertitleback",
    "titlehead",
    "uppertitleback",
    "foreignblockcquote",
    "foreignblockquote",
    "framesubtitle",
    "frametitle",
    "graphicspath",
    "hrule",
    "hyphenblockcquote",
    "hyphenblockquote",
    "include",
    "inputminted",
    "item",
    "lstinputlisting",
    "minisec",
    "newtheorem",
    "opening",
    "par",
    "paragraph",
    "parbox",
    "part",
    "pfbreak",
    "plainbreak",
    "plainfancybreak",
    "publishers",
    "raggedright",
    "rule",
    "section",
    "setdefaultlanguage",
    "setmainlanguage",
    "signature",
    "strut",
    "subfile",
    "subject",
    "subparagraph",
    "subsection",
    "subsubsection",
    "subtitle",
    "theoremstyle",
    "title",
    "titleformat",
    "usepackage",
    "write",
];

/// Known environments that are not skipped when their contents cannot be read.
const HARD_ENVIRONMENTS: &[&str] = &[
    "abstract",
    "center",
    "letter",
    "obeylines",
    "proof",
    "quotation",
    "quote",
    "sloppypar",
    "subfigure",
    "table",
    "table*",
    "verse",
];

impl P<'_> {
    pub fn is_block_command(&self, name: &str) -> bool {
        RAW_BLOCK_COMMANDS.contains(&name) || BLOCK_COMMANDS.contains(&name)
    }

    pub fn blocks(&mut self, out: &mut Blocks) -> R<()> {
        while self.block(out)? {}
        Ok(())
    }

    pub fn collect_blocks(&mut self) -> R<Blocks> {
        let mut v = Vec::new();
        self.blocks(&mut v)?;
        Ok(v)
    }

    /// Parses one block. Returns `false` if there is none.
    pub fn block(&mut self, out: &mut Blocks) -> R<bool> {
        if self.ended {
            return Ok(false);
        }
        self.skip_all_ws()?;
        let bird = self.lhs && self.peek()?.is_some_and(|t| t.is_sym('>') && t.col == 1);
        if bird && self.bird_track(out)? {
            return Ok(true);
        }
        let Some(t) = self.peek()? else { return Ok(false) };
        match t.kind {
            Kind::Ctrl => {
                let name = t.name().to_string();
                if crate::macros::is_definition(&name) && self.definition()? {
                    return Ok(true);
                }
                if !self.macros_on && crate::macros::is_definition(&name) {
                    let raw = self.definition_text()?;
                    out.push(Block::RawBlock("latex".into(), raw));
                    return Ok(true);
                }
                if matches!(name.as_str(), "newtoggle" | "toggletrue" | "togglefalse") {
                    return self.inline(&mut Vec::new());
                }
                if name == "begin" {
                    if let Some(done) = self.environment(out)? {
                        return Ok(done);
                    }
                } else if name == "end" {
                    return Ok(false);
                } else if let Some(done) = self.block_command(&name, out)? {
                    return Ok(done);
                }
            }
            Kind::Symbol if t.is_sym('{') => {
                if self.paragraph(out)? {
                    return Ok(true);
                }
                self.next()?;
                self.group_blocks(out)?;
                return Ok(true);
            }
            _ => {}
        }
        self.paragraph(out)
    }

    fn paragraph(&mut self, out: &mut Blocks) -> R<bool> {
        let mut v = Vec::new();
        if !self.inline(&mut v)? {
            return Ok(false);
        }
        self.inlines(&mut v)?;
        trim_inlines(&mut v);
        if !v.is_empty() {
            out.push(Block::Para(v));
        }
        Ok(true)
    }

    /// Commands handled at the block level; `None` hands over to paragraphs.
    fn block_command(&mut self, name: &str, out: &mut Blocks) -> R<Option<bool>> {
        if section_level(name).is_none() && BLOCK_COMMANDS.contains(&name) && name != "minisec" {
            self.drop_star(name);
        }
        if let Some((level, unnumbered)) = section_level(name) {
            self.next()?;
            self.section(level, unnumbered, name, out)?;
            return Ok(Some(true));
        }
        if RAW_BLOCK_COMMANDS.contains(&name) || RAW_EITHER.contains(&name) {
            let t = self.next()?.unwrap();
            let raw = self.raw_command(&t)?;
            self.push_raw_block(&t, raw, out);
            return Ok(Some(true));
        }
        match name {
            "item" => {
                if self.st.in_list_item {
                    return Ok(Some(false));
                }
                self.next()?;
                self.skip_overlay()?;
                self.skip_opts()?;
            }
            "par" | "strut" | "raggedright" | "ExplSyntaxOff" | "ProcessKeyOptions" => {
                self.next()?;
                if matches!(name, "ProcessKeyOptions" | "par") {
                    self.skip_opts()?;
                }
            }
            "centering" if !self.raw_tex => {
                let t = self.next()?.unwrap();
                self.raw_command(&t)?;
            }
            "ExplSyntaxOn" => {
                while let Some(t) = self.next()? {
                    if t.is_ctrl("ExplSyntaxOff") {
                        break;
                    }
                }
            }
            "hrule" | "pfbreak" => {
                self.next()?;
                out.push(Block::HorizontalRule);
            }
            "plainbreak" | "fancybreak" | "plainfancybreak" => {
                self.next()?;
                self.eat_sym('*')?;
                for _ in 0..if name == "plainfancybreak" { 3 } else { 1 } {
                    self.braced()?;
                }
                out.push(Block::HorizontalRule);
            }
            "rule" => {
                self.next()?;
                self.skip_opts()?;
                let width = untokenize(&self.tok_arg()?);
                self.tok_arg()?;
                // Struts are invisible.
                let digits = &width[..width.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(width.len())];
                if !digits.starts_with('0') || digits.contains(|c| !matches!(c, '0' | '.')) {
                    out.push(Block::HorizontalRule);
                }
            }
            "caption" => {
                self.next()?;
                let r = self.caption();
                // For a figure this is as bad as a missing end.
                self.missing_end |= r.is_err();
                r?;
            }
            "label" if self.st.in_figure => {
                self.next()?;
                let l = self.braced_text()?;
                self.set_last_label(Some(&l));
            }
            "DeclareTitlecaseExclusions" => return self.inline(&mut Vec::new()).map(Some),
            "centerline" | "opening" | "closing" => {
                self.next()?;
                let mut v = self.inline_arg()?;
                panoxide_core::builder::trim_inlines(&mut v);
                out.push(Block::Para(v));
            }
            "parbox" => {
                let cell = std::mem::take(&mut self.st.in_cell);
                self.next()?;
                self.skip_opts()?;
                self.braced()?;
                self.block_arg(out)?;
                self.st.in_cell = cell;
            }
            "epigraph" => {
                self.next()?;
                let mut v = Vec::new();
                self.block_arg(&mut v)?;
                self.block_arg(&mut v)?;
                out.push(Block::Div(attr("", &["epigraph"], &[]), v));
            }
            "blockquote" | "blockcquote" | "foreignblockquote" | "foreignblockcquote" | "hyphenblockquote"
            | "hyphenblockcquote" => self.block_quote_command(name, out)?,
            "textcolor" | "colorbox" => {
                let m = self.mark();
                if self.paragraph(out)? {
                    self.commit(m);
                    return Ok(Some(true));
                }
                self.reset(m);
                self.next()?;
                self.skip_opts()?;
                let color = self.braced_text()?;
                let mut v = Vec::new();
                self.block_arg(&mut v)?;
                let prop = if name == "textcolor" { "color" } else { "background-color" };
                out.push(Block::Div(attr("", &[], &[("style", &format!("{prop}: {color}"))]), v));
            }
            "hypertarget" => {
                let m = self.mark();
                self.next()?;
                let id = self.braced_text()?;
                self.skip_ws()?;
                if !self.peek_sym('{')? {
                    self.reset(m);
                    return Ok(None);
                }
                self.commit(m);
                let mut v = Vec::new();
                self.block_arg(&mut v)?;
                if v.len() == 1 && matches!(&v[0], Block::Header(1, a, _) if a.0 == id) {
                    out.append(&mut v);
                } else {
                    out.push(Block::Div(Attr(id, vec![], vec![]), v));
                }
            }
            "documentclass" => {
                self.next()?;
                self.skip_opts()?;
                self.braced()?;
                self.preamble(out)?;
            }
            "title" | "subtitle" | "subject" | "address" | "publishers" | "dedication" | "extratitle"
            | "frontispiece" | "titlehead" | "uppertitleback" | "lowertitleback" | "date" | "author" | "signature" => {
                self.next()?;
                self.metadata(name)?;
            }
            "bibliography" | "addbibresource" => {
                self.next()?;
                self.skip_opts()?;
                let files = self.braced_text()?;
                self.add_bibliography(&files);
            }
            "newtheorem" => {
                self.next()?;
                self.new_theorem()?;
            }
            "theoremstyle" => {
                self.next()?;
                use crate::theorem::Style;
                self.theorem_style = match self.braced_text()?.trim() {
                    "plain" => Style::Plain,
                    "definition" => Style::Definition,
                    "remark" => Style::Remark,
                    // Styles of the document's own change nothing.
                    _ => self.theorem_style,
                };
            }
            "setmainlanguage" | "setdefaultlanguage" => {
                self.next()?;
                let opts = self.bracketed()?.map(|t| untokenize(&t)).unwrap_or_default();
                let l = self.braced_text()?;
                if let Some(tag) = crate::lang::polyglossia_to_bcp47(l.trim(), &opts) {
                    self.st.lang = Some(tag.as_str().into());
                    self.meta_mut("lang").insert("lang".into(), MetaValue::MetaInlines(vec![str(tag)]));
                }
            }
            "titleformat" if self.raw_tex => {
                let t = self.peek()?.cloned().unwrap();
                let ((), toks) = self.capture(|p| {
                    p.next()?;
                    p.eat_sym('*')?;
                    p.skip_opts()?;
                    p.braced()?;
                    p.skip_opts()?;
                    (0..4).try_for_each(|_| p.braced().map(|_| ()))
                })?;
                self.push_raw_block(&t, untokenize(&toks), out);
            }
            "PackageError" | "ShowCommand" | "DeclareKeys" | "SetKeys" | "graphicspath" | "titleformat" => {
                self.next()?;
                self.skip_opts()?;
                let n = match name {
                    "PackageError" => 3,
                    "titleformat" => 5,
                    _ => 1,
                };
                self.eat_sym('*')?;
                if name == "graphicspath" {
                    self.skip_ws()?;
                }
                if name == "ShowCommand" {
                    self.next()?;
                } else {
                    for i in 0..n {
                        self.braced()?;
                        if name == "titleformat" && i == 0 {
                            self.skip_opts()?;
                        }
                    }
                }
            }
            "write" => {
                let t = self.next()?.unwrap();
                let mut s = t.text().trim_end().to_string();
                self.raw_dimension(&mut s, false)?;
                self.skip_ws()?;
                let arg = self.braced()?;
                s.push_str(&format!("{{{}}}", untokenize(&arg)));
                self.push_raw_block(&t, s, out);
            }
            "input" | "expandableinput" | "include" | "subfile" | "usepackage" | "endinput" => {
                return self.file_command(name, out).map(Some)
            }
            "lstinputlisting" | "inputminted" => self.input_listing(name, out)?,
            _ => {
                let glue = matches!(name, "hskip" | "vskip" | "mskip" | "kern" | "mkern");
                if self.is_inline_command(name) && !glue && !crate::symbols::SIZE_COMMANDS.contains(&name) {
                    return Ok(None);
                }
                return self.raw_block(out).map(|b| b.then_some(true));
            }
        }
        Ok(Some(true))
    }

    pub fn push_raw_block(&mut self, t: &Tok, raw: String, out: &mut Blocks) {
        if self.raw_tex {
            out.push(Block::RawBlock("latex".into(), raw));
        } else {
            self.skipped(t, &raw);
        }
    }

    /// A braced argument holding blocks.
    pub fn block_arg(&mut self, out: &mut Blocks) -> R<()> {
        self.skip_ws()?;
        self.expect_sym('{')?;
        let mut sole = 0;
        while self.enter_sole_group()? {
            sole += 1;
        }
        if sole == 0 {
            return self.group_blocks(out);
        }
        self.group(|p| {
            let saved = p.enter_group();
            p.blocks(out)?;
            p.leave_group(saved);
            Ok(())
        })?;
        for _ in 0..sole {
            self.close_group()?;
        }
        self.expect_sym('}')
    }

    /// Blocks up to the end of a group, whose beginning has been consumed. Any
    /// closing token before a block ends it.
    fn group_blocks(&mut self, out: &mut Blocks) -> R<()> {
        self.group(|p| {
            let saved = p.enter_group();
            loop {
                p.skip_all_ws()?;
                if p.peek()?.is_some_and(Tok::closes_group) || !p.block(out)? {
                    break;
                }
            }
            p.leave_group(saved);
            Ok(())
        })?;
        self.close_group()
    }

    /// A braced group or a single token, unparsed.
    pub fn tok_arg(&mut self) -> R<Vec<Tok>> {
        self.skip_ws()?;
        if self.peek_sym('{')? {
            return self.braced();
        }
        match self.next_char()? {
            Some(t) if !t.is_sym('}') => Ok(vec![t]),
            _ => self.fail(),
        }
    }

    /// Unknown commands forming a block of their own: a sequence of raw
    /// commands and block commands up to the end of the line.
    fn raw_block(&mut self, out: &mut Blocks) -> R<bool> {
        let r = self.attempt(|p| {
            let mut v = Vec::new();
            // Set after a command that is not raw.
            let mut done = false;
            loop {
                if !std::mem::take(&mut done) {
                    let t = p.peek()?.unwrap().clone();
                    let raw = if crate::macros::is_definition(t.name()) {
                        p.definition_text()?
                    } else {
                        p.next()?;
                        let bare = crate::symbols::SIZE_COMMANDS.contains(&t.name());
                        let needs_dimension = matches!(t.name(), "hskip" | "vskip" | "mskip" | "kern" | "mkern");
                        let raw = if bare { t.text().to_string() } else { p.raw_command(&t)? };
                        if needs_dimension && raw.trim_end() == t.text().trim_end() {
                            return p.fail();
                        }
                        raw
                    };
                    p.push_raw_block(&t, raw, &mut v);
                }
                let part = p.peek()?.is_none() && p.at_end_mark();
                match p.peek()? {
                    None if part => return p.fail(),
                    None => return Ok(v),
                    Some(t) if t.kind == Kind::Newline => return Ok(v),
                    Some(t) if t.kind == Kind::Spaces => {
                        p.next()?;
                        let part = p.at_end_mark();
                        if !part && p.peek()?.is_none_or(|t| t.kind == Kind::Newline) {
                            return Ok(v);
                        }
                        return p.fail();
                    }
                    Some(t) if t.kind == Kind::Ctrl => {
                        let name = t.name().to_string();
                        if matches!(name.as_str(), "let" | "newif" | "end" | "caption" | "noindent") {
                            return p.fail();
                        }
                        if crate::macros::is_definition(&name) {
                            continue;
                        }
                        let layout = crate::symbols::SIZE_COMMANDS.contains(&name.as_str())
                            || matches!(name.as_str(), "hskip" | "vskip" | "hfill");
                        if layout && !p.raw_tex {
                            continue;
                        }
                        if name == "begin" || p.is_inline_command(&name) || RAW_BLOCK_COMMANDS.contains(&name.as_str())
                        {
                            return p.fail();
                        }
                        if section_level(&name).is_some()
                            || p.is_block_command(&name)
                            || RAW_EITHER.contains(&name.as_str())
                        {
                            if p.block_command(&name, &mut v)? != Some(true) {
                                return p.fail();
                            }
                            done = true;
                        }
                    }
                    _ => return p.fail(),
                }
            }
        })?;
        match r {
            Some(mut v) => {
                out.append(&mut v);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// A command that makes up a block of its own when raw TeX is kept.
    pub fn raw_block_command(&mut self, name: &str) -> R<bool> {
        if name == "ExplSyntaxOn" {
            let t = self.next()?.unwrap();
            self.raw_command(&t)?;
            return Ok(true);
        }
        if matches!(
            name,
            "hypertarget" | "iftoggle" | "DeclareTitlecaseExclusions" | "newtoggle" | "toggletrue" | "togglefalse"
        ) {
            return self.inline(&mut Vec::new());
        }
        if self.is_inline_command(name) && !crate::symbols::SIZE_COMMANDS.contains(&name) {
            return Ok(false);
        }
        Ok(self.block_command(name, &mut Vec::new())?.unwrap_or(false))
    }

    /// The source text of a definition, which has no effect.
    pub fn definition_text(&mut self) -> R<String> {
        let old = std::mem::replace(&mut self.macros_on, true);
        let r = self.attempt(|p| p.group(|p| p.capture(|p| p.macro_definition())));
        self.macros_on = old;
        match r? {
            Some((_, toks)) => Ok(untokenize(&toks)),
            None => {
                let t = self.next()?.unwrap();
                self.raw_command(&t)
            }
        }
    }

    /// The tokens of an environment whose contents are not looked at, such as
    /// math or `verbatim`.
    fn opaque_environment(&mut self) -> R<Vec<Tok>> {
        let Some((name, len)) = self.raw_env_name(1).filter(|(n, _)| crate::raw::is_opaque(n)) else {
            return self.fail();
        };
        let old = std::mem::replace(&mut self.expand, false);
        let mut out = Vec::new();
        for _ in 0..len {
            out.extend(self.next()?);
        }
        loop {
            let end = self.raw_top().is_some_and(|t| t.is_ctrl("end"));
            if let Some((_, len)) = self.raw_env_name(1).filter(|(n, _)| end && *n == name) {
                for _ in 0..len {
                    out.extend(self.next()?);
                }
                self.expand = old;
                return Ok(out);
            }
            let Some(t) = self.next()? else {
                self.expand = old;
                return self.fail();
            };
            out.push(t);
        }
    }

    /// The source text of an environment, whose beginning has been consumed.
    /// Definitions in it are carried out and stay in the text.
    fn raw_environment(&mut self, name: &str) -> R<String> {
        let mut s = format!("\\begin{{{name}}}");
        let mut any = false;
        while let Some(o) = self.attempt(|p| {
            p.skip_ws_in_paragraph()?;
            if !p.peek_sym('[')? {
                return p.fail();
            }
            p.bracketed()?.map_or_else(|| p.fail(), Ok)
        })? {
            s.push('[');
            s.push_str(&untokenize(&o));
            s.push(']');
            any = true;
        }
        if any {
            self.skip_ws_in_paragraph()?;
        }
        let mut depth = 0;
        let mut scopes = Vec::new();
        loop {
            let Some(t) = self.peek()? else { return self.fail() };
            if t.is_sym('{') {
                scopes.push(self.scope_len());
            } else if t.is_sym('}') {
                if let Some(n) = scopes.pop() {
                    self.end_scope(n);
                }
            } else if t.kind == Kind::Ctrl {
                let t = t.clone();
                let end = t.name() == "end";
                if end || t.name() == "begin" {
                    if let Some(len) = self.raw_env_name(1).filter(|(n, _)| n == name).map(|(_, l)| l) {
                        for _ in 0..len {
                            crate::token::push_token(&mut s, &self.next()?.unwrap());
                        }
                        if end && depth == 0 {
                            return Ok(s);
                        }
                        depth += if end { -1 } else { 1 };
                        continue;
                    }
                    if !end {
                        if let Some(toks) = self.attempt(|p| p.opaque_environment())? {
                            toks.iter().for_each(|t| crate::token::push_token(&mut s, t));
                            continue;
                        }
                    }
                } else if matches!(t.name(), "verb" | "lstinline") {
                    if let Some((true, toks)) = self.attempt(|p| p.capture(|p| p.inline(&mut Vec::new())))? {
                        toks.iter().for_each(|t| crate::token::push_token(&mut s, t));
                        continue;
                    }
                } else if self.macros_on && crate::macros::is_definition(t.name()) {
                    if let Some((_, toks)) = self.attempt(|p| p.capture(|p| p.macro_definition()))? {
                        toks.iter().for_each(|t| crate::token::push_token(&mut s, t));
                        continue;
                    }
                }
            }
            let t = self.next()?.unwrap();
            crate::token::push_token(&mut s, &t);
        }
    }

    // ------------------------------------------------------------ sections

    fn section(&mut self, level: i64, unnumbered: bool, name: &str, out: &mut Blocks) -> R<()> {
        let star = if name == "minisec" || name.starts_with("frame") { false } else { self.eat_sym('*')? };
        self.skip_overlay()?;
        self.skip_opts()?;
        self.skip_ws()?;
        if !self.peek_sym('{')? {
            return self.fail_here();
        }
        let content = self.inline_arg()?;
        let label = self.attempt(|p| {
            p.skip_all_ws()?;
            if !p.peek()?.is_some_and(|t| t.is_ctrl("label")) {
                return p.fail();
            }
            p.next()?;
            p.braced_text()
        })?;
        if level == 0 {
            self.st.has_chapters = true;
        }
        let mut classes = Vec::new();
        if star || unnumbered {
            classes.push("unnumbered".to_string());
        } else if name == "part" {
            self.st.header_nums.fill(0);
        } else {
            // Without chapters, sections come first in the dotted number.
            let slot = if self.st.has_chapters { level } else { level - 1 }.max(0) as usize;
            if slot < self.st.header_nums.len() {
                self.st.header_nums[slot] += 1;
                self.st.header_nums[slot + 1..].fill(0);
            }
            if level == 0 {
                self.st.figure_num = 0;
                self.st.table_num = 0;
            }
        }
        if name == "minisec" {
            classes.push("unlisted".into());
        }
        if let (Some(l), true) = (&label, classes.is_empty()) {
            let text = if name == "part" {
                String::new()
            } else {
                let slot = if self.st.has_chapters { level } else { level - 1 }.max(0) as usize;
                let nums = &self.st.header_nums[..=slot.min(self.st.header_nums.len() - 1)];
                nums.iter().map(i64::to_string).collect::<Vec<_>>().join(".")
            };
            self.set_label(l, vec![str(text)]);
        }
        out.push(Block::Header(level, Attr(label.unwrap_or_default(), classes, vec![]), content));
        Ok(())
    }

    // ------------------------------------------------------------ environments

    /// Parses blocks up to `\end{name}`, which is consumed.
    pub fn environment_blocks(&mut self, name: &str) -> R<Blocks> {
        self.group(|p| {
            let saved = p.enter_group();
            let figure = p.st.in_figure;
            p.st.in_figure = figure && matches!(name, "figure" | "figure*" | "subfigure");
            let v = p.collect_blocks()?;
            p.st.in_figure = figure;
            p.cut_short = !v.is_empty() && p.st.in_list_item && p.peek()?.is_some_and(|t| t.is_ctrl("item"));
            p.leave_group(saved);
            p.end_environment(name)?;
            Ok(v)
        })
    }

    pub fn end_environment(&mut self, name: &str) -> R<()> {
        self.skip_all_ws()?;
        if self.peek()?.is_some_and(|t| t.is_ctrl("end")) {
            if let Some((n, len)) = self.raw_env_name(1) {
                if n == name {
                    for _ in 0..len {
                        self.next()?;
                    }
                    return Ok(());
                }
            }
        }
        self.missing_end = true;
        self.note_position()?;
        if self.st.in_list_item && self.peek()?.is_some_and(|t| t.is_ctrl("item")) {
            self.soft = Some(self.remaining());
        }
        self.fail()
    }

    /// `\begin{...}`; `None` leaves math environments to paragraphs.
    fn environment(&mut self, out: &mut Blocks) -> R<Option<bool>> {
        let Some((name, len)) = self.raw_env_name(1) else {
            self.next()?;
            return self.fail_here();
        };
        if crate::math::is_math_env(&name) {
            return Ok(None);
        }
        let key = self.peek()?.map(|t| (t.line, t.col)).unwrap_or_default();
        let key = (self.remaining(), key.0, key.1, self.st.in_list_item);
        if self.failed_environments.contains(&key) {
            return self.fail();
        }
        match self.any_environment(&name, len, out) {
            Err(Fail::Parse) => {
                self.failed_environments.insert(key);
                self.fail()
            }
            Err(e) => Err(e),
            Ok(()) => Ok(Some(true)),
        }
    }

    fn any_environment(&mut self, name: &str, len: usize, out: &mut Blocks) -> R<()> {
        self.cut_short = false;
        self.missing_end = false;
        self.soft = None;
        let start = self.remaining() - len;
        let endless = name.contains("tabular") && self.open_environments.contains(&self.remaining());
        let special = self.attempt(|p| {
            if endless {
                return p.fail();
            }
            let mut v = Vec::new();
            for _ in 0..len {
                p.next()?;
            }
            Ok(p.special_environment(name, &mut v)?.then_some(v))
        })?;
        match special {
            Some(Some(mut v)) => {
                out.append(&mut v);
                return Ok(());
            }
            // Not a known environment; its beginning has been consumed.
            Some(None) => {}
            None => {
                let missing_end = std::mem::take(&mut self.missing_end);
                let at = self.soft.take();
                let soft = at == Some(start);
                let math = at == Some(usize::MAX);
                if (missing_end || !soft && !math) && matches!(name, "figure" | "figure*")
                    || name == "minipage"
                    || !soft && (name == "document" || self.theorems.contains_key(name))
                    || !soft && HARD_ENVIRONMENTS.contains(&name)
                    || (self.cut_short && !matches!(name, "itemize" | "enumerate" | "description"))
                {
                    return self.fail();
                }
                for _ in 0..len {
                    self.next()?;
                }
            }
        }
        if self.raw_tex {
            let raw = self.group(|p| p.raw_environment(name))?;
            let raw = crate::raw::repeat_comments(&raw, false).into_owned();
            out.push(Block::RawBlock("latex".into(), raw));
            return Ok(());
        }
        let generic = self.attempt(|p| {
            while p
                .attempt(|p| {
                    p.skip_ws_in_paragraph()?;
                    p.bracketed()?.map_or_else(|| p.fail(), Ok)
                })?
                .is_some()
            {}
            p.environment_blocks(name)
        })?;
        match generic {
            Some(v) => out.push(Block::Div(Attr(String::new(), vec![name.to_string()], vec![]), v)),
            None => {
                let n = self.skip_environment(name)?;
                self.env.info(format!("Skipped '{name}' environment ({n} tokens)"));
            }
        }
        Ok(())
    }

    /// Goes past the first `\end{name}`, even one that belongs to an
    /// environment inside.
    fn skip_environment(&mut self, name: &str) -> R<usize> {
        let mut n = 0;
        loop {
            if self.peek()?.is_some_and(|t| t.is_ctrl("end")) {
                if let Some((_, len)) = self.raw_env_name(1).filter(|(e, _)| e == name) {
                    for _ in 0..len {
                        self.next()?;
                    }
                    return Ok(n);
                }
            }
            if self.next()?.is_none() {
                return self.fail();
            }
            n += 1;
        }
    }

    /// Environments with a meaning of their own, after `\begin{name}`.
    fn special_environment(&mut self, name: &str, out: &mut Blocks) -> R<bool> {
        match name {
            "document" => {
                let mut v = self.collect_blocks()?;
                if !self.ended {
                    self.end_environment("document")?;
                }
                self.ended = true;
                out.append(&mut v);
            }
            "letter" | "sloppypar" | "CSLReferences" => {
                if name == "CSLReferences" {
                    self.tok_arg()?;
                    self.tok_arg()?;
                }
                let mut v = self.environment_blocks(name)?;
                out.append(&mut v);
            }
            "center" => {
                let v = self.environment_blocks(name)?;
                out.push(Block::Div(attr("", &["center"], &[]), v));
            }
            "obeylines" => {
                let start = self.remaining();
                self.skip_ws()?;
                if self.at_blank_line() {
                    self.soft = Some(start);
                    return self.fail();
                }
                if self.peek()?.is_some_and(|t| t.kind == Kind::Newline) {
                    self.next()?;
                }
                let mut v = self.collect_inlines()?;
                if !self.peek()?.is_some_and(|t| t.is_ctrl("end")) {
                    self.note_position()?;
                    self.cut_short = true;
                    return self.fail();
                }
                self.end_environment(name)?;
                trim_inlines(&mut v);
                crate::case::break_lines(&mut v);
                out.push(Block::Para(v));
            }
            "quote" | "quotation" | "verse" => {
                let v = self.environment_blocks(name)?;
                out.push(Block::BlockQuote(v));
            }
            "minipage" => {
                self.skip_opts()?;
                self.attempt(|p| {
                    p.skip_ws()?;
                    p.braced()
                })?;
                let v = self.environment_blocks(name)?;
                out.push(Block::Div(attr("", &["minipage"], &[]), v));
            }
            "abstract" => {
                let v = self.environment_blocks(name)?;
                self.add_meta("abstract", MetaValue::MetaBlocks(v));
            }
            "itemize" | "enumerate" | "description" => return self.list(name, out).map(|_| true),
            "figure" | "figure*" | "subfigure" => self.figure(name, out)?,
            "table" => self.table_float(name, out)?,
            "tabular" | "tabular*" | "tabularx" | "supertabular" | "supertabular*" | "longtable" => {
                self.tabular(name, out)?
            }
            "verbatim" | "Verbatim" | "BVerbatim" | "lstlisting" | "minted" | "comment" => {
                self.verbatim_environment(name, out)?
            }
            "code" if self.lhs => self.verbatim_environment(name, out)?,
            "tikzpicture" | "tikzcd" if !self.raw_tex => {
                let n = self.skip_environment(name)?;
                self.env.info(format!("Skipped '{name}' environment ({n} tokens)"));
            }
            "alltt" => {
                let v = self.environment_blocks(name)?;
                out.extend(P::alltt(v));
            }
            "proof" => self.proof(out)?,
            "otherlanguage" => {
                let l = self.braced_text()?;
                let v = self.environment_blocks(name)?;
                match crate::lang::babel_to_bcp47(&l) {
                    Some(tag) => out.push(Block::Div(attr("", &[], &[("lang", &tag)]), v)),
                    None => out.extend(v),
                }
            }
            _ if self.theorems.contains_key(name) => self.theorem(name, out)?,
            _ => match crate::lang::babel_to_bcp47(name) {
                Some(tag) => {
                    let v = self.environment_blocks(name)?;
                    out.push(Block::Div(attr("", &[], &[("lang", &tag)]), v));
                }
                None => return Ok(false),
            },
        }
        Ok(true)
    }

    // ------------------------------------------------------------ lists

    fn list(&mut self, name: &str, out: &mut Blocks) -> R<()> {
        let empty = self.peek()?.is_some_and(|t| t.is_ctrl("end"));
        let attrs = if name == "enumerate" { Some(self.enumerate_options()?) } else { None };
        if name == "itemize" {
            self.skip_opts()?;
        }
        let mut items: Vec<(Inlines, Blocks)> = Vec::new();
        self.group(|p| {
            let saved = p.enter_group();
            let old = p.st.in_list_item;
            if name == "description" {
                p.skip_all_ws()?;
            } else {
                // Anything before the first item is dropped.
                p.st.in_list_item = true;
                loop {
                    p.skip_all_ws()?;
                    match p.peek()? {
                        Some(t) if t.is_ctrl("item") => break,
                        Some(t) if t.is_ctrl("end") => {
                            if empty {
                                break;
                            }
                            return p.fail();
                        }
                        None => return p.fail(),
                        _ => {}
                    }
                    let mut skipped = Vec::new();
                    if !p.block(&mut skipped)? {
                        return p.fail();
                    }
                }
            }
            p.st.in_list_item = true;
            while p.peek()?.is_some_and(|t| t.is_ctrl("item")) {
                p.next()?;
                p.skip_overlay()?;
                let term = if name == "description" {
                    match p.inline_opt()? {
                        Some(t) => t,
                        None => return p.fail(),
                    }
                } else {
                    p.skip_opts()?;
                    Vec::new()
                };
                let body = p.collect_blocks()?;
                items.push((term, body));
                p.skip_all_ws()?;
            }
            p.st.in_list_item = old;
            p.leave_group(saved);
            if items.is_empty() && !empty {
                return p.fail();
            }
            p.end_environment(name)
        })?;
        out.push(match name {
            "description" => Block::DefinitionList(items.into_iter().map(|(t, b)| (t, vec![b])).collect()),
            "enumerate" => Block::OrderedList(attrs.unwrap(), items.into_iter().map(|i| i.1).collect()),
            _ => Block::BulletList(items.into_iter().map(|i| i.1).collect()),
        });
        Ok(())
    }

    /// `[(a)]` and `\setcounter{enumi}{n}` at the beginning of a list.
    fn enumerate_options(&mut self) -> R<ListAttributes> {
        self.skip_ws()?;
        let marker = self.bracketed()?.map(|t| untokenize(&t)).unwrap_or_default();
        self.skip_opts()?;
        let (style, delim) = list_marker(&marker);
        let start = self.attempt(|p| {
            p.skip_all_ws()?;
            if !p.peek()?.is_some_and(|t| t.is_ctrl("setcounter")) {
                return p.fail();
            }
            p.next()?;
            let counter = p.braced_text()?;
            if !counter.starts_with("enum") {
                return p.fail();
            }
            match p.braced_text()?.trim().parse::<i64>() {
                Ok(n) => Ok(n.saturating_add(1)),
                Err(_) => p.fail(),
            }
        })?;
        Ok(ListAttributes(start.unwrap_or(1), style, delim))
    }

    // ------------------------------------------------------------ quotations

    fn block_quote_command(&mut self, name: &str, out: &mut Blocks) -> R<()> {
        self.next()?;
        self.eat_sym('*')?;
        let lang = if name.starts_with("block") { None } else { crate::lang::babel_to_bcp47(&self.braced_text()?) };
        let cite = if name.ends_with("cquote") {
            let v = self.citation_of_quote()?;
            Some(v)
        } else {
            self.inline_opt()?
        };
        self.skip_opts()?;
        let mut v = Vec::new();
        self.block_arg(&mut v)?;
        self.attempt(|p| {
            p.skip_ws()?;
            if !p.peek_sym('[')? {
                return p.fail();
            }
            p.skip_opts()
        })?;
        if let Some(c) = cite {
            v.push(Block::Para(c));
        }
        if let Some(l) = lang {
            v = vec![Block::Div(attr("", &[], &[("lang", &l)]), v)];
        }
        out.push(Block::BlockQuote(v));
        Ok(())
    }

    // ------------------------------------------------------------ figures and captions

    pub fn caption(&mut self) -> R<()> {
        self.eat_sym('*')?;
        let short = self.inline_opt()?;
        let long = self.inline_arg()?;
        let label = self.attempt(|p| {
            p.skip_all_ws()?;
            if !p.peek()?.is_some_and(|t| t.is_ctrl("label")) {
                return p.fail();
            }
            p.next()?;
            p.braced_text()
        })?;
        if let Some(l) = label {
            self.set_last_label(Some(&l));
        } else if let Some(Inline::Span(a, _)) = long
            .iter()
            .rev()
            .find(|i| matches!(i, Inline::Span(a, c) if c.is_empty() && a.2.iter().any(|kv| kv.0 == "label")))
        {
            let id = a.0.clone();
            self.set_last_label(Some(&id));
        }
        self.st.caption = Some(std::rc::Rc::new((short, long)));
        Ok(())
    }

    pub fn set_last_label(&mut self, l: Option<&str>) {
        self.st.last_label = l.map(Into::into);
    }

    /// The caption set inside a float.
    pub fn last_caption(&mut self) -> Caption {
        match &self.st.caption {
            Some(c) => Caption(c.0.clone(), vec![Block::Plain(c.1.clone())]),
            None => Caption(None, Vec::new()),
        }
    }

    /// Forgets the caption and label of the float before. What a float sets
    /// stays for the one around it.
    fn enter_float(&mut self, figure: bool) -> bool {
        self.st.caption = None;
        self.st.last_label = None;
        std::mem::replace(&mut self.st.in_figure, figure)
    }

    fn figure(&mut self, name: &str, out: &mut Blocks) -> R<()> {
        let placement = self.bracketed()?.map(|t| untokenize(&t)).unwrap_or_default();
        if name == "subfigure" {
            self.attempt(|p| {
                p.skip_ws()?;
                p.braced()
            })?;
        }
        let outer = self.enter_float(true);
        let mut body = self.environment_blocks(name)?;
        let caption = self.last_caption();
        let label = self.st.last_label.clone();
        self.st.in_figure = outer;
        for b in &mut body {
            simplify_image(b);
        }
        let mut a = Attr::empty();
        if let Some(l) = label {
            self.st.figure_num += 1;
            let n = self.float_number(self.st.figure_num);
            self.set_label(&l, vec![str(n)]);
            a.0 = l.to_string();
        }
        if !placement.is_empty() && name != "subfigure" {
            a.2.push(("latex-placement".into(), placement));
        }
        out.push(Block::Figure(a, caption, body));
        Ok(())
    }

    /// The chapter in the numbers of floats and theorems. There is none before
    /// the first numbered heading.
    pub fn chapter_number(&self) -> Option<i64> {
        let numbered = self.st.has_chapters && self.st.header_nums.iter().any(|&n| n != 0);
        numbered.then(|| self.st.header_nums[0])
    }

    pub fn float_number(&self, n: i64) -> String {
        match self.chapter_number() {
            Some(chapter) => format!("{chapter}.{n}"),
            None => n.to_string(),
        }
    }

    fn table_float(&mut self, name: &str, out: &mut Blocks) -> R<()> {
        self.skip_opts()?;
        let outer = self.enter_float(false);
        let mut body = self.environment_blocks(name)?;
        let caption = self.last_caption();
        let label = self.st.last_label.clone();
        self.st.in_figure = outer;
        self.finish_tables(&mut body, caption, label.as_deref());
        out.append(&mut body);
        Ok(())
    }

    pub fn finish_tables(&mut self, body: &mut [Block], mut caption: Caption, label: Option<&str>) {
        if let (Some(l), Some(Block::Plain(v))) = (label, caption.1.first_mut()) {
            // The label moves from the caption to the table.
            crate::case::remove_label(v, l);
        }
        let tables = count_tables(body);
        if let Some(l) = label.filter(|_| tables > 0) {
            self.st.table_num += tables;
            let n = self.float_number(self.st.table_num);
            self.set_label(l, vec![str(n)]);
        }
        let has_caption = !caption.1.is_empty();
        for b in body {
            panoxide_core::walk::walk_block(&mut TableAttributes(label, has_caption.then_some(&caption)), b);
        }
    }
}

fn count_tables(blocks: &[Block]) -> i64 {
    blocks
        .iter()
        .map(|b| match b {
            Block::Table(_, _, _, head, bodies, foot) => {
                let rows = bodies.iter().flat_map(|b| b.2.iter().chain(&b.3));
                let cells = head.1.iter().chain(rows).chain(&foot.1).flat_map(|r| &r.1);
                1 + cells.map(|c| count_tables(&c.4)).sum::<i64>()
            }
            Block::Div(_, v) | Block::BlockQuote(v) | Block::Figure(_, _, v) => count_tables(v),
            Block::BulletList(v) | Block::OrderedList(_, v) => v.iter().map(|v| count_tables(v)).sum(),
            _ => 0,
        })
        .sum()
}

/// Removes the label of a table from its cells.
struct CellLabels<'a>(&'a str);

impl panoxide_core::walk::Visitor for CellLabels<'_> {
    fn block(&mut self, b: &mut Block) {
        if let Block::Plain(v) | Block::Para(v) = b {
            crate::case::remove_label(v, self.0);
        }
    }
}

struct TableAttributes<'a>(Option<&'a str>, Option<&'a Caption>);

impl panoxide_core::walk::Visitor for TableAttributes<'_> {
    fn block(&mut self, b: &mut Block) {
        if let Block::Table(a, c, _, head, bodies, foot) = b {
            if let Some(l) = self.0 {
                a.0 = l.to_string();
                let rows = bodies.iter_mut().flat_map(|b| b.2.iter_mut().chain(&mut b.3));
                for cell in head.1.iter_mut().chain(rows).chain(&mut foot.1).flat_map(|r| &mut r.1) {
                    cell.4.iter_mut().for_each(|b| panoxide_core::walk::walk_block(&mut CellLabels(l), b));
                }
            }
            if let Some(cap) = self.1 {
                *c = cap.clone();
            }
        }
    }
}

/// An image that makes up a paragraph of a figure needs no description of its own.
fn simplify_image(b: &mut Block) {
    match b {
        Block::Para(v) => {
            if let [Inline::Image(_, alt, _)] = v.as_mut_slice() {
                if matches!(alt.as_slice(), [Inline::Str(s)] if s == "image") {
                    alt.clear();
                    *b = Block::Plain(std::mem::take(v));
                }
            }
        }
        Block::Div(_, v) | Block::BlockQuote(v) => v.iter_mut().for_each(simplify_image),
        _ => {}
    }
}

/// Header level before shifting for parts and chapters, and whether the
/// command is always unnumbered.
pub(crate) fn section_level(name: &str) -> Option<(i64, bool)> {
    Some(match name {
        "part" => (-1, false),
        "chapter" => (0, false),
        "section" => (1, false),
        "subsection" => (2, false),
        "subsubsection" => (3, false),
        "paragraph" => (4, false),
        "subparagraph" => (5, false),
        "minisec" => (6, true),
        "frametitle" => (3, false),
        "framesubtitle" => (4, false),
        _ => return None,
    })
}

/// Style and delimiter of a sample marker such as `(a)` or `1.` at the start.
fn list_marker(s: &str) -> (ListNumberStyle, ListNumberDelim) {
    use ListNumberDelim::*;
    use ListNumberStyle::*;
    let none = (DefaultStyle, DefaultDelim);
    let (rest, open) = match s.strip_prefix('(') {
        Some(r) => (r, true),
        None => (s, false),
    };
    let n = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '@')).unwrap_or(rest.len());
    let (inner, tail) = rest.split_at(n);
    let delim = match (tail.chars().next(), open) {
        (Some(')'), true) => TwoParens,
        (Some(')'), false) => OneParen,
        (Some('.'), false) => Period,
        _ => return none,
    };
    let all = |set: &str| inner.len() > 1 && inner.chars().all(|c| set.contains(c));
    let style = match inner.as_bytes() {
        [] => return none,
        b"@" => Example,
        b"i" => LowerRoman,
        b"I" => UpperRoman,
        b if b.iter().all(u8::is_ascii_digit) => Decimal,
        [b'a'..=b'z'] => LowerAlpha,
        [b'A'..=b'Z'] => UpperAlpha,
        _ if all("ivxlcdm") => LowerRoman,
        _ if all("IVXLCDM") => UpperRoman,
        _ => return none,
    };
    (style, delim)
}
