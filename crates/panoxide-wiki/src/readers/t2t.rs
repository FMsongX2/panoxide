//! Reads txt2tags markup.

use super::common::builder::{self, plain, row, Inlines};
use super::common::chars::is_alnum;
use super::common::headings::HeadingIds;
use super::common::with_deep_stack;
use panoxide_core::ast::*;
use panoxide_core::builder::simple_cell;
use panoxide_core::time::{civil, timestamp};
use panoxide_core::uri::{escape_uri, scan_email};
use panoxide_core::{Env, Input, ReaderOptions, Result};
use std::time::UNIX_EPOCH;

/// Reads `t2t`.
pub fn read_t2t(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = input.text().replace('\r', "");
    let macros = Macros::new(env);
    with_deep_stack(|| {
        let mut r = Reader { opts, ids: HeadingIds::default(), macros };
        let mut lines: Vec<&str> = text.lines().collect();
        lines.push("");
        Ok(Pandoc::new(Meta::new(), r.blocks(&lines)))
    })
}

/// Values of the macros that start with `%%`.
struct Macros {
    date: String,
    mtime: String,
    infile: String,
    outfile: String,
}

/// Year, month and day in the local time zone.
#[cfg(unix)]
fn local_date(t: i64) -> (i64, u32, u32) {
    let time = t as libc::time_t;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both pointers are valid, and a zeroed `tm` is a valid value.
    let tm = unsafe {
        if libc::localtime_r(&time, tm.as_mut_ptr()).is_null() {
            return utc_date(t);
        }
        tm.assume_init()
    };
    (i64::from(tm.tm_year) + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32)
}

#[cfg(not(unix))]
fn local_date(t: i64) -> (i64, u32, u32) {
    utc_date(t)
}

fn utc_date(t: i64) -> (i64, u32, u32) {
    let (y, m, d, ..) = civil(t);
    (y, m, d)
}

impl Macros {
    fn new(env: &Env) -> Self {
        let modified = |f: &String| std::fs::metadata(f).and_then(|m| m.modified()).ok();
        let mtime = env.input_files.iter().filter(|f| *f != "-").filter_map(modified).max();
        let mtime = mtime.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| {
            let (_, _, _, h, m, s) = civil(d.as_secs() as i64);
            format!("{h:02}:{m:02}:{s:02}")
        });
        let (y, m, d) = local_date(timestamp());
        Macros {
            date: format!("{y:04}-{m:02}-{d:02}"),
            // Files of a sandbox have no history.
            mtime: mtime.unwrap_or_else(|| if env.sandbox.is_some() { "00:00:00" } else { "" }.into()),
            infile: if env.input_files.is_empty() { "-".into() } else { env.input_files.join(", ") },
            outfile: env.output_file.clone().unwrap_or_default(),
        }
    }

    /// The value and the length of the macro at the start of `s`.
    fn expand(&self, s: &str) -> Option<(&str, usize)> {
        let r = s.strip_prefix("%%")?;
        let n = r.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(r.len());
        let value = match &r[..n] {
            "date" => &self.date,
            "mtime" => &self.mtime,
            "infile" => &self.infile,
            "outfile" => &self.outfile,
            other => {
                let known = ["date", "mtime", "infile", "outfile"].iter().any(|k| k.eq_ignore_ascii_case(other));
                known.then_some("")?
            }
        };
        let mut end = 2 + n;
        // A date format is accepted but has no effect.
        if let Some(format) = s[end..].strip_prefix('(') {
            end += format.find([')', '\n']).filter(|i| *i > 0 && format[*i..].starts_with(')'))? + 2;
        }
        s[end..].chars().next().is_none_or(is_break).then_some((value, end))
    }
}

/// Whether a word ends before `c`.
fn is_break(c: char) -> bool {
    " \n%*+-/:;_|".contains(c)
}

fn is_blank(l: &str) -> bool {
    l.trim().is_empty()
}

fn is_rule(l: &str) -> bool {
    let l = l.trim_start_matches(' ').trim_end();
    l.len() >= 20 && l.bytes().all(|b| matches!(b, b'-' | b'_' | b'='))
}

