//! Inline elements.

use crate::parser::{Quote, P, R};
use crate::symbols;
use crate::token::{push_token, untokenize, Kind, Tok};
use panoxide_core::ast::*;
use panoxide_core::builder::{append_inlines, push_inline, trim_inlines};

pub(crate) type Inlines = Vec<Inline>;

pub(crate) fn str(s: impl Into<String>) -> Inline {
    Inline::Str(s.into())
}

pub(crate) fn span(classes: &[&str], kvs: &[(&str, &str)], content: Inlines) -> Inline {
    Inline::Span(attr("", classes, kvs), content)
}

pub(crate) fn attr(id: &str, classes: &[&str], kvs: &[(&str, &str)]) -> Attr {
    Attr(
        id.to_string(),
        classes.iter().map(|s| s.to_string()).collect(),
        kvs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    )
}

/// Moves surrounding spaces out of a formatted span.
pub(crate) fn push_extracting(out: &mut Inlines, mut content: Inlines, wrap: impl FnOnce(Inlines) -> Inline) {
    let is_sp = |i: &Inline| matches!(i, Inline::Space | Inline::SoftBreak);
    let lead = content.first().filter(|i| is_sp(i)).cloned();
    let trail = if content.len() > 1 { content.last().filter(|i| is_sp(i)).cloned() } else { None };
    trim_inlines(&mut content);
    // Of an argument without text the blanks stay behind the empty element.
    let trail = if content.is_empty() { lead.clone() } else { trail };
    if let Some(l) = lead {
        push_inline(out, l);
    }
    push_inline(out, wrap(content));
    if let Some(t) = trail {
        push_inline(out, t);
    }
}

