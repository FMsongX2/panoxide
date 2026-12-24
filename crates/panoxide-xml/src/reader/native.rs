//! Reader for `xml`, pandoc's XML representation of its own AST.

use panoxide_core::xml::{is_space, parse_nodes, xml_error, Element, Node};
use panoxide_core::ast::*;
use panoxide_core::builder::text;
use panoxide_core::{Env, Error, Input, ReaderOptions, Result};
use std::collections::BTreeMap;

/// Reads `xml`.
pub fn read_xml(input: &Input, opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let nodes = parse_nodes(&input.text(), opts, false)?;
    let mut reader = Reader { meta: Meta::new() };
    let blocks = reader.blocks(&nodes)?;
    Ok(Pandoc::new(reader.meta, blocks))
}

struct Reader {
    /// Entries of every `meta` element, wherever it occurs.
    meta: Meta,
}

fn unexpected(name: &str, place: &str) -> Error {
    xml_error("", &format!("unexpected element \"{name}\" {place}"))
}

const STRAY_TEXT: &str = "non-space characters out of inline context";

impl Reader {
    fn blocks(&mut self, nodes: &[Node]) -> Result<Vec<Block>> {
        let mut out = Vec::new();
        self.blocks_into(nodes, &mut out)?;
        Ok(out)
    }

    fn blocks_into(&mut self, nodes: &[Node], out: &mut Vec<Block>) -> Result<()> {
        for n in nodes {
            match n {
                Node::Elem(e) => self.block(e, out)?,
                Node::Text(_) if n.is_blank() => {}
                Node::Text(_) => return Err(xml_error("", STRAY_TEXT)),
            }
        }
        Ok(())
    }

    fn block(&mut self, e: &Element, out: &mut Vec<Block>) -> Result<()> {
        out.push(match e.name.as_str() {
            "Pandoc" | "blocks" => return self.blocks_into(&e.nodes, out),
            "meta" => {
                let entries = self.entries(e)?;
                self.meta.extend(entries);
                return Ok(());
            }
            "Para" => Block::Para(self.inlines(&e.nodes)?),
            "Plain" => Block::Plain(self.inlines(&e.nodes)?),
            "Header" => {
                let level = e.attr("level").and_then(parse_int).unwrap_or(1);
                Block::Header(level, attr(e, &["level"]), self.inlines(&e.nodes)?)
            }
            "HorizontalRule" => Block::HorizontalRule,
            "CodeBlock" => Block::CodeBlock(attr(e, &[]), e.text()),
            "RawBlock" => Block::RawBlock(e.attr_or_empty("format").to_string(), e.text()),
            "LineBlock" => {
                Block::LineBlock(e.children("line").map(|l| self.inlines(&l.nodes)).collect::<Result<_>>()?)
            }
            "BlockQuote" => Block::BlockQuote(self.blocks(&e.nodes)?),
            "Div" => Block::Div(attr(e, &[]), self.blocks(&e.nodes)?),
            "BulletList" => Block::BulletList(self.items(e)?),
            "OrderedList" => {
                let list = ListAttributes(
                    e.attr("start").and_then(parse_int).unwrap_or(1),
                    number_style(e.attr_or_empty("number-style")),
                    number_delim(e.attr_or_empty("number-delim")),
                );
                Block::OrderedList(list, self.items(e)?)
            }
            "DefinitionList" => {
                let mut items = Vec::new();
                for item in e.children("item") {
                    let mut term = Vec::new();
                    for t in item.children("term") {
                        term.extend(self.inlines(&t.nodes)?);
                    }
                    let defs = item.children("def").map(|d| self.blocks(&d.nodes)).collect::<Result<_>>()?;
                    items.push((term, defs));
                }
                Block::DefinitionList(items)
            }
            "Figure" => {
                let (caption, rest) = self.caption(e)?;
                Block::Figure(attr(e, &[]), caption, self.blocks(rest)?)
            }
            "Table" => match self.table(e)? {
                Some(t) => t,
                None => return Ok(()),
            },
            other => return Err(unexpected(other, "in blocks context")),
        });
        Ok(())
    }