/// Level, title and label of a heading.
fn heading(l: &str) -> Option<(usize, &str, &str)> {
    let l = l.trim_start_matches(' ').trim_end();
    let mark = l.chars().next().filter(|c| matches!(c, '=' | '+'))?;
    let level = l.len() - l.trim_start_matches(mark).len();
    let end = level + l[level..].find(mark)?;
    let rest = l[end..].trim_start_matches(mark);
    if level > 5 || l.len() - rest.len() != end + level {
        return None;
    }
    let label = if rest.is_empty() {
        ""
    } else {
        let label = rest.strip_prefix('[')?.strip_suffix(']')?;
        Some(label).filter(|l| !l.is_empty() && l.chars().all(|c| is_alnum(c) || c == '_' || c == '-'))?
    };
    Some((level, l[level..end].trim(), label))
}

fn indent(l: &str) -> usize {
    l.len() - l.trim_start_matches(' ').len()
}

/// The indentation and marker of a list item.
fn list_marker(l: &str) -> Option<(usize, char)> {
    let r = l.trim_start_matches(' ');
    let mark = r.chars().next().filter(|c| matches!(c, '-' | '+' | ':'))?;
    let after = r[1..].strip_prefix(' ')?;
    (!after.starts_with([' ', '\t'])).then_some((l.len() - r.len(), mark))
}

/// The delimiter of literal text at the start of a line.
fn literal_mark(l: &str) -> Option<&'static str> {
    let mark = ["```", "\"\"\"", "'''"].into_iter().find(|m| l.starts_with(m))?;
    (is_blank(&l[3..]) || l[3..].starts_with(' ')).then_some(mark)
}

fn is_literal_end(l: &str, mark: &str) -> bool {
    l.strip_prefix(mark).is_some_and(is_blank)
}

struct TableRow {
    head: bool,
    cells: Vec<(Alignment, Vec<Inline>)>,
}

struct Reader<'a> {
    opts: &'a ReaderOptions,
    ids: HeadingIds,
    macros: Macros,
}

