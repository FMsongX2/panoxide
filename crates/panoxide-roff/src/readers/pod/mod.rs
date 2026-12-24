//! The Pod reader. Behaviour is specified by observing pandoc's output.

mod inlines;

use panoxide_core::ast::*;
use panoxide_core::builder::trim_inlines;
use panoxide_core::xml::expand_tabs;
use panoxide_core::{Env, Error, Input, ReaderOptions, Result};

pub fn read(input: &Input, opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let src: Vec<char> = expand_tabs(&input.text(), opts).chars().collect();
    let mut p = Parser { src: &src, pos: 0, depth: 0, retries: 0 };
    p.skip_code();
    let mut blocks = Vec::new();
    while p.pos < src.len() {
        if !p.block(&mut blocks)? {
            return p.unexpected();
        }
    }
    Ok(Pandoc::new(Meta::new(), blocks))
}

const MAX_DEPTH: usize = 200;
/// Lists parsed again because their kind was not clear from the start.
const MAX_RETRIES: usize = 1000;

struct Parser<'a> {
    src: &'a [char],
    pos: usize,
    depth: usize,
    retries: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum ListKind {
    Bullet,
    Ordered,
    Definition,
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_'
}

impl<'a> Parser<'a> {
    fn unexpected<T>(&self) -> Result<T> {
        let before = &self.src[..self.pos.min(self.src.len())];
        let line = 1 + before.iter().filter(|c| **c == '\n').count();
        let column = 1 + before.iter().rev().take_while(|c| **c != '\n').count();
        let what = self.src.get(self.pos).map_or("end of input".to_string(), |c| format!("{c:?}"));
        Err(Error::Parse(format!("Error at (line {line}, column {column}): unexpected {what}")))
    }

    // ---- lines ----

    /// The current line without its end, and the start of the next one.
    fn line(&self) -> (&'a [char], usize) {
        let rest = &self.src[self.pos.min(self.src.len())..];
        match rest.iter().position(|c| *c == '\n') {
            Some(n) => (&rest[..n], self.pos + n + 1),
            None => (rest, self.src.len()),
        }
    }

    fn at_blank_line(&self) -> bool {
        self.pos < self.src.len() && self.line().0.iter().all(|c| is_blank(*c))
    }

    fn skip_blank_lines(&mut self) {
        while self.at_blank_line() {
            self.pos = self.line().1;
        }
    }

    fn skip_line(&mut self) {
        self.pos = self.line().1;
    }

