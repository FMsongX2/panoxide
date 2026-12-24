//! Directives and substitution definitions.

use super::block::{body, continues, dedent, indent, is_blank, pad_tabs, skip_blank, unpad};
use super::{date, list, normalize_name, Reader, Role, Substitution, DEFAULT_ROLE, MAX_DEPTH};
use panoxide_core::ast::*;
use panoxide_core::image::Dimension;
use panoxide_core::uri::escape_uri;
use panoxide_core::{builder, resource, Error};
use std::path::Path;
use std::rc::Rc;

/// `.. name:: argument`, options as a field list, and indented contents.
pub(super) struct Directive<'t> {
    name: String,
    /// The text before the options, without indentation.
    pub(super) argument: String,
    argument_lines: Vec<&'t str>,
    /// The argument starts on the line after the name.
    starts_below: bool,
    fields: Vec<(&'t str, String)>,
    pub(super) body: Vec<&'t str>,
}

impl Directive<'_> {
    pub(super) fn field(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|f| f.0 == name).map(|f| f.1.as_str())
    }

    fn words(&self, name: &str) -> impl Iterator<Item = String> + '_ {
        self.field(name).unwrap_or("").split_whitespace().map(String::from)
    }

    /// Identifier and classes from the options `name` and `class`; the other
    /// options become attributes, except those in `omit`.
    fn attr(&self, mut classes: Vec<String>, omit: &[&str]) -> Attr {
        classes.extend(self.words("class"));
        let rest = self.fields.iter().filter(|f| !matches!(f.0, "name" | "class") && !omit.contains(&f.0));
        let rest = rest.map(|(k, v)| (k.to_string(), v.clone())).collect();
        Attr(self.field("name").unwrap_or("").into(), classes, rest)
    }
}