impl Reader<'_> {
    fn blocks(&mut self, lines: &[&str]) -> Vec<Block> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            let l = lines[i];
            if is_blank(l) {
                i += 1;
            } else if self.is_comment(l) {
                let area = is_literal_end(l, "%%%");
                i += 1;
                if area {
                    while i < lines.len() && !is_literal_end(lines[i], "%%%") {
                        i += 1;
                    }
                    i += 1;
                }
            } else {
                i += self.block(&lines[i..], &mut out);
            }
        }
        out
    }

    /// Parses the block at the start of `lines`; returns its number of lines.
    fn block(&mut self, lines: &[&str], out: &mut Vec<Block>) -> usize {
        let l = lines[0];
        if is_rule(l) {
            out.push(Block::HorizontalRule);
            return 1;
        }
        if let Some((level, title, label)) = heading(l) {
            let mut content = Inlines::new();
            content.push_text(title);
            let a = Attr(label.to_string(), Vec::new(), Vec::new());
            out.push(self.ids.heading(self.opts, level as i64, a, content.0));
            return 1;
        }
        if let Some(mark) = literal_mark(l) {
            let (text, n) = literal(lines, mark);
            out.push(match mark {
                "```" => Block::CodeBlock(Attr::empty(), text),
                "'''" => Block::RawBlock("html".into(), text),
                _ => Block::Para(vec![Inline::Str(text)]),
            });
            return n;
        }
        if l.starts_with('\t') {
            let mut inner: Vec<&str> = lines.iter().map_while(|l| l.strip_prefix('\t')).map(|l| l.trim_start_matches(' ')).collect();
            let n = inner.len();
            inner.push("");
            let blocks = self.blocks(&inner);
            out.push(Block::BlockQuote(blocks));
            return n;
        }
        if let Some((indent, mark)) = list_marker(l) {
            return self.list(lines, indent, mark, out);
        }
        if let Some(n) = self.table(lines, out) {
            return n;
        }
        self.paragraph(lines, out)
    }

    fn is_comment(&self, l: &str) -> bool {
        l.starts_with('%') && self.macros.expand(l).is_none()
    }

    fn paragraph(&mut self, lines: &[&str], out: &mut Vec<Block>) -> usize {
        let mut text = lines[0].to_string();
        let mut i = 1;
        let mut tight = false;
        loop {
            if i >= lines.len() {
                tight = true;
                break;
            }
            if self.is_comment(lines[i]) {
                while i < lines.len() && (self.is_comment(lines[i]) || is_blank(lines[i])) {
                    i += 1;
                }
                if i >= lines.len() {
                    tight = true;
                    break;
                }
            } else if is_blank(lines[i]) {
                break;
            } else if self.starts_block(&lines[i..]) {
                tight = list_marker(lines[i]).is_some_and(|(_, m)| m != ':');
                break;
            }
            text.push('\n');
            text.push_str(lines[i]);
            i += 1;
        }
        let ils = self.inlines(&text).trimmed();
        if !ils.is_empty() {
            out.push(if tight { Block::Plain(ils.0) } else { Block::Para(ils.0) });
        }
        i
    }

    fn starts_block(&self, lines: &[&str]) -> bool {
        let l = lines[0];
        is_rule(l)
            || heading(l).is_some()
            || literal_mark(l).is_some()
            || l.starts_with('\t')
            || list_marker(l).is_some()
            || self.table(lines, &mut Vec::new()).is_some()
    }

    /// The lines of a list item without their indentation, and their number.
    fn item<'l>(&self, lines: &[&'l str], indent: usize) -> (Vec<&'l str>, usize) {
        let mut out = vec![&lines[0][indent + 2..]];
        let mut i = 1;
        while i < lines.len() {
            let blank = is_blank(lines[i]);
            let next = if blank { i + 1 } else { i };
            let goes_on = lines.get(next).is_some_and(|l| self::indent(l) >= indent + 2 && !is_blank(l));
            if !goes_on {
                break;
            }
            if blank {
                out.push("");
            }
            out.push(&lines[next][indent + 2..]);
            i = next + 1;
        }
        (out, i)
    }

    fn list(&mut self, lines: &[&str], indent: usize, mark: char, out: &mut Vec<Block>) -> usize {
        let mut items = Vec::new();
        let mut terms = Vec::new();
        let mut i = 0;
        let mut indent = indent;
        loop {
            let (mut inner, n) = self.item(&lines[i..], indent);
            i += n;
            let blank = lines.get(i).is_some_and(|l| is_blank(l));
            let next = if blank { i + 1 } else { i };
            let next_item = lines.get(next).and_then(|l| list_marker(l)).filter(|(_, m)| *m == mark);
            if blank && (next_item.is_some() || lines[i..].iter().all(|l| is_blank(l))) {
                inner.push("");
            }
            if mark == ':' {
                terms.push(self.inlines(inner[0]).trimmed().0);
                inner.remove(0);
            }
            items.push(self.blocks(&inner));
            let Some((n, _)) = next_item else { break };
            i = next;
            indent = n;
        }
        if mark == ':' {
            if let Some([Block::Para(ils)]) = items.last_mut().map(Vec::as_mut_slice) {
                let ils = std::mem::take(ils);
                items.pop();
                items.push(vec![Block::Plain(ils)]);
            }
            let items = terms.into_iter().zip(items).map(|(t, d)| (t, vec![d])).collect();
            out.push(Block::DefinitionList(items));
            return i;
        }
        compact(&mut items);
        out.push(if mark == '-' {
            Block::BulletList(items)
        } else {
            let attrs = ListAttributes(1, ListNumberStyle::DefaultStyle, ListNumberDelim::DefaultDelim);
            Block::OrderedList(attrs, items)
        });
        i
    }

    fn table(&self, lines: &[&str], out: &mut Vec<Block>) -> Option<usize> {
        let mut head = None;
        let mut rows = Vec::new();
        let mut i = 0;
        while let Some(l) = lines.get(i) {
            if self.is_comment(l) && i > 0 {
                i += 1;
                continue;
            }
            match self.table_row(l) {
                Some(r) if !r.head => rows.push(r.cells),
                Some(r) if i == 0 => head = Some(r.cells),
                _ => break,
            }
            i += 1;
        }
        if rows.is_empty() {
            return None;
        }
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        let specs = (0..width)
            .map(|c| {
                let mut aligns = rows.iter().filter_map(|r| r.get(c)).map(|c| c.0);
                let first = aligns.next().unwrap_or(Alignment::AlignDefault);
                let align = if aligns.all(|a| a == first) { first } else { Alignment::AlignDefault };
                ColSpec(align, ColWidth::ColWidthDefault)
            })
            .collect();
        let to_row = |cells: Vec<(Alignment, Vec<Inline>)>| {
            let mut cells: Vec<Cell> = cells.into_iter().map(|c| simple_cell(plain(c.1))).collect();
            cells.resize(width, simple_cell(Vec::new()));
            row(cells)
        };
        let head = head.map(to_row).into_iter().collect();
        out.push(builder::simple_table(specs, head, rows.into_iter().map(to_row).collect()));
        Some(i)
    }

    fn table_row(&self, l: &str) -> Option<TableRow> {
        let r = l.trim_start_matches(' ').strip_prefix('|')?;
        let head = r.starts_with('|');
        let mut rest = if head { &r[1..] } else { r };
        if !rest.is_empty() && !rest.starts_with(' ') {
            return None;
        }
        let mut cells = Vec::new();
        while !rest.is_empty() {
            let left = indent(rest);
            let mut p = InlineParser { s: rest, pos: left, mark: "", macros: &self.macros };
            let content = if cell_end(rest).is_some() { Inlines::new() } else { p.inlines(true).trimmed() };
            let end = if content.is_empty() { 0 } else { p.pos };
            let right = indent(&rest[end..]);
            let align = match left.cmp(&right) {
                _ if content.is_empty() => Alignment::AlignCenter,
                std::cmp::Ordering::Less => Alignment::AlignLeft,
                std::cmp::Ordering::Equal => Alignment::AlignCenter,
                std::cmp::Ordering::Greater => Alignment::AlignRight,
            };
            cells.push((align, content.0));
            rest = &rest[end + cell_end(&rest[end..])?..];
        }
        Some(TableRow { head, cells })
    }

    fn inlines(&self, s: &str) -> Inlines {
        InlineParser { s, pos: 0, mark: "", macros: &self.macros }.inlines(false)
    }
}