    fn items(&mut self, e: &Element) -> Result<Vec<Vec<Block>>> {
        e.children("item").map(|i| self.blocks(&i.nodes)).collect()
    }

    /// The caption, if it comes first, and the nodes after it.
    fn caption<'a>(&mut self, e: &'a Element) -> Result<(Caption, &'a [Node])> {
        let (Some(c), rest) = leading(&e.nodes, "Caption") else {
            return Ok((Caption::default(), &e.nodes));
        };
        let (short, body) = leading(&c.nodes, "ShortCaption");
        let short = short.map(|s| self.inlines(&s.nodes)).transpose()?;
        Ok((Caption(short, self.blocks(body)?), rest))
    }

    /// A table without column specifications is dropped.
    fn table(&mut self, e: &Element) -> Result<Option<Block>> {
        let (caption, rest) = self.caption(e)?;
        let parts = || rest.iter().filter_map(Node::elem);
        let Some(specs) = parts().find(|p| p.is("colspecs")) else {
            return Ok(None);
        };
        let specs = specs
            .children("ColSpec")
            .map(|c| {
                let width = match c.attr("col-width").and_then(parse_float) {
                    Some(w) if w != 0.0 => ColWidth::ColWidth(w),
                    _ => ColWidth::ColWidthDefault,
                };
                ColSpec(alignment(c), width)
            })
            .collect();
        let head = match parts().find(|p| p.is("TableHead")) {
            Some(h) => TableHead(attr(h, &[]), self.rows(h)?),
            None => TableHead(Attr::empty(), Vec::new()),
        };
        let mut bodies = Vec::new();
        for b in parts().filter(|p| p.is("TableBody")) {
            let mut sections = [Vec::new(), Vec::new()];
            for (section, name) in sections.iter_mut().zip(["header", "body"]) {
                for part in b.children(name) {
                    section.extend(self.rows(part)?);
                }
            }
            let [header, body] = sections;
            let head_columns = b.attr("row-head-columns").and_then(parse_int).unwrap_or(0);
            bodies.push(TableBody(attr(b, &["row-head-columns"]), head_columns, header, body));
        }
        let foot = match parts().find(|p| p.is("TableFoot")) {
            Some(f) => TableFoot(attr(f, &[]), self.rows(f)?),
            None => TableFoot(Attr::empty(), Vec::new()),
        };
        Ok(Some(Block::Table(attr(e, &[]), caption, specs, head, bodies, foot)))
    }

    fn rows(&mut self, e: &Element) -> Result<Vec<Row>> {
        let mut rows = Vec::new();
        for r in e.children("Row") {
            let mut cells = Vec::new();
            for c in r.children("Cell") {
                cells.push(Cell(
                    attr(c, &["alignment", "row-span", "col-span"]),
                    alignment(c),
                    c.attr("row-span").and_then(parse_int).unwrap_or(1),
                    c.attr("col-span").and_then(parse_int).unwrap_or(1),
                    self.blocks(&c.nodes)?,
                ));
            }
            rows.push(Row(attr(r, &[]), cells));
        }
        Ok(rows)
    }

    fn inlines(&mut self, nodes: &[Node]) -> Result<Vec<Inline>> {
        let mut out = Vec::new();
        for n in nodes {
            match n {
                Node::Elem(e) => self.inline(e, &mut out)?,
                Node::Text(t) => out.extend(text(t)),
            }
        }
        Ok(out)
    }

    fn inline(&mut self, e: &Element, out: &mut Vec<Inline>) -> Result<()> {
        out.push(match e.name.as_str() {
            "Str" => Inline::Str(e.attr_or_empty("content").to_string()),
            "Space" => {
                let n = e.attr("count").and_then(parse_int).unwrap_or(1);
                let n = usize::try_from(n).unwrap_or(0);
                if n > 1_000_000 {
                    return Err(Error::not_implemented("reader xml: more than a million spaces"));
                }
                out.extend(std::iter::repeat_n(Inline::Space, n));
                return Ok(());
            }
            "SoftBreak" => Inline::SoftBreak,
            "LineBreak" => Inline::LineBreak,
            "Emph" => Inline::Emph(self.inlines(&e.nodes)?),
            "Underline" => Inline::Underline(self.inlines(&e.nodes)?),
            "Strong" => Inline::Strong(self.inlines(&e.nodes)?),
            "Strikeout" => Inline::Strikeout(self.inlines(&e.nodes)?),
            "Superscript" => Inline::Superscript(self.inlines(&e.nodes)?),
            "Subscript" => Inline::Subscript(self.inlines(&e.nodes)?),
            "SmallCaps" => Inline::SmallCaps(self.inlines(&e.nodes)?),
            "Quoted" => {
                let kind = match e.attr_or_empty("quote-type") {
                    "SingleQuote" => QuoteType::SingleQuote,
                    _ => QuoteType::DoubleQuote,
                };
                Inline::Quoted(kind, self.inlines(&e.nodes)?)
            }
            "Math" => {
                let kind = match e.attr_or_empty("math-type") {
                    "DisplayMath" => MathType::DisplayMath,
                    _ => MathType::InlineMath,
                };
                Inline::Math(kind, e.text())
            }
            "Code" => Inline::Code(attr(e, &[]), e.text()),
            "RawInline" => Inline::RawInline(e.attr_or_empty("format").to_string(), e.text()),
            "Span" => Inline::Span(attr(e, &[]), self.inlines(&e.nodes)?),
            "Note" => Inline::Note(self.blocks(&e.nodes)?),
            "Link" => Inline::Link(attr(e, &["href", "title"]), self.inlines(&e.nodes)?, target(e, "href")),
            "Image" => Inline::Image(attr(e, &["src", "title"]), self.inlines(&e.nodes)?, target(e, "src")),
            "Cite" => {
                let (Some(citations), body) = leading(&e.nodes, "citations") else {
                    out.extend(self.inlines(&e.nodes)?);
                    return Ok(());
                };
                let citations =
                    citations.children("Citation").map(|c| self.citation(c)).collect::<Result<_>>()?;
                Inline::Cite(citations, self.inlines(body)?)
            }
            other => return Err(unexpected(other, "in inline context")),
        });
        Ok(())
    }

    fn citation(&mut self, c: &Element) -> Result<Citation> {
        let mut affix = |name: &str| -> Result<Vec<Inline>> {
            let mut v = Vec::new();
            for a in c.children(name) {
                v.extend(self.inlines(&a.nodes)?);
            }
            Ok(v)
        };
        Ok(Citation {
            id: c.attr_or_empty("id").to_string(),
            prefix: affix("prefix")?,
            suffix: affix("suffix")?,
            mode: match c.attr_or_empty("mode") {
                "AuthorInText" => CitationMode::AuthorInText,
                "SuppressAuthor" => CitationMode::SuppressAuthor,
                _ => CitationMode::NormalCitation,
            },
            note_num: c.attr("note-num").and_then(parse_int).unwrap_or(0),
            hash: c.attr("hash").and_then(parse_int).unwrap_or(0),
        })
    }

    fn entries(&mut self, e: &Element) -> Result<BTreeMap<String, MetaValue>> {
        let mut map = BTreeMap::new();
        for entry in e.children("entry") {
            let Some(key) = entry.attr("key") else { continue };
            if let Some(v) = self.meta_values(&entry.nodes)?.into_iter().next() {
                map.insert(key.to_string(), v);
            }
        }
        Ok(map)
    }

    /// Metadata values among `nodes`; empty maps count as absent.
    fn meta_values(&mut self, nodes: &[Node]) -> Result<Vec<MetaValue>> {
        let mut out = Vec::new();
        for n in nodes {
            let e = match n {
                Node::Elem(e) => e,
                Node::Text(_) if n.is_blank() => continue,
                Node::Text(_) => return Err(xml_error("", &format!("{STRAY_TEXT} in metadata"))),
            };
            out.push(match e.name.as_str() {
                "MetaBool" => MetaValue::MetaBool(e.attr_or_empty("value") == "true"),
                "MetaString" => MetaValue::MetaString(e.text()),
                "MetaInlines" => MetaValue::MetaInlines(self.inlines(&e.nodes)?),
                "MetaBlocks" => MetaValue::MetaBlocks(self.blocks(&e.nodes)?),
                "MetaList" => MetaValue::MetaList(self.meta_values(&e.nodes)?),
                "MetaMap" => {
                    let map = self.entries(e)?;
                    if map.is_empty() {
                        continue;
                    }
                    MetaValue::MetaMap(map)
                }
                other => return Err(unexpected(other, "in metadata")),
            });
        }
        Ok(out)
    }
}

