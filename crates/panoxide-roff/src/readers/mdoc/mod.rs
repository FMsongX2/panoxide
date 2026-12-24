//! The mdoc reader. Behaviour is specified by observing pandoc's output.

mod inlines;

use crate::readers::lexer::{tokenize_mdoc, Mdoc};
use inlines::{add_line, is_callable, is_inline, join};
use panoxide_core::ast::*;
use panoxide_core::builder::{self, append_inlines, push_inline, trim_inlines};
use panoxide_core::util::stringify;
use panoxide_core::xml::expand_tabs;
use panoxide_core::{Env, Error, Input, ReaderOptions, Result};

pub fn read(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = crate::readers::with_final_newline(input, env);
    let tokens = tokenize_mdoc(&expand_tabs(&text, opts), &is_callable)?;
    let mut p = Parser {
        toks: &tokens,
        pos: 0,
        spacing: true,
        name: None,
        split_authors: false,
        not_trailing: 0,
        enclosing: false,
        see_also: false,
        depth: 0,
    };
    let meta = p.prologue()?;
    let mut blocks = Vec::new();
    while p.pos < p.toks.len() {
        p.top_level(&mut blocks)?;
    }
    Ok(Pandoc::new(meta, blocks))
}

const MAX_DEPTH: usize = 400;

/// Part of a line, and whether it sticks to what is next to it.
struct Item {
    inlines: Vec<Inline>,
    left: bool,
    right: bool,
    /// Whether it also sticks to what is on other lines.
    reach: bool,
    /// The end of a line rather than a part of one.
    line_break: bool,
}

impl Item {
    fn new(inlines: Vec<Inline>) -> Item {
        Item { inlines, left: false, right: false, reach: false, line_break: false }
    }

    fn glue(inlines: Vec<Inline>) -> Item {
        Item { left: true, right: true, ..Item::new(inlines) }
    }

    /// Produced by `.Ns`.
    fn is_no_space(&self) -> bool {
        self.inlines.is_empty() && self.left && self.right
    }
}

struct Parser<'a> {
    toks: &'a [Mdoc],
    pos: usize,
    /// Set by `.Sm`.
    spacing: bool,
    /// Argument of the first `.Nm` in the NAME section.
    name: Option<String>,
    /// Set by `.An -split`.
    split_authors: bool,
    /// Closing delimiters before this position do not end their line.
    not_trailing: usize,
    /// Whether a macro enclosing the rest of its line is open.
    enclosing: bool,
    /// In the SEE ALSO section references are paragraphs.
    see_also: bool,
    depth: usize,
}