/// Length of the spaces and bars at the end of a table cell if `s` is there.
fn cell_end(s: &str) -> Option<usize> {
    let n = indent(s);
    let r = &s[n..];
    if r.is_empty() {
        return Some(n);
    }
    let bars = r.len() - r.trim_start_matches('|').len();
    let ok = n > 0 && bars > 0 && (r.len() == bars || r[bars..].starts_with(' '));
    ok.then_some(n + bars)
}

/// The text of a literal block and its number of lines.
fn literal(lines: &[&str], mark: &str) -> (String, usize) {
    if !is_blank(&lines[0][3..]) {
        return (format!("{}\n", &lines[0][4..]), 1);
    }
    let end = lines[1..].iter().position(|l| is_literal_end(l, mark)).map_or(lines.len(), |n| n + 1);
    let mut text = String::new();
    for l in &lines[1..end] {
        text.push_str(l);
        text.push('\n');
    }
    (text, (end + 1).min(lines.len()))
}

/// Makes the paragraphs of a list consistent: a list with loose items has only
/// paragraphs, unless the end of the last item is the only one.
fn compact(items: &mut [Vec<Block>]) {
    let count = items.iter().flatten().filter(|b| matches!(b, Block::Para(_))).count();
    if count == 1 {
        if let Some(b @ Block::Para(_)) = items.last_mut().and_then(|i| i.last_mut()) {
            let Block::Para(ils) = std::mem::replace(b, Block::HorizontalRule) else { return };
            *b = Block::Plain(ils);
            return;
        }
    }
    if count > 0 {
        for b in items.iter_mut().flatten() {
            if let Block::Plain(ils) = b {
                *b = Block::Para(std::mem::take(ils));
            }
        }
    }
}