/// Splits off the element `name` when only blank text precedes it.
fn leading<'a>(nodes: &'a [Node], name: &str) -> (Option<&'a Element>, &'a [Node]) {
    if let Some(i) = nodes.iter().position(|n| !n.is_blank()) {
        if let Node::Elem(e) = &nodes[i] {
            if e.is(name) {
                return (Some(e), &nodes[i + 1..]);
            }
        }
    }
    (None, nodes)
}

fn target(e: &Element, url: &str) -> Target {
    Target(e.attr_or_empty(url).to_string(), e.attr_or_empty("title").to_string())
}

/// Attributes of `e` without those named in `special`. Of repeated `id` and
/// `class` attributes the last one counts.
fn attr(e: &Element, special: &[&str]) -> Attr {
    let mut out = Attr::empty();
    for a in &e.attrs {
        match a.name.as_str() {
            "id" => out.0 = a.value.clone(),
            "class" => out.1 = a.value.split_whitespace().map(String::from).collect(),
            n if special.contains(&n) => {}
            n => out.2.push((unescape_name(n), a.value.clone())),
        }
    }
    out
}

/// Decodes `_xHHHH_` sequences, which stand for characters not allowed in names.
fn unescape_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(i) = rest.find("_x") {
        out.push_str(&rest[..i]);
        let digits = &rest[i + 2..];
        let n = digits.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(digits.len());
        let c = u32::from_str_radix(&digits[..n], 16).ok().and_then(char::from_u32);
        match c {
            Some(c) if n >= 4 && digits[n..].starts_with('_') => {
                out.push(c);
                rest = &digits[n + 1..];
            }
            _ => {
                out.push_str("_x");
                rest = digits;
            }
        }
    }
    out.push_str(rest);
    out
}