impl Reader<'_> {
    /// Reads the directive whose name starts at `rest`, a part of line `i`.
    pub(super) fn directive(&mut self, rest: &str, lines: &[&str], i: usize) -> Option<(Vec<Block>, usize)> {
        let (d, next) = parse(rest, lines, i)?;
        if d.name == "class" && d.body.is_empty() {
            return self.class_of_next(&d, lines, next);
        }
        let last = lines[i..next].iter().rfind(|l| !is_blank(l)).unwrap_or(&lines[i]);
        Some((self.run(&d, None, last), next))
    }

    /// `|name| directive:: ...`
    pub(super) fn substitution(&mut self, rest: &str, lines: &[&str], i: usize) -> Option<(Vec<Block>, usize)> {
        let rest = &rest[1..];
        let end = rest.match_indices('|').map(|m| m.0).find(|&n| !continues(&rest[..n]))?;
        let (name, rest) = (&rest[..end], &rest[end + 1..]);
        if name.is_empty() || name.starts_with(' ') || indent(rest) == 0 {
            return None;
        }
        let (d, next) = parse(rest.trim_start(), lines, i)?;
        let mut blocks = self.run(&d, Some(name), lines[i]);
        let value = match blocks.as_mut_slice() {
            [Block::Para(content)] => Substitution::Inlines(std::mem::take(content)),
            _ => Substitution::Blocks(blocks),
        };
        self.substitutions.insert(normalize_name(name), value);
        Some((Vec::new(), next))
    }

    /// `class` without contents applies to the next block.
    fn class_of_next(&mut self, d: &Directive, lines: &[&str], i: usize) -> Option<(Vec<Block>, usize)> {
        let start = skip_blank(lines, i);
        if start >= lines.len() {
            return Some((Vec::new(), i));
        }
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.fail(Error::not_implemented("reStructuredText nested this deeply"));
            return None;
        }
        let (mut blocks, next) = self.block(lines, start);
        self.depth -= 1;
        let attr = d.attr(d.argument.split_whitespace().map(String::from).collect(), &[]);
        if let [Block::Header(_, old, _)] = blocks.as_mut_slice() {
            old.1.extend(attr.1);
            old.2.extend(attr.2);
            return Some((blocks, next));
        }
        Some((vec![Block::Div(attr, blocks)], next))
    }

    /// Blocks produced by a directive. `name` is the name of the substitution
    /// being defined and `line` the last line of the directive.
    fn run(&mut self, d: &Directive, name: Option<&str>, line: &str) -> Vec<Block> {
        let para = |content| vec![Block::Para(content)];
        match d.name.as_str() {
            "table" => self.table_directive(d),
            "list-table" => self.list_table(d),
            "csv-table" => self.csv_table(d),
            "line-block" => {
                vec![Block::LineBlock(d.body.iter().map(|l| self.inlines(l)).collect())]
            }
            "raw" => vec![self.raw(d)],
            "include" => self.include(d, line),
            "role" => {
                self.define_role(d);
                Vec::new()
            }
            "default-role" => {
                let role = d.argument.trim();
                self.default_role = if role.is_empty() { DEFAULT_ROLE } else { role }.into();
                Vec::new()
            }
            "highlight" => {
                let language = d.argument.trim();
                self.highlight_language = (!language.is_empty()).then(|| language.into());
                Vec::new()
            }
            "container" => {
                let mut attr = d.attr(Vec::new(), &[]);
                attr.1 = std::iter::once("container").chain(d.argument.split_whitespace()).map(String::from).collect();
                attr.1.extend(d.words("class"));
                attr.2.clear();
                vec![Block::Div(attr, self.blocks(&d.body))]
            }
            "class" => {
                let attr = d.attr(d.argument.split_whitespace().map(String::from).collect(), &[]);
                vec![Block::Div(attr, self.blocks(&d.body))]
            }
            "replace" => para(self.inlines(&d.argument)),
            "date" => {
                let format = if d.argument.is_empty() { "%Y-%m-%d" } else { &d.argument };
                para(builder::text(&date::format_time(panoxide_core::time::timestamp(), format)))
            }
            "unicode" => {
                let lines: Vec<&str> = d.argument_lines.iter().map(|l| l.split("..").next().unwrap_or("")).collect();
                para(self.inlines(&unicode(&lines.join("\n"))))
            }
            "compound" => self.blocks(&d.body),
            "pull-quote" | "epigraph" | "highlights" => vec![Block::BlockQuote(self.blocks(&d.body))],
            "rubric" => para(vec![Inline::Strong(self.inlines(&d.argument))]),
            "attention" | "caution" | "danger" | "error" | "hint" | "important" | "note" | "tip" | "warning" => {
                let mut title = d.name.clone();
                title[..1].make_ascii_uppercase();
                let title = Block::Para(vec![Inline::Str(title)]);
                let mut content = vec![Block::Div(Attr(String::new(), vec!["title".into()], vec![]), vec![title])];
                content.extend(self.all_content(d));
                vec![Block::Div(d.attr(vec![d.name.clone()], &[]), content)]
            }
            "sidebar" => {
                let title = match d.field("subtitle") {
                    Some(sub) => format!("{}: {sub}", d.argument),
                    None => d.argument.clone(),
                };
                vec![self.titled(d, &title)]
            }
            "topic" => vec![self.titled(d, &d.argument)],
            "code" | "code-block" | "sourcecode" => vec![code_block(d)],
            "aafig" => vec![Block::CodeBlock(d.attr(vec!["aafig".into()], &[]), unpad(d.body.join("\n")))],
            "math" => para(display_math(d)),
            "figure" => vec![self.figure(d)],
            "image" => {
                let alt = match (d.field("alt"), name) {
                    (Some(alt), _) => vec![Inline::Str(alt.into())],
                    (None, Some(name)) => self.inlines(name),
                    (None, None) => vec![Inline::Str("image".into())],
                };
                let mut attr = image_attr(d);
                let align = d.field("align").map(|a| format!("align-{}", a.trim())).unwrap_or_default();
                let more = format!("{}{align}", d.field("class").unwrap_or(""));
                attr.1.extend(more.split_whitespace().map(String::from));
                let target = Target(escape_uri(&d.argument).into_owned(), String::new());
                let image = Inline::Image(attr, alt, target);
                para(vec![match d.field("target") {
                    Some(url) => {
                        let target = Target(escape_uri(url.trim()).into_owned(), String::new());
                        Inline::Link(Attr::empty(), vec![image], target)
                    }
                    None => image,
                }])
            }
            "bibliography" => vec![Block::Div(Attr("refs".into(), vec![], vec![]), vec![])],
            _ => vec![Block::Div(d.attr(vec![d.name.clone()], &[]), self.all_content(d))],
        }
    }

    /// The argument and, after a blank line, the contents.
    fn all_content(&mut self, d: &Directive) -> Vec<Block> {
        if d.argument_lines.is_empty() {
            return self.blocks(&d.body);
        }
        let mut lines = Vec::new();
        if d.starts_below {
            lines.push("");
        }
        lines.extend(&d.argument_lines);
        lines.push("");
        lines.extend(&d.body);
        self.blocks_after_marker(&lines)
    }

    fn titled(&mut self, d: &Directive, title: &str) -> Block {
        let mut content = vec![Block::Para(vec![Inline::Strong(self.inlines(title))])];
        content.extend(self.blocks(&d.body));
        Block::Div(d.attr(vec![d.name.clone()], &[]), content)
    }

    fn figure(&mut self, d: &Directive) -> Block {
        let start = skip_blank(&d.body, 0);
        let end = (start..d.body.len()).find(|&j| is_blank(d.body[j])).unwrap_or(d.body.len());
        let caption = self.inlines(&d.body[start..end].join("\n"));
        let legend = self.blocks(&d.body[end..]);
        let alt = match d.field("alt") {
            Some(alt) => builder::text(alt),
            None => caption.clone(),
        };
        let target = Target(escape_uri(&d.argument).into_owned(), String::new());
        let image = Inline::Image(image_attr(d), alt, target);
        let mut blocks = Vec::new();
        if start < end {
            blocks.push(Block::Plain(caption));
            blocks.extend(legend);
        }
        let align = d.field("align").map(|a| format!("align-{}", a.trim())).unwrap_or_default();
        let more = format!("{}{align}", d.field("class").unwrap_or(""));
        let classes = d.words("figclass").chain(more.split_whitespace().map(String::from)).collect();
        Block::Figure(Attr(String::new(), classes, vec![]), Caption(None, blocks), vec![Block::Plain(vec![image])])
    }

    fn raw(&mut self, d: &Directive) -> Block {
        let text = match (d.field("file"), d.field("url")) {
            (Some(src), _) | (None, Some(src)) => {
                self.fetch(src.trim()).map(|t| t.trim_end_matches('\n').to_string()).unwrap_or_default()
            }
            _ => unpad(d.body.join("\n")),
        };
        Block::RawBlock(d.argument.clone(), text)
    }

    /// `.. role:: name(base)`
    fn define_role(&mut self, d: &Directive) {
        let Some(spec) = d.argument.split_whitespace().next() else { return };
        let (name, base) = match spec.split_once('(') {
            Some((name, base)) => (name, base.strip_suffix(')').map(String::from)),
            None => (spec, None),
        };
        let mut classes: Vec<String> = match d.field("class") {
            Some(c) => c.split_whitespace().map(String::from).collect(),
            None => vec![name.to_string()],
        };
        let language = d.field("language").filter(|_| base.is_some()).map(|l| l.trim().to_string());
        if let Some(l) = language.filter(|l| !classes.contains(l)) {
            classes.push(l);
        }
        let format = d.field("format").map(|f| f.trim().to_string());
        self.roles.insert(name.to_string(), Role { base, format, classes });
    }

    /// Contents of a file or URL named in the document.
    pub(super) fn fetch(&mut self, src: &str) -> Result<String, Error> {
        let (bytes, _) = resource::fetch(src, self.env)?;
        Ok(String::from_utf8_lossy(&bytes).replace('\r', ""))
    }

    fn include(&mut self, d: &Directive, line: &str) -> Vec<Block> {
        let name = d.argument.trim();
        if name.is_empty() {
            return Vec::new();
        }
        // Relative to the file that contains the directive, as that one was named.
        let path = Path::new(self.source_name()).parent().unwrap_or(Path::new("")).join(name);
        let path = path.to_string_lossy().into_owned();
        let position = self.position(self.offset_of(line));
        if self.includes.iter().any(|i| i.0 == name) {
            let position = position.replacen(" line ", "\" (line ", 1).replace(" column 1", ", column 1)");
            self.fail(Error::Parse(format!("Include file loop at \"{position}")));
            return Vec::new();
        }
        let bytes = self.env.read_file(&path).unwrap_or_else(|_| {
            self.env.warn(format!("Could not load include file {name} at {position}"));
            Vec::new()
        });
        let text = String::from_utf8_lossy(&bytes).replace('\r', "");
        let text = select_lines(d, &text);
        if d.field("code").is_some() || d.field("literal").is_some() {
            return vec![included_code(d, text)];
        }
        let text = if text.contains('\t') { pad_tabs(&text, self.tab_stop) } else { text };
        let text: Rc<str> = text.into();
        self.includes.push((name.to_string(), text.clone()));
        let lines: Vec<&str> = text.lines().collect();
        let blocks = self.blocks_after_marker(&lines);
        self.includes.pop();
        blocks
    }
}