struct InlineParser<'a> {
    s: &'a str,
    pos: usize,
    /// Mark around the text, which cannot be nested.
    mark: &'static str,
    macros: &'a Macros,
}

impl<'a> InlineParser<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.pos..]
    }

    fn inlines(&mut self, in_cell: bool) -> Inlines {
        let mut out = Inlines::new();
        while let Some(c) = self.rest().chars().next() {
            if in_cell && c == ' ' && (cell_end(self.rest()).is_some() || self.rest().trim_start().starts_with('|')) {
                // A bar has to be followed by a space too.
                break;
            }
            if matches!(c, ' ' | '\t' | '\n') {
                let r = self.rest();
                let n = r.find(|c: char| !c.is_whitespace()).unwrap_or(r.len());
                out.push(if r[..n].contains('\n') { Inline::SoftBreak } else { Inline::Space });
                self.pos += n;
                continue;
            }
            self.inline(c, &mut out);
        }
        out
    }

    fn inline(&mut self, c: char, out: &mut Inlines) {
        let rest = self.rest();
        if let Some((value, n)) = self.macros.expand(rest) {
            self.pos += n;
            if value.is_empty() && rest.starts_with("%%") && !rest[2..].starts_with(|c: char| c.is_ascii_lowercase()) {
                return;
            }
            out.push(Inline::Str(value.to_string()));
            return;
        }
        let nested = |s: &str, mark| InlineParser { s, pos: 0, mark, macros: self.macros }.inlines(false).0;
        let raw = |mark| enclosed(rest, mark).filter(|_| mark != self.mark);
        let found = match c {
            '`' => raw("``").map(|s| (builder::code(s), s.len() + 4)),
            '\'' => raw("''").map(|s| (Inline::RawInline("html".into(), s.to_string()), s.len() + 4)),
            '"' => {
                if let Some(s) = raw("\"\"") {
                    self.pos += s.len() + 4;
                    return out.push_text(s);
                }
                None
            }
            '*' => raw("**").map(|s| (Inline::Strong(nested(s, "**")), s.len() + 4)),
            '/' => raw("//").map(|s| (Inline::Emph(nested(s, "//")), s.len() + 4)),
            '_' => raw("__").map(|s| (Inline::Underline(nested(s, "__")), s.len() + 4)),
            '-' => raw("--").map(|s| (Inline::Strikeout(nested(s, "--")), s.len() + 4)),
            '[' => bracket(rest),
            _ => None,
        };
        let found = found.or_else(|| {
            let n = address(rest)?;
            let label = Inlines::str(escape_uri(&rest[..n])).0;
            Some((builder::link(label, &rest[..n], ""), n))
        });
        let found = found.or_else(|| {
            let n = email(rest)?;
            let label = Inlines::str(escape_uri(&format!("mailto:{}", &rest[..n]))).0;
            Some((builder::link(label, &rest[..n], ""), n))
        });
        if let Some((i, n)) = found {
            self.pos += n;
            out.push(i);
            return;
        }
        let first = c.len_utf8();
        let n = if is_break(c) { first } else { first + rest[first..].find(is_break).unwrap_or(rest.len() - first) };
        self.pos += n;
        out.push_str(&rest[..n]);
    }
}

/// The text between two marks on one line. Marks repeated at the end belong
/// to the text.
fn enclosed<'a>(s: &'a str, mark: &str) -> Option<&'a str> {
    let r = s.strip_prefix(mark)?;
    if r.starts_with(char::is_whitespace) {
        return None;
    }
    let line = r.split('\n').next()?;
    let c = mark.chars().next()?;
    let start = line.len() - line.trim_start_matches(c).len();
    let mut from = start.max(line.chars().next()?.len_utf8());
    loop {
        let Some(at) = line.get(from..).and_then(|l| l.find(mark)).map(|n| from + n) else {
            return (start > 2).then(|| &line[..start - 2]);
        };
        let run = line[at..].len() - line[at..].trim_start_matches(c).len();
        if !line[..at].ends_with(char::is_whitespace) {
            return Some(&line[..at + run - 2]);
        }
        // The first marks of a longer run can be text.
        if run > 2 {
            return Some(&line[..at + run - 2]);
        }
        from = at + run;
    }
}