    /// Lines up to a blank one.
    fn chunk(&mut self) -> &'a [char] {
        let start = self.pos;
        while self.pos < self.src.len() && !self.at_blank_line() {
            self.pos = self.line().1;
        }
        &self.src[start..self.pos]
    }

    /// Skips everything outside of Pod, which goes on up to a command.
    fn skip_code(&mut self) {
        while self.pos < self.src.len() && self.command().is_none() {
            self.skip_line();
        }
    }

    /// The name of the command at the current position.
    fn command(&self) -> Option<String> {
        let line = self.line().0;
        let name = line.strip_prefix(&['='])?;
        if !name.first()?.is_alphabetic() {
            return None;
        }
        Some(name.iter().take_while(|c| c.is_alphanumeric()).collect())
    }

    /// Consumes a command, which ends at a blank.
    fn eat_command(&mut self, name: &str) -> Result<()> {
        self.pos += 1 + name.chars().count();
        match self.src.get(self.pos) {
            Some(c) if !c.is_whitespace() => self.unexpected(),
            _ => Ok(()),
        }
    }

    // ---- text ----

    /// The text after a command. Headings keep a space for blank lines before it.
    fn text(&mut self, heading: bool) -> Result<Vec<Inline>> {
        if self.src.get(self.pos) == Some(&'\n') {
            self.pos += 1;
        } else {
            while self.src.get(self.pos).is_some_and(|c| is_blank(*c)) {
                self.pos += 1;
            }
        }
        // Blank lines before the text belong to it.
        let mut start = self.pos;
        while self.src.get(self.pos).is_some_and(|c| c.is_whitespace()) {
            self.pos += 1;
        }
        if !heading {
            start = self.pos;
        }
        self.chunk();
        paragraph(&self.src[start..self.pos])
    }

    // ---- blocks ----

    /// Parses a block, or returns whether there was none.
    fn block(&mut self, out: &mut Vec<Block>) -> Result<bool> {
        self.skip_blank_lines();
        let Some(&c) = self.src.get(self.pos) else { return Ok(true) };
        if is_blank(c) {
            out.push(self.verbatim());
            return Ok(true);
        }
        let Some(command) = self.command() else {
            let chunk = self.chunk();
            let mut text = paragraph(chunk)?;
            trim_inlines(&mut text);
            out.push(Block::Para(text));
            return Ok(true);
        };
        match command.as_str() {
            "head1" | "head2" | "head3" | "head4" | "head5" | "head6" => {
                self.eat_command(&command)?;
                let level = i64::from(command.as_bytes()[4] - b'0');
                let text = self.text(true)?;
                out.push(Block::Header(level, Attr::empty(), text));
            }
            "pod" => {
                self.eat_command(&command)?;
                self.skip_line();
                self.chunk();
            }
            "encoding" => {
                self.eat_command(&command)?;
                self.skip_line();
            }
            "cut" => {
                self.eat_command(&command)?;
                self.skip_line();
                self.skip_code();
            }
            "over" => {
                self.eat_command(&command)?;
                self.skip_line();
                if self.pos < self.src.len() && !self.at_blank_line() {
                    return self.unexpected();
                }
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return Err(Error::not_implemented("Pod lists nested too deeply"));
                }
                let block = self.list()?;
                out.push(block);
                self.depth -= 1;
            }
            "begin" => {
                self.eat_command(&command)?;
                out.push(self.region()?);
            }
            "for" => {
                self.eat_command(&command)?;
                out.push(self.paragraph_region()?);
            }
            "item" | "back" | "end" => return Ok(false),
            _ => return self.unexpected(),
        }
        Ok(true)
    }

    fn verbatim(&mut self) -> Block {
        let mut text = String::new();
        loop {
            text.extend(without_final_newline(self.chunk()));
            text.push('\n');
            // Blank lines in between are kept if more such text follows.
            let end = self.pos;
            let mut blank = 0;
            while self.at_blank_line() {
                self.skip_line();
                blank += 1;
            }
            if !self.src.get(self.pos).is_some_and(|c| is_blank(*c)) {
                self.pos = end;
                return Block::CodeBlock(Attr::empty(), text);
            }
            text.extend(std::iter::repeat_n('\n', blank));
        }
    }

    // ---- lists ----

    fn list(&mut self) -> Result<Block> {
        self.skip_blank_lines();
        if self.command().as_deref() == Some("cut") {
            self.block(&mut Vec::new())?;
        }
        if self.command().as_deref() != Some("item") {
            let mut blocks = Vec::new();
            while self.pos < self.src.len() && self.block(&mut blocks)? {}
            self.end_list()?;
            return Ok(Block::BlockQuote(blocks));
        }
        let start = self.pos;
        let mut kind = ListKind::Definition;
        let mut terms: Vec<Vec<Inline>> = Vec::new();
        let mut items: Vec<Vec<Block>> = Vec::new();
        let mut unnamed = false;
        while self.command().as_deref() == Some("item") {
            self.eat_command("item")?;
            let (line, next) = self.line();
            let marker: String = line.iter().collect();
            let marker = marker.trim_matches(is_blank);
            let separate =
                self.src[next.min(self.src.len())..].iter().find(|c| !is_blank(**c)).is_none_or(|c| *c == '\n');
            let found = match marker {
                "" | "*" if separate => ListKind::Bullet,
                "1" | "1." if separate && items.is_empty() => ListKind::Ordered,
                m if separate && kind == ListKind::Ordered && is_number(m) => ListKind::Ordered,
                _ => ListKind::Definition,
            };
            if items.is_empty() {
                kind = found;
            }
            if kind != found && kind != ListKind::Definition {
                if unnamed {
                    // What looked like an item without text has some after all.
                    self.retries += 1;
                    if self.retries > MAX_RETRIES {
                        return Err(Error::not_implemented("Pod lists of unclear kind"));
                    }
                    self.pos = start;
                    terms.clear();
                    items.clear();
                    return self.definitions(terms, items);
                }
                kind = ListKind::Definition;
            }
            if kind == ListKind::Definition {
                terms.push(self.text(false)?);
            } else {
                unnamed |= marker.is_empty();
                terms.push(vec![Inline::Str(marker.into())]);
                self.pos = next;
            }
            let mut blocks = Vec::new();
            while self.pos < self.src.len() && self.block(&mut blocks)? {}
            items.push(blocks);
        }
        self.end_list()?;
        Ok(match kind {
            ListKind::Bullet => Block::BulletList(items),
            ListKind::Ordered => Block::OrderedList(
                ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim),
                items,
            ),
            ListKind::Definition => definition_list(terms, items),
        })
    }

    fn definitions(&mut self, mut terms: Vec<Vec<Inline>>, mut items: Vec<Vec<Block>>) -> Result<Block> {
        while self.command().as_deref() == Some("item") {
            self.eat_command("item")?;
            terms.push(self.text(false)?);
            let mut blocks = Vec::new();
            while self.pos < self.src.len() && self.block(&mut blocks)? {}
            items.push(blocks);
        }
        self.end_list()?;
        Ok(definition_list(terms, items))
    }

    fn end_list(&mut self) -> Result<()> {
        if self.command().as_deref() != Some("back") {
            return self.unexpected();
        }
        self.eat_command("back")?;
        self.end_of_line()
    }

    fn end_of_line(&mut self) -> Result<()> {
        if !self.at_blank_line() && self.pos < self.src.len() {
            return self.unexpected();
        }
        self.skip_line();
        Ok(())
    }

    // ---- other formats ----

    /// The name of a format, and whether it is that of a Pod region.
    fn format(&mut self) -> Result<(String, bool)> {
        while self.src.get(self.pos).is_some_and(|c| is_blank(*c)) {
            self.pos += 1;
        }
        let pod = self.src.get(self.pos) == Some(&':');
        self.pos += usize::from(pod);
        let name: String = self.src[self.pos..].iter().take_while(|c| is_name(**c)).collect();
        if name.is_empty() {
            return self.unexpected();
        }
        self.pos += name.chars().count();
        Ok((name, pod))
    }

    fn end_region(&mut self, name: &str, pod: bool) -> Result<()> {
        if self.command().as_deref() != Some("end") {
            return self.unexpected();
        }
        self.eat_command("end")?;
        let start = self.pos;
        if self.src.get(self.pos).is_some_and(|c| is_blank(*c)) {
            self.pos += 1;
        }
        let expected = pod.then_some(':').into_iter().chain(name.chars());
        for c in expected {
            if self.src.get(self.pos) != Some(&c) {
                return self.unexpected();
            }
            self.pos += 1;
        }
        if start == self.pos {
            return self.unexpected();
        }
        self.end_of_line()
    }

    fn region(&mut self) -> Result<Block> {
        let (name, pod) = self.format()?;
        self.skip_line();
        if self.pos < self.src.len() && !self.at_blank_line() {
            return self.unexpected();
        }
        if pod {
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return Err(Error::not_implemented("Pod regions nested too deeply"));
            }
            let mut blocks = Vec::new();
            while self.pos < self.src.len() && self.block(&mut blocks)? {}
            self.end_region(&name, true)?;
            self.depth -= 1;
            return Ok(Block::Div(Attr(String::new(), vec![name], vec![]), blocks));
        }
        self.skip_blank_lines();
        let start = self.pos;
        while self.pos < self.src.len() && self.src[self.pos] != '=' {
            self.skip_line();
        }
        let text = self.src[start..self.pos].iter().collect();
        self.end_region(&name, false)?;
        Ok(Block::RawBlock(name, text))
    }

    /// `=for`, whose region is the rest of the paragraph.
    fn paragraph_region(&mut self) -> Result<Block> {
        let (name, pod) = self.format()?;
        if pod {
            if !self.src.get(self.pos).is_some_and(|c| is_blank(*c)) {
                return self.unexpected();
            }
            let start = self.pos;
            let mut text = self.text(false)?;
            if self.src[start..].iter().find(|c| !is_blank(**c)) == Some(&'=') {
                self.pos = start;
                return self.unexpected();
            }
            trim_inlines(&mut text);
            return Ok(Block::Div(Attr(String::new(), vec![name], vec![]), vec![Block::Para(text)]));
        }
        let start = self.pos;
        self.skip_line();
        self.chunk();
        let mut text: String = without_final_newline(&self.src[start..self.pos]).iter().collect();
        text.push('\n');
        Ok(Block::RawBlock(name, text))
    }
}

fn definition_list(terms: Vec<Vec<Inline>>, items: Vec<Vec<Block>>) -> Block {
    let term = |t| vec![Inline::Span(Attr::empty(), t)];
    Block::DefinitionList(terms.into_iter().zip(items).map(|(t, b)| (term(t), vec![b])).collect())
}

fn is_number(s: &str) -> bool {
    let digits = s.strip_suffix('.').unwrap_or(s);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn paragraph(src: &[char]) -> Result<Vec<Inline>> {
    let end = src.iter().rposition(|c| !c.is_whitespace()).map_or(0, |n| n + 1);
    inlines::parse(&src[..end])
}

fn without_final_newline(s: &[char]) -> &[char] {
    s.strip_suffix(&['\n']).unwrap_or(s)
}