/// Reads name, argument, options and contents of a directive.
fn parse<'t>(rest: &str, lines: &[&'t str], i: usize) -> Option<(Directive<'t>, usize)> {
    let n = rest.find(|c: char| !(c.is_alphabetic() || c == '-'))?;
    let first = rest[n..].strip_prefix("::").filter(|_| n > 0)?;
    let name = rest[..n].to_lowercase();
    // The rest of the line as a part of the input.
    let first = lines[i][lines[i].len() - first.len()..].trim();
    let mut argument_lines = Vec::new();
    let starts_below = first.is_empty();
    if !starts_below {
        argument_lines.push(first);
    }
    let mut at = i + 1;
    let is_more = |l: &&&str| indent(l) > 0 && !is_blank(l) && list::field(&[l.trim_start()], 0).is_none();
    while let Some(line) = lines.get(at).filter(is_more) {
        argument_lines.push(line.trim());
        at += 1;
    }
    let mut fields = Vec::new();
    let base = lines.get(at).map_or(0, |l| indent(l));
    while let Some(line) = lines.get(at).filter(|l| base > 0 && indent(l) > 0) {
        let Some((name, mut value, _)) = list::field(&[dedent(line, usize::MAX)], 0) else { break };
        at += 1;
        // Everything indented belongs to a value that continues on the next line.
        if lines.get(at).is_some_and(|l| indent(l) > base && !is_blank(l)) {
            let (more, next) = body(lines, at);
            value.extend(more);
            at = next;
        }
        fields.push((name, value.join("\n").trim().to_string()));
    }
    let mut content = Vec::new();
    // Raw text read from a file has no contents.
    let external = name == "raw" && fields.iter().any(|f| matches!(f.0, "file" | "url"));
    if !external && lines.get(at).is_some_and(|l| is_blank(l)) {
        let (inner, next) = body(lines, skip_blank(lines, at));
        if !inner.is_empty() {
            content = inner;
            at = next;
        }
    }
    let argument = argument_lines.join("\n");
    Some((Directive { name, argument, argument_lines, starts_below, fields, body: content }, at))
}