impl P<'_> {
    /// Parses inlines until something that is not inline.
    pub fn inlines(&mut self, out: &mut Inlines) -> R<()> {
        while self.inline(out)? {}
        Ok(())
    }

    /// Inlines of a paragraph-level sequence in a fresh list.
    pub fn collect_inlines(&mut self) -> R<Inlines> {
        let mut v = Vec::new();
        self.inlines(&mut v)?;
        Ok(v)
    }

    /// Parses one inline element. Returns `false` without consuming anything
    /// if the input does not continue with one.
    pub fn inline(&mut self, out: &mut Inlines) -> R<bool> {
        let Some(t) = self.peek()? else { return Ok(false) };
        match t.kind {
            Kind::Spaces => {
                self.next()?;
                push_inline(out, Inline::Space);
            }
            Kind::Newline => {
                if self.at_blank_line() {
                    return Ok(false);
                }
                self.next()?;
                self.skip_spaces()?;
                // Conditionals and empty macros can leave a blank line behind.
                if self.peek()?.is_some_and(|t| t.kind == Kind::Newline) {
                    self.push_back(Tok::new(Kind::Newline, "\n"));
                    return Ok(false);
                }
                push_inline(out, Inline::SoftBreak);
            }
            Kind::Comment => {
                self.next()?;
            }
            Kind::Word | Kind::Literal => {
                let t = self.next()?.unwrap();
                push_inline(out, str(t.text()));
            }
            Kind::Arg { .. } | Kind::End => return Ok(false),
            Kind::Symbol => return self.symbol(out),
            Kind::Ctrl => return self.command(out),
        }
        Ok(true)
    }

    fn symbol(&mut self, out: &mut Inlines) -> R<bool> {
        let t = self.peek()?.unwrap().clone();
        let c = t.first_char();
        let plain = self.st.in_tt || !self.smart;
        let text: String = match c {
            '}' => return Ok(false),
            ']' if self.st.in_bracket => return Ok(false),
            '$' => {
                let r = self.dollar_math(out);
                if r.is_err() {
                    self.broken |= self.groups == 0;
                    self.soft = Some(usize::MAX);
                }
                r?;
                return Ok(true);
            }
            '{' => return self.group_inline(out),
            '~' => "\u{a0}".into(),
            '-' if !plain => {
                self.next()?;
                let mut n = 1;
                while n < 3 && self.peek_sym('-')? {
                    self.next()?;
                    n += 1;
                }
                push_inline(out, str(["-", "\u{2013}", "\u{2014}"][n - 1]));
                return Ok(true);
            }
            '\'' if !plain => {
                if self.closes_quote()? {
                    return Ok(false);
                }
                self.next()?;
                let double = self.peek_sym('\'')? && !self.closes_quote()?;
                if double {
                    self.next()?;
                }
                push_inline(out, str(if double { "\u{201d}" } else { "\u{2019}" }));
                return Ok(true);
            }
            '"' if !plain => {
                if self.closes_quote()? {
                    return Ok(false);
                }
                if self.raw_nth(1).is_some_and(|t| t.is_sym('`')) {
                    return self.quoted(out, Quote::Babel);
                }
                "\"".into()
            }
            '\u{2019}' | '\u{201d}' if !plain && self.closes_quote()? => return Ok(false),
            '`' if !plain => {
                let double = self.raw_nth(1).is_some_and(|t| t.is_sym('`'));
                return self.quoted(out, if double { Quote::Double } else { Quote::Single });
            }
            '\u{2018}' if !plain => return self.quoted(out, Quote::CurlySingle),
            '\u{201c}' if !plain => return self.quoted(out, Quote::CurlyDouble),
            c => c.into(),
        };
        self.next()?;
        push_inline(out, str(text));
        Ok(true)
    }

    /// Whether the next token(s) end the innermost open quotation.
    fn closes_quote(&mut self) -> R<bool> {
        let Some(t) = self.peek()? else { return Ok(false) };
        if t.kind != Kind::Symbol {
            return Ok(false);
        }
        let c = t.first_char();
        let word_follows = self.raw_nth(1).is_some_and(|t| t.kind == Kind::Word);
        let tick_follows = self.raw_nth(1).is_some_and(|t| t.is_sym('\''));
        Ok(match self.st.quote {
            Quote::None => false,
            Quote::Double => c == '\'' && tick_follows,
            Quote::Babel => c == '"' && tick_follows,
            Quote::CurlyDouble => c == '\u{201d}',
            Quote::Single => c == '\'' && !word_follows,
            Quote::CurlySingle => c == '\u{2019}' && !word_follows,
        })
    }

    /// A quotation. Without an end the opening quote is ordinary text.
    fn quoted(&mut self, out: &mut Inlines, q: Quote) -> R<bool> {
        let n = if matches!(q, Quote::Double | Quote::Babel) { 2 } else { 1 };
        for _ in 0..n {
            self.next()?;
        }
        let old = std::mem::replace(&mut self.st.quote, q);
        let content = self.nested(|p| p.collect_inlines())?;
        let closed = self.closes_quote()?;
        self.st.quote = old;
        if closed {
            for _ in 0..n {
                self.next()?;
            }
            let kind = if q.is_double() { QuoteType::DoubleQuote } else { QuoteType::SingleQuote };
            push_inline(out, Inline::Quoted(kind, content));
        } else {
            let open = match q {
                Quote::Babel => "\"`",
                _ if q.is_double() => "\u{201c}",
                _ => "\u{2018}",
            };
            push_inline(out, str(open));
            append_inlines(out, content);
        }
        Ok(true)
    }

    /// Consumes the opening of a group that makes up all of the group just
    /// opened: `{{...}}` counts as one group.
    pub fn enter_sole_group(&mut self) -> R<bool> {
        self.peek()?;
        let mut blank = 0;
        let mut lines = 0;
        while let Some(t) = self.raw_nth(blank).filter(|t| t.is_blank()) {
            lines += (t.kind == Kind::Newline) as usize;
            blank += 1;
        }
        if lines > 1 {
            return Ok(false);
        }
        if !self.raw_nth(blank).is_some_and(Tok::opens_group) {
            return Ok(false);
        }
        let mut depth = 0;
        let mut n = blank;
        while let Some(t) = self.raw_nth(n) {
            n += 1;
            if t.opens_group() {
                depth += 1;
            } else if t.closes_group() {
                depth -= 1;
                if depth == 0 {
                    if !self.raw_nth(n).is_some_and(Tok::closes_group) {
                        return Ok(false);
                    }
                    for _ in 0..=blank {
                        self.next()?;
                    }
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The inlines of a group up to its end, which is left.
    fn group_contents(&mut self) -> R<Inlines> {
        if self.enter_sole_group()? {
            let v = self.nested(|p| p.group_contents())?;
            self.close_group()?;
            return Ok(v);
        }
        self.plain_contents()
    }

    fn plain_contents(&mut self) -> R<Inlines> {
        let mut v = Vec::new();
        self.group(|p| {
            let saved = p.enter_group();
            while !p.peek()?.is_some_and(Tok::closes_group) && p.inline(&mut v)? {}
            p.leave_group(saved);
            Ok(())
        })?;
        Ok(v)
    }

    pub fn close_group(&mut self) -> R<()> {
        if self.peek()?.is_some_and(Tok::closes_group) {
            self.next()?;
            return Ok(());
        }
        self.note_position()?;
        self.fail()
    }

    /// `{...}` with inline contents. Groups holding blocks are left alone.
    fn group_inline(&mut self, out: &mut Inlines) -> R<bool> {
        let place = self.remaining();
        if self.open_groups.contains(&place) {
            return Ok(false);
        }
        let hit_eof = std::mem::take(&mut self.hit_eof);
        let content = self.attempt(|p| {
            p.next()?;
            let v = p.group_contents()?;
            p.close_group()?;
            Ok(v)
        })?;
        if content.is_none() && self.hit_eof {
            self.open_groups.insert(place);
        }
        self.hit_eof |= hit_eof;
        let Some(content) = content else { return Ok(false) };
        if !content.is_empty() {
            push_inline(out, Inline::Span(Attr::empty(), content));
        }
        Ok(true)
    }

    /// Inside braces brackets and quotes of the outer context do not end anything.
    pub fn enter_group(&mut self) -> (bool, Quote) {
        (std::mem::take(&mut self.st.in_bracket), std::mem::take(&mut self.st.quote))
    }

    pub fn leave_group(&mut self, saved: (bool, Quote)) {
        (self.st.in_bracket, self.st.quote) = saved;
    }

    /// An argument parsed as inlines: `{...}` or a single token.
    pub fn inline_arg(&mut self) -> R<Inlines> {
        self.skip_ws()?;
        let Some(t) = self.peek()? else { return self.fail() };
        match t.kind {
            _ if t.opens_group() => {
                let place = self.remaining();
                self.next()?;
                let v = self.group_contents()?;
                let blank = self.at_blank_line();
                let closed = self.close_group();
                self.soft = blank.then_some(place + 1);
                closed?;
                Ok(v)
            }
            Kind::Word => {
                let c = self.next_char()?.unwrap();
                Ok(vec![str(c.text())])
            }
            Kind::Newline => self.fail(),
            _ => {
                let mut v = Vec::new();
                if self.inline(&mut v)? {
                    Ok(v)
                } else {
                    self.note_position()?;
                    self.fail()
                }
            }
        }
    }

    /// The next token, with words split into characters.
    pub fn next_char(&mut self) -> R<Option<Tok>> {
        if self.peek()?.is_some_and(|t| t.kind == Kind::Word) {
            if let Some(c) = self.raw_char() {
                self.push_back(c);
            }
        }
        self.next()
    }

    /// `[...]` parsed as inlines, if present.
    pub fn inline_opt(&mut self) -> R<Option<Inlines>> {
        self.goto_bracket()?;
        if !self.eat_sym('[')? {
            return Ok(None);
        }
        let captured = if self.renamed { self.thaw_bracket()? } else { None };
        let old = std::mem::replace(&mut self.st.in_bracket, true);
        let quote = std::mem::take(&mut self.st.quote);
        let v = self.nested(|p| p.collect_inlines())?;
        self.expect_sym(']')?;
        if let Some(n) = captured {
            self.captured.truncate(n);
        }
        self.st.in_bracket = old;
        self.st.quote = quote;
        Ok(Some(v))
    }

    /// Expands what stands before the next `]` for the first time. Returns the
    /// number of tokens captured after it.
    fn thaw_bracket(&mut self) -> R<Option<usize>> {
        let toks = self.attempt(|p| {
            let (mut depth, mut out) = (0, Vec::new());
            while let Some(t) = p.next()? {
                depth += t.is_sym('{') as i32 - t.is_sym('}') as i32;
                let end = t.is_sym(']') && depth == 0;
                out.push(t);
                if end {
                    return Ok(out);
                }
            }
            p.fail()
        })?;
        let Some(mut toks) = toks else { return Ok(None) };
        crate::macros::thaw(&mut toks);
        self.push_all(toks.into_iter());
        Ok(Some(self.captured.len()))
    }

    /// Inlines made of tokens that were read before. A group stays one, even if
    /// there is nothing else.
    pub fn title_inlines(&mut self, mut toks: Vec<Tok>) -> R<Inlines> {
        crate::macros::thaw(&mut toks);
        toks.push(crate::macros::sym('}'));
        self.push_all(toks.into_iter());
        let v = self.plain_contents()?;
        self.close_group()?;
        Ok(v)
    }

    /// The tokens of `{...}`, macros expanded.
    pub fn braced(&mut self) -> R<Vec<Tok>> {
        self.expect_sym('{')?;
        let mut depth = 0;
        let mut out = Vec::new();
        loop {
            let Some(t) = self.next()? else { return self.fail() };
            if t.is_sym('{') {
                depth += 1;
            } else if t.is_sym('}') {
                if depth == 0 {
                    return Ok(out);
                }
                depth -= 1;
            }
            out.push(t);
        }
    }

    /// The text of a required `{...}`, directly after the command.
    pub fn braced_text(&mut self) -> R<String> {
        Ok(untokenize(&self.braced()?))
    }

    /// The number of blanks, comments and line ends before a `[`.
    pub fn before_bracket(&self) -> Option<usize> {
        let mut newline = false;
        let mut n = 0;
        loop {
            let t = self.raw_nth(n)?;
            match t.kind {
                Kind::Spaces | Kind::Comment => {}
                Kind::Newline if !newline => newline = true,
                _ => return t.is_sym('[').then_some(n),
            }
            n += 1;
        }
    }

    /// The number of tokens up to the next text on this or the next line.
    fn blanks_ahead(&self) -> usize {
        let mut newline = false;
        let mut n = 0;
        while let Some(t) = self.raw_nth(n) {
            match t.kind {
                Kind::Spaces => {}
                Kind::Comment if !newline => {}
                Kind::Newline if newline => return 0,
                Kind::Newline => newline = true,
                _ => break,
            }
            n += 1;
        }
        n
    }

    /// Whether a `{` stands on the next line.
    fn before_brace(&self) -> bool {
        self.raw_nth(self.blanks_ahead()).is_some_and(|t| t.is_sym('{'))
    }

    /// Goes to a `[` on this or the next line, otherwise to the next nonblank.
    fn goto_bracket(&mut self) -> R<()> {
        self.peek()?;
        match self.before_bracket() {
            Some(n) if self.remaining() > self.no_bracket + n => {
                for _ in 0..n {
                    self.next()?;
                }
                Ok(())
            }
            _ => self.skip_spaces(),
        }
    }

    /// `[...]` as tokens, if present; it may stand on the next line.
    pub fn bracketed(&mut self) -> R<Option<Vec<Tok>>> {
        self.goto_bracket()?;
        if !self.peek_sym('[')? {
            return Ok(None);
        }
        let left = self.remaining();
        if left <= self.no_bracket {
            return Ok(None);
        }
        self.attempt(|p| {
            p.next()?;
            let mut depth = 0;
            let mut seen = false;
            let mut out = Vec::new();
            loop {
                let Some(t) = p.next()? else {
                    if !seen && !p.at_end_mark() {
                        p.no_bracket = left;
                    }
                    return p.fail();
                };
                seen |= t.is_sym(']');
                if depth == 0 && t.is_sym(']') {
                    return Ok(out);
                }
                if t.is_sym('{') {
                    depth += 1;
                } else if t.is_sym('}') {
                    if depth == 0 {
                        return p.fail();
                    }
                    depth -= 1;
                }
                out.push(t);
            }
        })
    }

    pub fn skip_opts(&mut self) -> R<()> {
        let mut any = false;
        while self.bracketed()?.is_some() {
            any = true;
        }
        if any && self.before_brace() {
            self.skip_ws()?;
        }
        Ok(())
    }

    /// Skips `<...>` of beamer directly after a command.
    pub fn skip_overlay(&mut self) -> R<()> {
        if !self.peek_sym('<')? {
            return Ok(());
        }
        let mut n = 1;
        loop {
            match self.raw_nth(n) {
                Some(t) if t.is_sym('>') => break,
                Some(t)
                    if matches!(t.kind, Kind::Word | Kind::Symbol | Kind::Spaces | Kind::Ctrl) && !t.is_sym('{') =>
                {
                    n += 1
                }
                _ => return Ok(()),
            }
        }
        for _ in 0..=n {
            self.next()?;
        }
        Ok(())
    }

    /// The control sequence and its likely arguments as raw TeX; `t` has been
    /// consumed already.
    pub fn raw_command(&mut self, t: &Tok) -> R<String> {
        let mut s = t.text().to_string();
        if self.eat_sym('*')? {
            s = format!("\\{}*", t.name());
            self.skip_ws()?;
        }
        let overlay = self.peek_sym('<')?;
        self.skip_overlay()?;
        let glue = matches!(t.name(), "hskip" | "vskip" | "mskip");
        let mut dimension = self.raw_dimension(&mut s, glue)?;
        if glue && dimension {
            return Ok(s);
        }
        let bare = overlay || dimension;
        if t.is_ctrl("arraybackslash") {
            return Ok(s);
        }
        while !dimension {
            self.peek()?;
            let Some(n) = self.before_bracket() else { break };
            let mut blanks = String::new();
            (0..n).for_each(|i| blanks.push_str(self.raw_nth(i).unwrap().text()));
            let Some(toks) = self.bracketed()? else { break };
            s.push_str(&blanks);
            s.push('[');
            toks.iter().for_each(|t| push_token(&mut s, t));
            s.push(']');
            dimension = self.raw_dimension(&mut s, false)?;
            // Blanks up to the next line belong to the bracket.
            if !dimension && self.before_bracket().is_none() {
                for _ in 0..self.blanks_ahead() {
                    s.push_str(self.next()?.unwrap().text());
                }
                if !self.peek_sym('{')? {
                    return Ok(s);
                }
            }
        }
        if !bare
            && t.name().starts_with(|c: char| c.is_alphabetic())
            && self.peek()?.is_some_and(|t| t.kind == Kind::Spaces)
            && self.raw_nth(1).is_some_and(|t| t.is_sym('{'))
        {
            s.push_str(self.next()?.unwrap().text());
        }
        while self.peek_sym('{')? {
            let toks = self.braced()?;
            s.push('{');
            toks.iter().for_each(|t| push_token(&mut s, t));
            s.push('}');
        }
        Ok(s)
    }

    /// `=1pt`, `2pt plus 1pt minus 1pt` and the like.
    /// Without `glue` nothing after the first length belongs to it.
    pub fn raw_dimension(&mut self, s: &mut String, glue: bool) -> R<bool> {
        let r = self.attempt(|p| {
            let mut out = String::new();
            p.eat_blank_text(&mut out)?;
            if p.peek()?.is_some_and(|t| t.kind == Kind::Newline) && !p.at_blank_line() {
                out.push('\n');
                p.next()?;
                p.eat_blank_text(&mut out)?;
            }
            if p.eat_sym('=')? {
                out.push('=');
            }
            p.dimension(&mut out)?;
            for word in ["plus", "minus"].into_iter().filter(|_| glue) {
                let more = p.attempt(|p| {
                    let mut o = String::new();
                    p.eat_blank_text(&mut o)?;
                    match p.peek()? {
                        Some(t) if t.text() == word => {
                            o.push_str(word);
                            p.next()?;
                        }
                        _ => return p.fail(),
                    }
                    p.eat_blank_text(&mut o)?;
                    p.dimension(&mut o)?;
                    Ok(o)
                })?;
                if let Some(o) = more {
                    out.push_str(&o);
                }
            }
            Ok(out)
        })?;
        if let Some(o) = &r {
            s.push_str(o);
        }
        Ok(r.is_some())
    }

    fn eat_blank_text(&mut self, out: &mut String) -> R<()> {
        while self.peek()?.is_some_and(|t| t.kind == Kind::Spaces) {
            out.push_str(self.next()?.unwrap().text());
        }
        Ok(())
    }

    /// A number with an optional unit.
    fn dimension(&mut self, out: &mut String) -> R<()> {
        if self.peek_sym('-')? {
            out.push_str(self.next()?.unwrap().text());
        }
        let mut text = String::new();
        if self.peek()?.is_some_and(|t| t.kind == Kind::Word && t.first_char().is_ascii_digit()) {
            text.push_str(self.next()?.unwrap().text());
        }
        let digits_only = text.bytes().all(|b| b.is_ascii_digit());
        if digits_only
            && self.peek_sym('.')?
            && self.raw_nth(1).is_some_and(|t| t.kind == Kind::Word && t.first_char().is_ascii_digit())
        {
            self.next()?;
            text.push('.');
            text.push_str(self.next()?.unwrap().text());
        }
        let unit = text.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        if unit.is_empty()
            && !text.contains('.')
            && self.peek_sym('.')?
            && self.raw_nth(1).is_some_and(|t| t.kind == Kind::Word)
        {
            return self.fail();
        }
        if text.is_empty() || !(unit.is_empty() || UNITS.contains(&unit)) {
            return self.fail();
        }
        out.push_str(&text);
        Ok(())
    }

    /// Emits raw TeX if the reader keeps it.
    pub fn push_raw(&mut self, out: &mut Inlines, s: String) {
        if self.raw_tex {
            push_inline(out, Inline::RawInline("latex".into(), s));
        }
    }

    /// The rest of the group after a font switch such as `\bfseries`.
    fn switch(&mut self, out: &mut Inlines, f: impl FnOnce(Inlines) -> Inlines) -> R<()> {
        if self.peek_sym('{')? && self.raw_nth(1).is_some_and(|t| t.is_sym('}')) {
            self.next()?;
            self.next()?;
        }
        self.skip_spaces()?;
        let v = self.nested(|p| p.collect_inlines())?;
        for i in f(v) {
            push_inline(out, i);
        }
        Ok(())
    }

    pub fn skip_ws_in_paragraph(&mut self) -> R<()> {
        while self.peek()?.is_some_and(|t| matches!(t.kind, Kind::Spaces | Kind::Comment))
            || (self.peek()?.is_some_and(|t| t.kind == Kind::Newline) && !self.at_blank_line())
        {
            self.next()?;
        }
        Ok(())
    }

    /// Runs `f` with typewriter rules and turns the result into code.
    pub fn typewriter(&mut self, f: impl FnOnce(&mut Self) -> R<Inlines>) -> R<Inlines> {
        let old = std::mem::replace(&mut self.st.in_tt, true);
        let v = f(self)?;
        self.st.in_tt = old;
        Ok(code_like(v))
    }

    // ------------------------------------------------------------ commands

    fn command(&mut self, out: &mut Inlines) -> R<bool> {
        let t = self.peek()?.unwrap();
        let name = t.name().to_string();
        if self.macro_definition_inline(&name)? {
            return Ok(true);
        }
        if let Some(done) = self.known_command(&name, out)? {
            return Ok(done);
        }
        if self.is_block_command(&name) {
            return Ok(false);
        }
        let t = self.next()?.unwrap();
        let raw = self.raw_command(&t)?;
        if self.raw_tex {
            self.push_raw(out, raw);
        } else {
            self.skipped(&t, &raw);
        }
        Ok(true)
    }

    /// A definition inside a paragraph.
    fn macro_definition_inline(&mut self, name: &str) -> R<bool> {
        if !self.macros_on || !crate::macros::is_definition(name) {
            return Ok(false);
        }
        self.definition()
    }

    /// Runs a definition. Malformed LaTeX3 definitions are left to be treated
    /// as unknown commands.
    pub fn definition(&mut self) -> R<bool> {
        let name = self.peek()?.map(|t| t.name().to_string()).unwrap_or_default();
        if crate::xparse::is_definition(&name) {
            return Ok(self.attempt(|p| p.macro_definition())?.unwrap_or(false));
        }
        self.macro_definition()
    }

    pub fn skipped(&mut self, t: &Tok, raw: &str) {
        self.env.info(format!("Skipped '{raw}' at line {} column {}", t.line, t.col));
    }

    /// Drops the star of a command that means the same without it.
    pub fn drop_star(&mut self, name: &str) {
        if !self.raw_nth(1).is_some_and(|t| t.is_sym('*'))
            || !name.starts_with(char::is_alphabetic)
            || matches!(name, "verb" | "Verb" | "enquote" | "foreignquote" | "hyphenquote")
            || crate::cite::is_citation(name)
        {
            return;
        }
        let t = self.raw_pop();
        self.raw_pop();
        for _ in 0..self.blanks_ahead() {
            self.raw_pop();
        }
        if let Some(t) = t {
            self.push_back(t);
        }
    }

    /// Commands with an inline meaning. `None` if the command is not one of
    /// them, `Some(false)` if it ends the inline sequence.
    fn known_command(&mut self, name: &str, out: &mut Inlines) -> R<Option<bool>> {
        if self.is_inline_command(name) {
            self.drop_star(name);
        }
        if let Some(s) = symbols::symbol(name) {
            self.next()?;
            push_inline(out, str(s));
            return Ok(Some(true));
        }
        if let Some(mark) = symbols::accent(name) {
            self.next()?;
            self.accent(mark, out)?;
            return Ok(Some(true));
        }
        if let Some(term) = symbols::term(name) {
            self.next()?;
            let s = self.translate(term);
            push_inline(out, str(s));
            return Ok(Some(true));
        }
        type Wrap = fn(Inlines) -> Inline;
        let wrap: Option<Wrap> = match name {
            "emph" | "textit" | "textsl" => Some(Inline::Emph),
            "textbf" => Some(Inline::Strong),
            "textsc" => Some(Inline::SmallCaps),
            "sout" | "st" => Some(Inline::Strikeout),
            "textsuperscript" => Some(Inline::Superscript),
            "textsubscript" => Some(Inline::Subscript),
            _ => None,
        };
        if let Some(w) = wrap {
            self.next()?;
            self.skip_overlay()?;
            let v = self.inline_arg()?;
            push_extracting(out, v, w);
            return Ok(Some(true));
        }
        let class = match name {
            "textsf" => "sans-serif",
            "textrm" => "roman",
            "textup" => "upright",
            "textmd" => "medium",
            "hl" => "mark",
            _ => "",
        };
        if !class.is_empty() {
            self.next()?;
            self.skip_overlay()?;
            let v = self.inline_arg()?;
            push_extracting(out, v, |v| span(&[class], &[], v));
            return Ok(Some(true));
        }
        match name {
            "underline" | "uline" | "ul" | "alert" | "textnormal" | "NoCaseChange" => {
                self.next()?;
                self.skip_overlay()?;
                if name == "alert" {
                    self.skip_opts()?;
                    self.skip_overlay()?;
                }
                let v = self.inline_arg()?;
                push_inline(
                    out,
                    match name {
                        "alert" => span(&["alert"], &[], v),
                        "textnormal" => span(&["nodecor"], &[], v),
                        "NoCaseChange" => span(&["nocasechange"], &[], v),
                        _ => Inline::Underline(v),
                    },
                );
            }
            "begin" => return self.inline_environment(out).map(Some),
            "end" | "item" | "and" => return Ok(Some(false)),
            "\\" if self.st.in_cell => return Ok(Some(false)),
            "\\" => {
                self.next()?;
                self.bracketed()?;
                // Even an empty line after it does not end the paragraph.
                self.skip_all_ws()?;
                push_inline(out, Inline::LineBreak);
            }
            "newline" => {
                self.next()?;
                push_inline(out, Inline::LineBreak);
            }
            " " | "\t" | "\n" => {
                self.next()?;
                push_inline(out, str("\u{a0}"));
            }
            "(" => self.delimited_math(out, ")", MathType::InlineMath)?,
            "[" => self.delimited_math(out, "]", MathType::DisplayMath)?,
            "ensuremath" => {
                self.next()?;
                let old = std::mem::replace(&mut self.st.in_math, true);
                let toks = self.braced()?;
                self.st.in_math = old;
                push_inline(out, Inline::Math(MathType::InlineMath, untokenize(&toks).trim().to_string()));
            }
            "rm" => {
                self.next()?;
                self.switch(out, |v| v)?;
            }
            "bf" | "bfseries" => {
                self.next()?;
                self.switch(out, |v| {
                    let mut out = Vec::new();
                    push_extracting(&mut out, v, Inline::Strong);
                    out
                })?;
            }
            "it" | "itshape" | "sl" | "slshape" | "em" => {
                self.next()?;
                self.switch(out, |v| {
                    let mut out = Vec::new();
                    push_extracting(&mut out, v, Inline::Emph);
                    out
                })?;
            }
            "scshape" => {
                self.next()?;
                self.switch(out, |v| wrapped(v, Inline::SmallCaps))?;
            }
            "tt" | "ttfamily" => {
                self.next()?;
                let old = self.st.in_tt;
                let family = name == "ttfamily";
                self.switch(out, |mut v| {
                    if old {
                        return v;
                    }
                    // Blanks at the ends stay outside of `\ttfamily`.
                    let blank = |i: Option<&Inline>| matches!(i, Some(Inline::Space | Inline::SoftBreak));
                    let last = if family && blank(v.last()) { v.pop() } else { None };
                    let first = (family && blank(v.first())).then(|| v.remove(0));
                    first.into_iter().chain(code_like(v)).chain(last).collect()
                })?;
            }
            "texttt" | "textnhtt" | "nhttfamily" => {
                self.next()?;
                let v = self.typewriter(|p| p.inline_arg())?;
                append_inlines(out, v);
            }
            "bgroup" | "begingroup" => {
                if !self.group_inline(out)? {
                    let t = self.next()?.unwrap();
                    let raw = self.raw_command(&t)?;
                    self.push_raw(out, raw);
                }
            }
            "egroup" | "endgroup" => {
                let t = self.next()?.unwrap();
                let raw = self.raw_command(&t)?;
                self.push_raw(out, raw);
            }
            "xspace" => {
                self.next()?;
                self.xspace(out)?;
            }
            "footnote" | "thanks" => {
                self.next()?;
                self.skip_overlay()?;
                self.skip_opts()?;
                self.footnote(name == "footnote", out)?;
            }
            "footnotemark" | "footnotetext" => self.split_footnote(name, out)?,
            "verb" | "Verb" => self.verb(out)?,
            "lstinline" | "mintinline" => self.inline_listing(name, out)?,
            "passthrough" | "nohyphens" => {
                self.next()?;
                let mut v = self.inline_arg()?;
                if name == "passthrough" {
                    crate::verbatim::unescape_passthrough(&mut v);
                }
                append_inlines(out, v);
            }
            "pandocbounded" => {
                self.next()?;
                let v = self.inline_arg()?;
                append_inlines(out, v);
            }
            "mbox" | "hbox" | "vbox" => {
                if self.raw_tex {
                    return self.raw_inline(out).map(Some);
                }
                self.next()?;
                if self.raw_top().is_some_and(|t| matches!(t.kind, Kind::Comment | Kind::Newline))
                    && self.before_brace()
                {
                    self.skip_ws()?;
                    let v = self.inline_arg()?;
                    append_inlines(out, v);
                    return Ok(Some(true));
                }
                let n = self.raw_nth(0).is_some_and(|t| t.is_blank()) as usize;
                if !self.raw_nth(n).is_some_and(|t| t.is_sym('{')) {
                    return Ok(Some(true));
                }
                let v = self.inline_arg()?;
                append_inlines(out, if name == "vbox" { v } else { unbreakable(v) });
            }
            "textcolor" | "colorbox" => {
                let v = self.attempt(|p| {
                    p.next()?;
                    p.skip_opts()?;
                    let color = p.braced_text()?;
                    p.skip_ws()?;
                    Ok((color, p.inline_arg()?))
                })?;
                let Some((color, v)) = v else {
                    // Leave coloured blocks to the block parser.
                    return Ok(Some(false));
                };
                let prop = if name == "textcolor" { "color" } else { "background-color" };
                push_inline(out, span(&[], &[("style", &format!("{prop}: {color}"))], v));
            }
            "MakeUppercase" | "MakeTextUppercase" | "uppercase" | "MakeLowercase" | "MakeTextLowercase"
            | "lowercase" | "MakeTitlecase" => self.change_case(name, out)?,
            "enquote" | "foreignquote" | "hyphenquote" | "mkbibquote" => return self.enquote(name, out).map(Some),
            "includegraphics" | "includesvg" => {
                self.next()?;
                let i = self.graphics()?;
                push_inline(out, i);
            }
            "url" => {
                self.next()?;
                let u = self.url_arg()?;
                let link = Inline::Link(attr("", &["uri"], &[]), vec![str(u.clone())], Target(u, String::new()));
                push_inline(out, if self.st.in_tt { code_like(vec![link]).pop().unwrap() } else { link });
            }
            "nolinkurl" => {
                self.next()?;
                let u = self.url_arg()?;
                push_inline(out, Inline::Code(Attr::empty(), u));
            }
            "href" => {
                self.next()?;
                let u = self.url_arg()?;
                let v = self.inline_arg()?;
                push_inline(out, Inline::Link(Attr::empty(), v, Target(u, String::new())));
            }
            "hyperlink" => {
                self.next()?;
                let u = self.braced_text()?;
                let v = self.inline_arg()?;
                push_inline(out, Inline::Link(Attr::empty(), v, Target(format!("#{u}"), String::new())));
            }
            "hypertarget" => {
                let v = self.attempt(|p| {
                    p.next()?;
                    let id = p.braced_text()?;
                    Ok((id, p.inline_arg()?))
                })?;
                match v {
                    Some((id, v)) => push_inline(out, Inline::Span(Attr(id, vec![], vec![]), v)),
                    None => return Ok(Some(false)),
                }
            }
            "hyperref" => {
                self.next()?;
                if let Some(label) = self.bracketed()? {
                    let v = self.inline_arg()?;
                    push_inline(
                        out,
                        Inline::Link(Attr::empty(), v, Target(format!("#{}", untokenize(&label)), String::new())),
                    );
                } else {
                    let u = self.braced_text()?;
                    self.braced_text()?;
                    self.braced_text()?;
                    let v = self.inline_arg()?;
                    push_inline(out, Inline::Link(Attr::empty(), v, Target(u, String::new())));
                }
            }
            "label" | "ref" | "cref" | "Cref" | "vref" | "eqref" | "autoref" | "lettrine" => {
                if self.raw_tex {
                    if matches!(name, "ref" | "autoref") && self.raw_nth(1).is_some_and(|t| t.is_sym('*')) {
                        let t = self.next()?.unwrap();
                        self.next()?;
                        self.push_back(t);
                    }
                    return self.raw_inline(out).map(Some);
                }
                return self.reference(name, out).map(Some);
            }
            "autocap" => {
                self.next()?;
                let v = self.inline_arg()?;
                push_inline(out, span(&[], &[], v));
            }
            "texorpdfstring" => {
                self.next()?;
                let v = self.inline_arg()?;
                self.tok_arg()?;
                append_inlines(out, v);
            }
            "ps" => {
                self.next()?;
                push_inline(out, str("PS."));
                push_inline(out, Inline::Space);
            }
            "today" => {
                self.next()?;
                push_inline(out, str(today()));
            }
            "bibstring" => {
                self.next()?;
                let s = self.braced_text()?;
                push_inline(out, span(&[], &[("bibstring", &s)], vec![str(s.clone())]));
            }
            "mkbibparens" | "mkbibbrackets" | "mkbibemph" | "mkbibitalic" | "mkbibbold" => {
                self.next()?;
                let v = self.inline_arg()?;
                let v = match name {
                    "mkbibparens" => surrounded("(", v, ")"),
                    "mkbibbrackets" => surrounded("[", v, "]"),
                    "mkbibbold" => vec![Inline::Strong(v)],
                    _ => vec![Inline::Emph(v)],
                };
                push_inline(out, Inline::Span(Attr::empty(), v));
            }
            "adddotspace" => {
                self.next()?;
                push_inline(out, Inline::Span(Attr::empty(), vec![str("."), Inline::Space]));
            }
            "newtoggle" | "toggletrue" | "togglefalse" => {
                self.next()?;
                let n = self.braced_text()?;
                self.toggles.insert(n, name == "toggletrue");
            }
            "iftoggle" => self.iftoggle()?,
            "SI" | "qty" | "si" | "unit" | "num" | "numlist" | "numrange" | "SIrange" | "qtyrange" | "SIlist"
            | "qtylist" | "ang" => {
                self.next()?;
                self.siunitx(name, out)?;
            }
            "nocite" => {
                self.next()?;
                self.nocite()?;
            }
            "RN" | "Rn" => {
                self.next()?;
                self.skip_ws()?;
                let n = untokenize(&self.braced()?);
                match n.trim().parse::<u32>().ok().and_then(symbols::roman) {
                    Some(r) => push_inline(out, str(if name == "RN" { r } else { r.to_lowercase() })),
                    None => return self.fail(),
                }
            }
            "vadjust" | "mskip" | "hskip" | "vskip" | "kern" | "mkern" => {
                return self.raw_primitive(name, out).map(Some)
            }
            "ifdim" => {
                self.next()?;
                let mut s = String::from("\\ifdim");
                loop {
                    let Some(t) = self.next()? else { return self.fail() };
                    push_token(&mut s, &t);
                    if t.is_ctrl("fi") {
                        break;
                    }
                }
                push_inline(out, Inline::RawInline("latex".into(), s));
            }
            "input" | "expandableinput" => return self.input_inline(name, out).map(Some),
            "DeclareTitlecaseExclusions" => {
                self.next()?;
                let words = self.braced_text()?;
                self.title_exclusions.extend(words.split(',').map(|w| w.trim().to_string()));
            }
            _ if symbols::SIZE_COMMANDS.contains(&name) => {
                let t = self.next()?.unwrap();
                self.push_raw(out, t.text().to_string());
            }
            _ if symbols::IGNORED.contains(&name) => {
                self.next()?;
            }
            _ => {
                if self.citation(name, out)? || self.acronym(name, out)? {
                    return Ok(Some(true));
                }
                if self.language_command(name, out)? {
                    return Ok(Some(true));
                }
                return Ok(None);
            }
        }
        Ok(Some(true))
    }

    /// Emits the command as raw TeX. If no argument follows, only its name.
    pub fn raw_inline(&mut self, out: &mut Inlines) -> R<bool> {
        let t = self.next()?.unwrap();
        let raw = self.raw_command(&t)?;
        let raw = if raw == t.text() { raw.trim_end().to_string() } else { raw };
        if self.raw_tex {
            self.push_raw(out, raw);
        } else {
            self.skipped(&t, &raw);
        }
        Ok(true)
    }

    fn iftoggle(&mut self) -> R<()> {
        self.next()?;
        let n = self.braced_text()?;
        self.skip_all_ws()?;
        let old = std::mem::replace(&mut self.expand, false);
        let yes = self.captured_group()?;
        self.skip_all_ws()?;
        let no = self.captured_group()?;
        self.expand = old;
        match self.toggles.get(&n) {
            Some(true) => self.push_all(yes.into_iter()),
            Some(false) => self.push_all(no.into_iter()),
            None => {}
        }
        Ok(())
    }

    fn xspace(&mut self, out: &mut Inlines) -> R<()> {
        if self.peek()?.is_some_and(|t| t.kind == Kind::Word) {
            push_inline(out, Inline::Space);
        }
        Ok(())
    }

    fn accent(&mut self, mark: symbols::Accent, out: &mut Inlines) -> R<()> {
        let v = self.attempt(|p| {
            // Even an empty line does not end the search for the letter.
            p.skip_all_ws()?;
            p.inline_arg()
        })?;
        let Some(mut v) = v else {
            push_inline(out, str(mark.alone));
            return Ok(());
        };
        match v.first_mut() {
            Some(Inline::Str(s)) => {
                *s = symbols::compose(s, &mark);
                append_inlines(out, v);
            }
            Some(Inline::Space) | Some(Inline::SoftBreak) | None => push_inline(out, str(mark.alone)),
            Some(_) => append_inlines(out, v),
        }
        Ok(())
    }

    fn change_case(&mut self, name: &str, out: &mut Inlines) -> R<()> {
        self.next()?;
        let opts = self.bracketed()?.map(|o| untokenize(&o)).unwrap_or_default();
        let mut v = self.inline_arg()?;
        match name {
            "MakeUppercase" | "MakeTextUppercase" | "uppercase" => crate::case::map(&mut v, &|s| s.to_uppercase()),
            "MakeTitlecase" => {
                let all =
                    opts.split(',').any(|o| o.split('=').map(|s| s.trim_matches(['{', '}', ' '])).eq(["words", "all"]));
                crate::case::titlecase(&mut v, all, &self.title_exclusions)
            }
            _ => crate::case::map(&mut v, &|s| s.to_lowercase()),
        }
        let v = crate::case::release(v);
        append_inlines(out, v);
        Ok(())
    }

    /// `\enquote` and its variants.
    fn enquote(&mut self, name: &str, out: &mut Inlines) -> R<bool> {
        self.next()?;
        let star = name != "mkbibquote" && self.eat_sym('*')?;
        let lang = if matches!(name, "foreignquote" | "hyphenquote") {
            let l = self.braced_text()?;
            crate::lang::babel_to_bcp47(&l)
        } else {
            None
        };
        if name != "mkbibquote" {
            self.skip_opts()?;
        }
        let double = !star && !self.st.enquote_double;
        let old = std::mem::replace(&mut self.st.enquote_double, double);
        let mut v = self.inline_arg()?;
        self.st.enquote_double = old;
        if let Some(l) = lang {
            v = vec![span(&[], &[("lang", &l)], v)];
        }
        let q = Inline::Quoted(if double { QuoteType::DoubleQuote } else { QuoteType::SingleQuote }, v);
        push_inline(out, if name == "mkbibquote" { Inline::Span(Attr::empty(), vec![q]) } else { q });
        Ok(true)
    }

    /// A URL argument: macros are expanded, everything else is literal.
    pub fn url_arg(&mut self) -> R<String> {
        self.expect_sym('{')?;
        let mut depth = 0;
        let mut s = String::new();
        loop {
            let Some(t) = self.next()? else { return self.fail() };
            match t.kind {
                Kind::Symbol if t.is_sym('{') => depth += 1,
                Kind::Symbol if t.is_sym('}') => {
                    if depth == 0 {
                        return Ok(s);
                    }
                    depth -= 1;
                }
                Kind::Comment if t.text().contains('}') => {
                    // `%` is an ordinary character here.
                    s.push('%');
                    let rest = t.retokenize(1, false);
                    self.push_all(rest.into_iter());
                    continue;
                }
                Kind::Ctrl if t.text().len() == 2 && !t.name().starts_with(|c: char| c.is_alphanumeric()) => {
                    s.push_str(t.name());
                    continue;
                }
                _ => {}
            }
            push_token(&mut s, &t);
        }
    }

    fn raw_primitive(&mut self, name: &str, out: &mut Inlines) -> R<bool> {
        let t = self.next()?.unwrap();
        let mut s = t.text().to_string();
        let braces = {
            let n = self.raw_nth(0).is_some_and(|t| t.kind == Kind::Spaces) as usize;
            self.raw_nth(n).is_some_and(|t| t.is_sym('{'))
        };
        if matches!(name, "kern" | "mkern") || (name == "vadjust" && !braces) {
            // Without a dimension they are taken for unknown commands.
            s = self.raw_command(&t)?;
        } else if name == "vadjust" {
            self.skip_ws()?;
            let toks = self.braced()?;
            s = format!("\\vadjust{{{}}}", untokenize(&toks));
        } else if !self.raw_dimension(&mut s, true)? {
            self.note_position()?;
            return self.fail();
        }
        self.push_raw(out, s);
        Ok(true)
    }

    fn inline_environment(&mut self, out: &mut Inlines) -> R<bool> {
        match self.raw_env_name(1) {
            Some((env, _)) if crate::math::is_math_env(&env) => {
                self.math_environment(&env, out)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}

pub(crate) const UNITS: &[&str] = &["pt", "pc", "in", "bp", "cm", "mm", "dd", "cc", "sp", "ex", "em", "mu"];

fn wrapped(mut v: Inlines, f: impl FnOnce(Inlines) -> Inline) -> Inlines {
    let mut out = Vec::new();
    if matches!(v.last(), Some(Inline::Space | Inline::SoftBreak)) || !v.is_empty() {
        push_extracting(&mut out, std::mem::take(&mut v), f);
    }
    out
}

fn surrounded(a: &str, v: Inlines, b: &str) -> Inlines {
    let mut out = vec![str(a)];
    append_inlines(&mut out, v);
    push_inline(&mut out, str(b));
    out
}

/// Text in a box: blanks do not break and `\\` has no effect.
fn unbreakable(v: Inlines) -> Inlines {
    v.into_iter()
        .map(|i| match i {
            Inline::Space | Inline::SoftBreak => str("\u{a0}"),
            Inline::LineBreak => str(""),
            Inline::Emph(x) => Inline::Emph(unbreakable(x)),
            Inline::Strong(x) => Inline::Strong(unbreakable(x)),
            Inline::Underline(x) => Inline::Underline(unbreakable(x)),
            Inline::Strikeout(x) => Inline::Strikeout(unbreakable(x)),
            Inline::SmallCaps(x) => Inline::SmallCaps(unbreakable(x)),
            Inline::Superscript(x) => Inline::Superscript(unbreakable(x)),
            Inline::Subscript(x) => Inline::Subscript(unbreakable(x)),
            Inline::Quoted(q, x) => Inline::Quoted(q, unbreakable(x)),
            Inline::Link(a, x, t) => Inline::Link(a, unbreakable(x), t),
            Inline::Span(a, x) => Inline::Span(a, unbreakable(x)),
            i => i,
        })
        .collect()
}

/// Quotations as text with quotation marks.
fn unquoted(v: Inlines) -> Inlines {
    if !v.iter().any(|i| matches!(i, Inline::Quoted(..))) {
        return v;
    }
    let mut out = Vec::with_capacity(v.len() + 2);
    for i in v {
        if let Inline::Quoted(q, x) = i {
            let (open, close) = if q == QuoteType::DoubleQuote { ("“", "”") } else { ("‘", "’") };
            out.push(str(open));
            out.extend(unquoted(x));
            out.push(str(close));
        } else {
            out.push(i);
        }
    }
    out
}

/// Turns the text of an inline list into code, keeping other formatting.
pub(crate) fn code_like(v: Inlines) -> Inlines {
    let mut out: Inlines = Vec::with_capacity(v.len());
    let mut text = String::new();
    let flush = |text: &mut String, out: &mut Inlines| {
        if !text.is_empty() {
            out.push(Inline::Code(Attr::empty(), std::mem::take(text)));
        }
    };
    for i in unquoted(v) {
        match i {
            Inline::Str(s) => text.push_str(&s),
            Inline::Space | Inline::SoftBreak => text.push(' '),
            other => {
                flush(&mut text, &mut out);
                push_inline(
                    &mut out,
                    match other {
                        Inline::Emph(x) => Inline::Emph(code_like(x)),
                        Inline::Strong(x) => Inline::Strong(code_like(x)),
                        Inline::Underline(x) => Inline::Underline(code_like(x)),
                        Inline::Strikeout(x) => Inline::Strikeout(code_like(x)),
                        Inline::SmallCaps(x) => Inline::SmallCaps(code_like(x)),
                        Inline::Superscript(x) => Inline::Superscript(code_like(x)),
                        Inline::Subscript(x) => Inline::Subscript(code_like(x)),
                        Inline::Link(a, x, t) => Inline::Link(a, code_like(x), t),
                        Inline::Span(a, x) => Inline::Span(a, code_like(x)),
                        Inline::Note(b) => Inline::Note(code_like_blocks(b)),
                        o => o,
                    },
                );
            }
        }
    }
    flush(&mut text, &mut out);
    out
}

fn code_like_blocks(v: Vec<panoxide_core::ast::Block>) -> Vec<panoxide_core::ast::Block> {
    use panoxide_core::ast::Block;
    v.into_iter()
        .map(|b| match b {
            Block::Para(x) => Block::Para(code_like(x)),
            Block::Plain(x) => Block::Plain(code_like(x)),
            Block::BlockQuote(x) => Block::BlockQuote(code_like_blocks(x)),
            Block::Div(a, x) => Block::Div(a, code_like_blocks(x)),
            Block::BulletList(x) => Block::BulletList(x.into_iter().map(code_like_blocks).collect()),
            Block::OrderedList(a, x) => Block::OrderedList(a, x.into_iter().map(code_like_blocks).collect()),
            b => b,
        })
        .collect()
}

/// The current date, or the one given by `SOURCE_DATE_EPOCH`.
fn today() -> String {
    let (y, m, d) = panoxide_core::time::local_date(panoxide_core::time::timestamp());
    format!("{y}-{m:02}-{d:02}")
}

/// Whether a command is handled by [`P::inline`] rather than kept as raw TeX.
const INLINE_COMMANDS: &[&str] = &[
    "\t",
    "\n",
    " ",
    "(",
    "MakeLowercase",
    "MakeTextLowercase",
    "MakeTextUppercase",
    "MakeTitlecase",
    "MakeUppercase",
    "NoCaseChange",
    "RN",
    "Rn",
    "SI",
    "SIlist",
    "SIrange",
    "Verb",
    "[",
    "\\",
    "adddotspace",
    "alert",
    "and",
    "ang",
    "autocap",
    "autoref",
    "begin",
    "bf",
    "bfseries",
    "bibstring",
    "colorbox",
    "Cref",
    "cref",
    "em",
    "emph",
    "enquote",
    "ensuremath",
    "eqref",
    "footnote",
    "footnotemark",
    "footnotetext",
    "foreignlanguage",
    "foreignquote",
    "hbox",
    "hl",
    "href",
    "hskip",
    "hyperlink",
    "hyperref",
    "hypertarget",
    "hyphenquote",
    "ifdim",
    "iftoggle",
    "includegraphics",
    "includesvg",
    "it",
    "itshape",
    "kern",
    "label",
    "lettrine",
    "lowercase",
    "lstinline",
    "mbox",
    "mintinline",
    "mkbibbold",
    "mkbibbrackets",
    "mkbibemph",
    "mkbibitalic",
    "mkbibparens",
    "mkbibquote",
    "mkern",
    "mskip",
    "newline",
    "newtoggle",
    "nhttfamily",
    "nocite",
    "nohyphens",
    "nolinkurl",
    "num",
    "numlist",
    "numrange",
    "pandocbounded",
    "passthrough",
    "ps",
    "qty",
    "qtylist",
    "qtyrange",
    "ref",
    "rm",
    "scshape",
    "si",
    "sl",
    "slshape",
    "sout",
    "st",
    "texorpdfstring",
    "textbf",
    "textcolor",
    "textit",
    "textmd",
    "textnhtt",
    "textnormal",
    "textrm",
    "textsc",
    "textsf",
    "textsl",
    "textsubscript",
    "textsuperscript",
    "texttt",
    "textup",
    "thanks",
    "today",
    "togglefalse",
    "toggletrue",
    "tt",
    "ttfamily",
    "ul",
    "uline",
    "underline",
    "unit",
    "uppercase",
    "url",
    "vadjust",
    "vbox",
    "verb",
    "vref",
    "vskip",
    "xspace",
];

impl P<'_> {
    pub fn is_inline_command(&self, name: &str) -> bool {
        INLINE_COMMANDS.contains(&name)
            || symbols::symbol(name).is_some()
            || symbols::accent(name).is_some()
            || symbols::term(name).is_some()
            || symbols::SIZE_COMMANDS.contains(&name)
            || symbols::IGNORED.contains(&name)
            || crate::cite::is_citation(name)
            || crate::misc::is_acronym(name)
            || name.strip_prefix("text").is_some_and(|l| crate::lang::polyglossia_to_bcp47(l, "").is_some())
    }
}