/// `[image]`, `[label target]` or `[[image] target]`
fn bracket(s: &str) -> Option<(Inline, usize)> {
    let image = |s: &str| {
        let r = s.strip_prefix('[')?;
        let src = &r[..r.find(']')?];
        let ok = !src.contains(char::is_whitespace)
            && [".jpg", ".jpeg", ".gif", ".png", ".eps", ".bmp"].iter().any(|e| src.ends_with(e) && src.len() > e.len());
        ok.then(|| (builder::image(Vec::new(), src, ""), src.len() + 2))
    };
    let r = s.strip_prefix('[')?;
    if let Some((i, n)) = image(r) {
        if r[n..].starts_with(' ') {
            let after = r[n..].trim_start_matches(' ');
            let url = &after[..after.find(']').unwrap_or(after.len())];
            if after[url.len()..].starts_with(']') && !url.contains(' ') {
                return Some((builder::link(vec![i], url, ""), s.len() - after.len() + url.len() + 1));
            }
        }
    }
    if let Some(found) = image(s) {
        return Some(found);
    }
    let inner = &r[..r.find(']')?];
    let (label, url) = inner.rsplit_once(' ')?;
    if url.is_empty() || label.is_empty() || label.starts_with(' ') {
        return None;
    }
    Some((builder::link(Inlines::text(label), url, ""), inner.len() + 2))
}

/// Length of the web address at the start of `s`.
fn address(s: &str) -> Option<usize> {
    let mut end = 0;
    let scheme = ["https://", "http://", "ftp://", "telnet://", "gopher://", "wais://"].iter().find(|p| s.starts_with(**p));
    if let Some(p) = scheme {
        end = p.len();
        let r = &s[end..];
        let user = r.find(|c: char| !(is_alnum(c) || "._-".contains(c))).unwrap_or(r.len());
        if user > 0 && r[user..].starts_with(':') {
            let password = &r[user..r.find(char::is_whitespace).unwrap_or(r.len())];
            let host = password.find('@').map(|n| end + user + n + 1);
            if let Some(host) = host.filter(|h| s[*h..].starts_with(is_path)) {
                end = host;
            }
        }
    } else {
        let lower = s.get(..5).map(str::to_ascii_lowercase)?;
        let p = ["www.", "www2.", "www3.", "ftp."].iter().find(|p| lower.starts_with(**p))?;
        end += p.len();
    }
    let part = |end: usize, ok: fn(char) -> bool| s[end..].find(|c| !ok(c)).unwrap_or(s.len() - end);
    let n = part(end, is_path);
    if n == 0 {
        return None;
    }
    end += n;
    if s[end..].starts_with('?') {
        let n = part(end + 1, is_form);
        if n == 0 {
            return None;
        }
        end += 1 + n;
    }
    if s[end..].starts_with('#') {
        end += 1 + part(end + 1, |c| is_alnum(c) || "%._".contains(c));
    }
    Some(end)
}

fn is_path(c: char) -> bool {
    is_alnum(c) || "$%&+,-./:=@_~".contains(c)
}

fn is_form(c: char) -> bool {
    is_path(c) || c == '*' || c == ';'
}

/// Length of the e-mail address at the start of `s`, with form data.
fn email(s: &str) -> Option<usize> {
    let (n, _) = scan_email(s)?;
    let Some(form) = s[n..].strip_prefix('?') else { return Some(n) };
    let key = form.find(|c| !is_alnum(c)).filter(|k| *k > 0)?;
    let value = form[key..].strip_prefix('=')?;
    let len = value.find(|c| !is_form(c)).unwrap_or(value.len());
    let text = value[..len].trim_end_matches(|c| !is_alnum(c));
    if text.is_empty() || value[text.len()..len].contains('&') {
        return None;
    }
    Some(n + 1 + key + 1 + text.len())
}