fn code_block(d: &Directive) -> Block {
    let mut classes: Vec<String> = Vec::new();
    if !d.argument.is_empty() {
        classes.push(d.argument.clone());
    }
    let numbers = d.field("number-lines");
    if numbers.is_some() {
        classes.push("numberLines".into());
    }
    let mut attr = d.attr(classes, &["number-lines"]);
    if let Some(start) = numbers.filter(|n| !n.is_empty()) {
        attr.2.push(("startFrom".into(), start.into()));
    }
    Block::CodeBlock(attr, unpad(d.body.join("\n")))
}

/// A file included with the option `code` or `literal`. Option values keep
/// the line breaks that pandoc leaves at their end.
fn included_code(d: &Directive, text: String) -> Block {
    let mut attr = d.attr(Vec::new(), &["number-lines"]);
    for (_, v) in attr.2.iter_mut().filter(|(_, v)| !v.is_empty()) {
        v.push_str("\n\n");
    }
    let mut classes: Vec<String> = d.words("code").collect();
    if let Some(start) = d.field("number-lines") {
        classes.push("numberLines".into());
        if !start.is_empty() {
            attr.2.push(("startFrom".into(), format!("{start}\n\n")));
        }
    }
    classes.append(&mut attr.1);
    attr.1 = classes;
    Block::CodeBlock(attr, text)
}