/// Lines that have a paragraph of their own in a synopsis when repeated.
fn is_declaration(name: &str) -> bool {
    matches!(name, "In" | "Vt" | "Fd" | "Cd")
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Mdoc> {
        self.toks.get(self.pos)
    }

    /// The name of the macro at the current position.
    fn macro_name(&self) -> Option<&'a str> {
        match self.peek()? {
            Mdoc::Macro(m) => Some(m),
            _ => None,
        }
    }

    fn enter(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Error::not_implemented("mdoc macros nested too deeply"));
        }
        Ok(())
    }

    fn unexpected<T>(&self) -> Result<T> {
        let lines = self.toks[..self.pos.min(self.toks.len())].iter();
        let line = 1 + lines.filter(|t| matches!(t, Mdoc::Eol | Mdoc::Text(_) | Mdoc::Blank)).count();
        let what = match self.peek() {
            None => "end of input".to_string(),
            Some(t) => format!("{t:?}"),
        };
        Err(Error::Parse(format!("Error at line {line}: unexpected {what}")))
    }

    fn end_of_line(&mut self) -> Result<()> {
        if self.peek() != Some(&Mdoc::Eol) {
            return self.unexpected();
        }
        self.pos += 1;
        Ok(())
    }

    fn skip_arguments(&mut self) {
        while !matches!(self.peek(), None | Some(Mdoc::Eol)) {
            self.pos += 1;
        }
    }

    // ---- lines ----

    /// Whether the line starts with a macro belonging to a paragraph.
    fn at_inline(&self) -> bool {
        self.macro_name().is_some_and(|m| is_inline(m) && !(self.see_also && m == "Rs"))
    }

    /// The rest of a line and the lines with inline macros after it.
    fn inline_lines(&mut self, line: Vec<Item>) -> Result<Item> {
        let mut group = Vec::new();
        add_line(&mut group, line);
        while self.peek() == Some(&Mdoc::Eol) {
            self.pos += 1;
            if !self.at_inline() {
                break;
            }
            let mut line = Vec::new();
            self.rest(&mut line, true)?;
            add_line(&mut group, line);
        }
        Ok(Item::new(self.join(group)))
    }

    fn spacing_macros(&mut self) -> Result<bool> {
        let start = self.pos;
        while self.macro_name() == Some("Sm") {
            self.pos += 1;
            self.spacing = match self.peek() {
                Some(Mdoc::Lit(s)) if s == "on" || s == "off" => {
                    self.pos += 1;
                    s == "on"
                }
                _ => !self.spacing,
            };
            self.end_of_line()?;
        }
        Ok(self.pos > start)
    }

    /// Consecutive text lines (or only one of them) or consecutive lines with
    /// inline macros.
    fn lines(&mut self, one_text: bool) -> Result<Option<Item>> {
        let spacing_changed = self.spacing_macros()?;
        let mut out = Vec::new();
        if matches!(self.peek(), Some(Mdoc::Text(_))) {
            while let Some(Mdoc::Text(s)) = self.peek() {
                self.pos += 1;
                push_inline(&mut out, Inline::Space);
                append_inlines(&mut out, if one_text { vec![Inline::Str(s.clone())] } else { builder::text(s) });
                if one_text {
                    break;
                }
            }
            out.remove(0);
        } else if self.at_inline() {
            let mut line = Vec::new();
            self.rest(&mut line, true)?;
            out = self.inline_lines(line)?.inlines;
        } else {
            return Ok(spacing_changed.then(|| Item::new(vec![])));
        }
        self.spacing_macros()?;
        Ok(Some(Item::new(out)))
    }

    fn paragraph(&mut self) -> Result<Option<Block>> {
        let mut parts = Vec::new();
        while let Some(i) = self.lines(false)? {
            parts.push(i);
        }
        if parts.is_empty() {
            return Ok(None);
        }
        let mut text = self.join(parts);
        trim_inlines(&mut text);
        // This macro can only end a paragraph.
        if self.macro_name() == Some("Lp") {
            self.pos += 1;
            self.end_of_line()?;
        }
        Ok(Some(Block::Para(text)))
    }

    /// The arguments of a macro taking a line of text.
    fn line(&mut self) -> Result<Vec<Inline>> {
        let mut items = Vec::new();
        self.open_delimiters(&mut items);
        items.push(Item::new(self.enclosed()?));
        self.rest(&mut items, true)?;
        self.end_of_line()?;
        Ok(self.join(items))
    }

    // ---- structure ----

    /// `.Dd`, `.Dt` and `.Os` at the start of the document.
    fn prologue(&mut self) -> Result<Meta> {
        let mut meta = Meta::new();
        if self.macro_name() != Some("Dd") {
            return Ok(meta);
        }
        let mut fields: Vec<Vec<Inline>> = Vec::new();
        for (name, min, max) in [("Dd", 0, usize::MAX), ("Dt", 2, 3), ("Os", 0, 0)] {
            if self.macro_name() != Some(name) {
                return self.unexpected();
            }
            self.pos += 1;
            let start = self.pos;
            while let Some(Mdoc::Lit(s)) = self.peek().filter(|_| self.pos - start < max) {
                fields.push(vec![Inline::Str(s.clone())]);
                self.pos += 1;
            }
            if self.pos - start < min {
                return self.unexpected();
            }
            self.end_of_line()?;
            match name {
                "Dd" => {
                    let date = join(fields.drain(..).map(Item::new).collect(), true);
                    meta.insert("date".into(), MetaValue::MetaInlines(date));
                }
                "Dt" => {
                    if fields.len() > 2 {
                        let arch = fields.pop().unwrap_or_default();
                        meta.insert("architecture".into(), MetaValue::MetaInlines(arch));
                    }
                    meta.insert("section".into(), MetaValue::MetaInlines(fields.pop().unwrap_or_default()));
                    meta.insert("title".into(), MetaValue::MetaInlines(fields.pop().unwrap_or_default()));
                }
                _ => {}
            }
        }
        Ok(meta)
    }

    fn top_level(&mut self, out: &mut Vec<Block>) -> Result<()> {
        if let Some(name @ ("Sh" | "Ss")) = self.macro_name() {
            self.pos += 1;
            let title = self.line()?;
            let section = (name == "Sh").then(|| stringify(&title));
            if let Some(s) = &section {
                self.see_also = s == "SEE ALSO";
            }
            out.push(Block::Header(if name == "Sh" { 1 } else { 2 }, Attr::empty(), title));
            match section.as_deref() {
                Some("NAME") => self.name_section(out)?,
                Some("SYNOPSIS") => self.synopsis(out)?,
                _ => {}
            }
            return Ok(());
        }
        if self.see_also && self.macro_name() == Some("Rs") {
            let mut items = Vec::new();
            self.inline_macro(&mut items)?;
            self.end_of_line()?;
            out.push(Block::Para(self.join(items)));
            return Ok(());
        }
        if self.block(out)? {
            return Ok(());
        }
        // Anything unknown is skipped.
        self.skip_arguments();
        self.pos += 1;
        Ok(())
    }

    fn name_section(&mut self, out: &mut Vec<Block>) -> Result<()> {
        while self.pos < self.toks.len() && self.macro_name() != Some("Sh") {
            if !matches!(self.macro_name(), Some("Nm" | "Nd")) {
                self.top_level(out)?;
                continue;
            }
            let mut text = Vec::new();
            while self.macro_name() == Some("Nm") {
                self.pos += 1;
                let mut any = false;
                while let Some(Mdoc::Lit(s)) = self.peek() {
                    any = true;
                    self.pos += 1;
                    self.name.get_or_insert_with(|| s.clone());
                    text.push(Inline::Code(Attr::empty(), s.clone()));
                    let comma = matches!(self.peek(), Some(Mdoc::Close(c)) if c == ",");
                    self.pos += usize::from(comma);
                    text.push(Inline::Str(if comma { "," } else { "" }.into()));
                    text.push(Inline::Space);
                }
                if !any {
                    return self.unexpected();
                }
                self.end_of_line()?;
            }
            if self.macro_name() != Some("Nd") {
                return self.unexpected();
            }
            self.pos += 1;
            if text.is_empty() {
                text.push(Inline::Space);
            }
            text.extend([Inline::Str("—".into()), Inline::Space]);
            let mut words = Vec::new();
            while let Some(Mdoc::Lit(s)) = self.peek() {
                self.pos += 1;
                words.push(Item::new(vec![Inline::Str(s.clone())]));
            }
            text.extend(self.join(words));
            self.end_of_line()?;
            out.push(Block::Para(text));
        }
        Ok(())
    }

    fn synopsis(&mut self, out: &mut Vec<Block>) -> Result<()> {
        while self.pos < self.toks.len() && self.macro_name() != Some("Sh") {
            let start = self.pos;
            self.synopsis_blocks(out)?;
            if self.pos == start {
                self.top_level(out)?;
            } else if self.pos < self.toks.len() && self.macro_name() != Some("Sh") {
                // Subsections and unknown macros can only come first.
                return self.unexpected();
            }
        }
        Ok(())
    }

    fn synopsis_blocks(&mut self, out: &mut Vec<Block>) -> Result<()> {
        while self.pos < self.toks.len() {
            let mut lines: Vec<Vec<Inline>> = Vec::new();
            match self.macro_name() {
                Some("Lp") => return self.unexpected(),
                Some("Nm") => {
                    while self.macro_name() == Some("Nm") {
                        lines.push(self.synopsis_line()?);
                    }
                }
                Some("Ft") => {
                    let mut items = Vec::new();
                    self.rest(&mut items, true)?;
                    let ty = self.join(items);
                    self.end_of_line()?;
                    if matches!(self.macro_name(), Some("Fn" | "Fo")) {
                        let mut items = Vec::new();
                        self.rest(&mut items, true)?;
                        self.end_of_line()?;
                        let mut function = self.join(items);
                        push_inline(&mut function, Inline::Str(";".into()));
                        lines.extend([ty, function]);
                    } else {
                        let mut parts = vec![Item::new(ty)];
                        self.synopsis_rest(&mut parts)?;
                        lines.push(self.join(parts));
                    }
                }
                Some(name) if is_declaration(name) => {
                    while self.macro_name() == Some(name) {
                        let mut items = Vec::new();
                        self.rest(&mut items, true)?;
                        self.end_of_line()?;
                        lines.push(self.join(items));
                    }
                }
                _ => {
                    if !self.block(out)? {
                        return Ok(());
                    }
                    continue;
                }
            }
            out.push(Block::LineBlock(lines));
        }
        Ok(())
    }

    /// A line and what follows it up to the next one of its kind.
    fn synopsis_line(&mut self) -> Result<Vec<Inline>> {
        let mut items = Vec::new();
        self.rest(&mut items, true)?;
        let mut group = Vec::new();
        add_line(&mut group, items);
        self.end_of_line()?;
        self.synopsis_rest(&mut group)?;
        Ok(self.join(group))
    }

    fn synopsis_rest(&mut self, group: &mut Vec<Item>) -> Result<()> {
        loop {
            self.spacing_macros()?;
            match self.peek() {
                Some(Mdoc::Text(s)) => {
                    self.pos += 1;
                    let line_break = Item { line_break: true, ..Item::new(vec![]) };
                    group.extend([line_break, Item::new(builder::text(s))]);
                }
                Some(Mdoc::Macro(m))
                    if is_inline(m) && !is_declaration(m) && !matches!(m.as_str(), "Nm" | "Ft" | "Fn" | "Fo") =>
                {
                    let mut items = Vec::new();
                    self.rest(&mut items, true)?;
                    add_line(group, items);
                    if self.peek() == Some(&Mdoc::Eol) {
                        self.pos += 1;
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    // ---- blocks ----

    /// Blocks up to a macro that is not one, inside displays and lists.
    fn blocks(&mut self) -> Result<Vec<Block>> {
        let mut out = Vec::new();
        while self.macro_name() != Some("sp") && self.block(&mut out)? {}
        Ok(out)
    }

    /// Parses one block, or returns whether there was none.
    fn block(&mut self, out: &mut Vec<Block>) -> Result<bool> {
        match self.peek() {
            None => return Ok(false),
            Some(Mdoc::Blank) => {
                self.pos += 1;
                return Ok(true);
            }
            _ => {}
        }
        let Some(name) = self.macro_name() else { return self.paragraph_block(out) };
        self.enter()?;
        match name {
            "Pp" => {
                self.pos += 1;
                self.end_of_line()?;
            }
            "D1" => {
                self.pos += 1;
                let text = self.line()?;
                let body = if text.is_empty() { vec![] } else { vec![Block::Plain(text)] };
                out.push(Block::Div(inlines::class("display"), body));
            }
            "Dl" => {
                self.pos += 1;
                let text = self.line()?;
                out.push(Block::CodeBlock(Attr::empty(), stringify(&text)));
            }
            "Bd" => out.push(self.display()?),
            "Bl" => out.push(self.list()?),
            _ => {
                self.depth -= 1;
                return self.paragraph_block(out);
            }
        }
        self.depth -= 1;
        Ok(true)
    }

    fn paragraph_block(&mut self, out: &mut Vec<Block>) -> Result<bool> {
        let paragraph = self.paragraph()?;
        let found = paragraph.is_some();
        out.extend(paragraph);
        Ok(found)
    }

    fn options(&mut self) -> Result<()> {
        loop {
            match self.peek() {
                Some(Mdoc::Lit(s)) if s == "-compact" => self.pos += 1,
                Some(Mdoc::Lit(s)) if s == "-width" || s == "-offset" => {
                    self.pos += 1;
                    if self.peek() == Some(&Mdoc::Eol) {
                        return self.unexpected();
                    }
                    self.pos += 1;
                }
                _ => return self.end_of_line(),
            }
        }
    }

    fn close(&mut self, name: &str) -> Result<()> {
        if self.macro_name() != Some(name) {
            return self.unexpected();
        }
        self.pos += 1;
        self.end_of_line()
    }

    fn display(&mut self) -> Result<Block> {
        self.pos += 1;
        let Some(Mdoc::Lit(kind)) = self.peek() else { return self.unexpected() };
        if !matches!(kind.as_str(), "-literal" | "-unfilled" | "-ragged" | "-filled" | "-centered") {
            return self.unexpected();
        }
        self.pos += 1;
        self.options()?;
        if !matches!(kind.as_str(), "-literal" | "-unfilled") {
            let body = self.blocks()?;
            self.close("Ed")?;
            return Ok(Block::Div(inlines::class("display"), body));
        }
        let mut lines: Vec<Vec<Inline>> = Vec::new();
        loop {
            match self.peek() {
                Some(Mdoc::Blank) => {
                    self.pos += 1;
                    lines.push(vec![]);
                }
                Some(Mdoc::Macro(m)) if m == "Pp" => {
                    self.pos += 1;
                    self.end_of_line()?;
                    lines.push(vec![]);
                }
                _ => match self.lines(true)? {
                    Some(i) => lines.push(i.inlines),
                    None => break,
                },
            }
        }
        self.close("Ed")?;
        if kind == "-unfilled" {
            return Ok(Block::LineBlock(lines));
        }
        let mut text = String::new();
        for l in lines {
            text.push_str(&stringify(&l));
            text.push('\n');
        }
        Ok(Block::CodeBlock(Attr::empty(), text))
    }

    fn list(&mut self) -> Result<Block> {
        self.pos += 1;
        let Some(Mdoc::Lit(kind)) = self.peek() else { return self.unexpected() };
        let kind = kind.as_str();
        match kind {
            "-column" => {
                self.skip_arguments();
                self.pos += 1;
                self.column_list()
            }
            "-bullet" | "-dash" | "-hyphen" | "-item" | "-enum" => {
                self.pos += 1;
                self.options()?;
                let mut items = Vec::new();
                while self.macro_name() == Some("It") {
                    self.pos += 1;
                    self.end_of_line()?;
                    items.push(self.blocks()?);
                }
                self.close("El")?;
                Ok(match kind {
                    "-enum" => Block::OrderedList(
                        ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim),
                        items,
                    ),
                    _ => Block::BulletList(items),
                })
            }
            "-tag" | "-hang" | "-ohang" | "-inset" | "-diag" => {
                self.pos += 1;
                self.options()?;
                let mut items = Vec::new();
                while self.macro_name() == Some("It") {
                    self.pos += 1;
                    if self.peek() == Some(&Mdoc::Eol) {
                        return self.unexpected();
                    }
                    let term = if kind == "-diag" { self.uninterpreted()? } else { self.term()? };
                    items.push((term, vec![self.blocks()?]));
                }
                self.close("El")?;
                Ok(Block::DefinitionList(items))
            }
            _ => self.unexpected(),
        }
    }

    /// Arguments among which macro names mean nothing.
    fn uninterpreted(&mut self) -> Result<Vec<Inline>> {
        let mut items = Vec::new();
        while let Some(Mdoc::Lit(s) | Mdoc::Macro(s)) = self.peek() {
            self.pos += 1;
            items.push(Item::new(vec![Inline::Str(s.clone())]));
        }
        self.end_of_line()?;
        Ok(self.join(items))
    }

    /// The arguments of `.It`, which `.Xo` can extend over several lines.
    fn term(&mut self) -> Result<Vec<Inline>> {
        let mut items = Vec::new();
        self.rest(&mut items, false)?;
        let extended = self.macro_name() == Some("Xo");
        if extended {
            self.pos += 1;
            let mut more = Vec::new();
            self.until("Xc", &mut more)?;
            items.retain(|i| !i.is_no_space());
            items.push(Item::new(more));
        }
        self.end_of_line()?;
        let mut out = self.join(items);
        if !extended {
            trim_inlines(&mut out);
        }
        Ok(out)
    }

    fn column_list(&mut self) -> Result<Block> {
        let mut rows: Vec<Vec<Vec<Inline>>> = Vec::new();
        loop {
            // One of these may come before a row.
            if let [Mdoc::Macro(m), Mdoc::Eol, Mdoc::Macro(next), ..] = &self.toks[self.pos..] {
                if m == "Pp" && next == "It" {
                    self.pos += 2;
                }
            }
            if self.macro_name() != Some("It") {
                break;
            }
            self.pos += 1;
            if self.peek() == Some(&Mdoc::Eol) {
                return self.unexpected();
            }
            let mut cells = Vec::new();
            loop {
                cells.push(self.column_cell()?);
                if self.macro_name() != Some("Ta") {
                    break;
                }
                self.pos += 1;
            }
            rows.push(cells);
        }
        self.close("El")?;
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        let rows = rows
            .into_iter()
            .map(|cells| {
                let mut cells: Vec<Cell> = cells
                    .into_iter()
                    .map(|i| builder::simple_cell(if i.is_empty() { vec![] } else { vec![Block::Plain(i)] }))
                    .collect();
                cells.resize_with(width, || builder::simple_cell(vec![]));
                Row(Attr::empty(), cells)
            })
            .collect();
        Ok(builder::table(
            Attr::empty(),
            Caption::default(),
            vec![ColSpec(Alignment::AlignDefault, ColWidth::ColWidthDefault); width],
            TableHead(Attr::empty(), vec![]),
            vec![TableBody(Attr::empty(), 0, vec![], rows)],
            TableFoot(Attr::empty(), vec![]),
        ))
    }

    fn column_cell(&mut self) -> Result<Vec<Inline>> {
        let mut items = Vec::new();
        self.rest(&mut items, true)?;
        let mut parts = vec![self.inline_lines(items)?];
        while let Some(i) = self.lines(false)? {
            parts.push(i);
        }
        let mut out = self.join(parts);
        trim_inlines(&mut out);
        Ok(out)
    }
}