fn alignment(e: &Element) -> Alignment {
    match e.attr_or_empty("alignment") {
        "AlignLeft" => Alignment::AlignLeft,
        "AlignRight" => Alignment::AlignRight,
        "AlignCenter" => Alignment::AlignCenter,
        _ => Alignment::AlignDefault,
    }
}

fn number_style(s: &str) -> ListNumberStyle {
    match s {
        "Example" => ListNumberStyle::Example,
        "Decimal" => ListNumberStyle::Decimal,
        "LowerRoman" => ListNumberStyle::LowerRoman,
        "UpperRoman" => ListNumberStyle::UpperRoman,
        "LowerAlpha" => ListNumberStyle::LowerAlpha,
        "UpperAlpha" => ListNumberStyle::UpperAlpha,
        _ => ListNumberStyle::DefaultStyle,
    }
}

fn number_delim(s: &str) -> ListNumberDelim {
    match s {
        "Period" => ListNumberDelim::Period,
        "OneParen" => ListNumberDelim::OneParen,
        "TwoParens" => ListNumberDelim::TwoParens,
        _ => ListNumberDelim::DefaultDelim,
    }
}

/// A decimal integer with optional surrounding space; large values wrap to 64 bits.
fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim_matches(is_space);
    let (negative, digits) = match s.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = digits.bytes().fold(0i64, |n, b| n.wrapping_mul(10).wrapping_add(i64::from(b - b'0')));
    Some(if negative { n.wrapping_neg() } else { n })
}

/// A decimal number with digits on both sides of the point.
fn parse_float(s: &str) -> Option<f64> {
    let s = s.trim_matches(is_space);
    let digits = s.strip_prefix('-').unwrap_or(s);
    if !digits.starts_with(|c: char| c.is_ascii_digit()) || digits.ends_with('.') || digits.contains(".e") {
        return None;
    }
    s.parse().ok()
}