/// Applies the options that restrict an inclusion to some lines.
fn select_lines(d: &Directive, text: &str) -> String {
    let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
    let total = lines.len() as i64;
    let number = |name| {
        let n: i64 = d.field(name)?.trim().parse().ok()?;
        Some(if n < 0 { (total + n).max(0) } else { n.min(total) } as usize)
    };
    // Lines are counted from one.
    let start = number("start-line").unwrap_or(1).saturating_sub(1);
    let end = number("end-line").unwrap_or(lines.len());
    lines = if start < end { lines[start..end].to_vec() } else { Vec::new() };
    if let Some(mark) = d.field("start-after") {
        let from = lines.iter().position(|l| l.contains(mark)).map_or(lines.len(), |p| p + 1);
        lines.drain(..from);
    }
    if let Some(mark) = d.field("end-before") {
        let to = lines.iter().position(|l| l.contains(mark)).unwrap_or(lines.len());
        lines.truncate(to);
    }
    lines.concat()
}

fn display_math(d: &Directive) -> Vec<Inline> {
    let mut lines = d.argument_lines.clone();
    lines.push("");
    lines.extend(&d.body);
    let mut formulas = Vec::new();
    for part in lines.split(|l| is_blank(l)).filter(|p| !p.is_empty()) {
        let tex = part.iter().map(|l| l.trim()).collect::<Vec<_>>().join("\n");
        let tex = if tex.contains("\\\\") { format!("\\begin{{aligned}}\n{tex}\n\\end{{aligned}}") } else { tex };
        formulas.push(Inline::Math(MathType::DisplayMath, tex));
    }
    let attr = d.attr(Vec::new(), &[]);
    if attr.is_empty() {
        formulas
    } else {
        vec![Inline::Span(attr, formulas)]
    }
}

/// Identifier, classes and scaled size of an image.
fn image_attr(d: &Directive) -> Attr {
    let scale = d.field("scale").and_then(|s| {
        let s = s.trim();
        match Dimension::parse(s)? {
            Dimension::Percent(p) => Some(p / 100.0),
            Dimension::Pixel(p) if s.bytes().all(|b| b.is_ascii_digit()) => Some(p as f64),
            _ => None,
        }
    });
    let scale = scale.unwrap_or(1.0);
    let sizes = ["width", "height"].into_iter().filter_map(|name| {
        let size = match Dimension::parse(d.field(name)?.trim())? {
            Dimension::Pixel(n) => format!("{}px", (n as f64 * scale).floor() as i64),
            Dimension::Inch(n) => length(n * scale, "in"),
            Dimension::Centimeter(n) => length(n * scale, "cm"),
            Dimension::Millimeter(n) => length(n * scale, "mm"),
            Dimension::Point(n) => length(n * scale, "pt"),
            Dimension::Pica(n) => length(n * scale, "pc"),
            Dimension::Em(n) => length(n * scale, "em"),
            Dimension::Percent(n) => format!("{:?}%", n * scale),
        };
        Some((name.to_string(), size))
    });
    Attr(d.field("name").unwrap_or("").into(), d.words("class").collect(), sizes.collect())
}

/// A length with up to five decimals.
fn length(n: f64, unit: &str) -> String {
    let digits = format!("{n:.5}");
    format!("{}{unit}", digits.trim_end_matches('0').trim_end_matches('.'))
}

/// Replaces character codes such as `U+00A9`, `0xA9`, `\xA9`, `\u00A9` and `&#xA9;`.
fn unicode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let code = ["0x", "x", "\\x", "U+", "u", "\\u", "&#x"].iter().find_map(|prefix| {
            let digits = rest.strip_prefix(prefix)?;
            let n = digits.bytes().take_while(u8::is_ascii_hexdigit).count();
            let code = u32::from_str_radix(&digits[..n], 16).ok()?;
            let c = char::from_u32(code).or((0xD800..0xE000).contains(&code).then_some('\u{fffd}'))?;
            // Whatever follows a character reference is taken for its semicolon.
            let end = if *prefix == "&#x" { digits[n..].chars().next().map_or(0, char::len_utf8) } else { 0 };
            Some((c, prefix.len() + n + end))
        });
        let (c, n) = code.unwrap_or((c, c.len_utf8()));
        out.push(c);
        at += n;
    }
    out
}
