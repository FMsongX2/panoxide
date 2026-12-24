//! ICML, the story format of Adobe InCopy and InDesign.

use super::markup::*;
use panoxide_core::ast::*;
use panoxide_core::image::{image_size, Dimension};
use panoxide_core::media::is_uri;
use panoxide_core::resource::{fetch, FetchError};
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::{Env, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::{cr, flush, literal, vcat, Doc};
use panoxide_template::{meta_context, Context};
use panoxide_writer::SimpleTable;
use std::borrow::Cow;
use std::collections::BTreeSet;

/// Writes `icml`.
pub fn write_icml(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let mut w = Writer::new(opts, env);
    let body = w.blocks(&doc.blocks, &Vec::new())?;
    if !opts.standalone() {
        return finish(opts, env, body, Context::new());
    }
    let Writer { paragraph_styles, character_styles, object_styles, links, .. } = w;
    // Styles and links in the metadata are not declared.
    let w = std::cell::RefCell::new(Writer::new(opts, env));
    let mut ctx = meta_context(
        &doc.meta,
        &mut |b| w.borrow_mut().blocks(b, &Vec::new()),
        &mut |i| w.borrow_mut().inlines(i, &Vec::new(), ""),
    )?;
    ctx.set("parStyles", vcat(paragraph_styles.iter().map(|s| paragraph_style(s))));
    ctx.set("charStyles", vcat(character_styles.iter().map(|s| character_style(s))));
    ctx.set("objectStyles", vcat(object_styles.iter().map(|s| object_style(s))));
    ctx.set("hyperlinks", vcat(links.iter().enumerate().rev().map(|(i, url)| hyperlink(i + 1, url))));
    finish(opts, env, body, ctx)
}

/// Names of nested styles, outermost first.
type Style = Vec<String>;

fn with(style: &[String], name: impl Into<String>) -> Style {
    let mut s = style.to_vec();
    s.push(name.into());
    s
}

struct Writer<'a> {
    opts: &'a WriterOptions,
    env: &'a mut Env,
    paragraph_styles: BTreeSet<String>,
    character_styles: BTreeSet<String>,
    object_styles: BTreeSet<String>,
    /// Targets of links, by number.
    links: Vec<String>,
}

impl<'a> Writer<'a> {
    fn new(opts: &'a WriterOptions, env: &'a mut Env) -> Self {
        Writer {
            opts,
            env,
            paragraph_styles: BTreeSet::new(),
            character_styles: BTreeSet::new(),
            object_styles: BTreeSet::new(),
            links: Vec::new(),
        }
    }

    fn blocks(&mut self, bs: &[Block], style: &Style) -> Result<Doc> {
        let docs = bs.iter().map(|b| self.block(b, style)).collect::<Result<Vec<_>>>()?;
        Ok(join_paragraphs(docs))
    }

    fn block(&mut self, b: &Block, style: &Style) -> Result<Doc> {
        Ok(match b {
            Block::Plain(i) => self.paragraph(style, i, "")?,
            Block::Para(i) => self.paragraph(&with(style, "Paragraph"), i, "")?,
            Block::LineBlock(lines) => {
                self.paragraph(&with(style, "Paragraph"), &lines.join(&Inline::LineBreak), "")?
            }
            Block::CodeBlock(_, code) => {
                self.paragraph(&with(style, "CodeBlock"), &[Inline::Str(code.clone())], "")?
            }
            Block::RawBlock(f, s) if f == "icml" => literal(s),
            Block::RawBlock(..) | Block::HorizontalRule => Doc::Empty,
            Block::BlockQuote(bs) => self.blocks(bs, &with(style, "Blockquote"))?,
            Block::BulletList(items) => self.list(None, items, style)?,
            Block::OrderedList(attrs, items) => self.list(Some(attrs), items, style)?,
            Block::DefinitionList(items) => {
                let mut out = Vec::new();
                for (term, defs) in items {
                    out.push(self.paragraph(&with(style, "DefListTerm"), term, "")?);
                    let style = with(style, "DefListDef");
                    for d in defs {
                        out.push(self.blocks(d, &style)?);
                    }
                }
                join_paragraphs(out)
            }
            Block::Header(level, attr, title) => {
                let unnumbered = if has_class(attr, "unnumbered") { " (unnumbered)" } else { "" };
                self.paragraph(&with(style, format!("Header{level}{unnumbered}")), title, &attr.0)?
            }
            Block::Table(..) => self.table(&b.as_table().unwrap(), style)?,
            Block::Figure(_, caption, body) => match body.as_slice() {
                [Block::Plain(image)] if matches!(image.as_slice(), [Inline::Image(..)]) => {
                    let image = self.paragraph(&with(style, "Figure"), image, "")?;
                    let caption = blocks_to_inlines(&caption.1, &[Inline::LineBreak]);
                    join_paragraphs(vec![image, self.paragraph(&with(style, "Caption"), &caption, "")?])
                }
                body => join_paragraphs(vec![self.blocks(body, style)?, self.blocks(&caption.1, style)?]),
            },
            Block::Div(attr, body) => match key(attr, "custom-style") {
                Some(name) => self.blocks(body, &with(style, name))?,
                None => self.blocks(body, style)?,
            },
        })
    }

    fn list(&mut self, attrs: Option<&ListAttributes>, items: &[Vec<Block>], style: &Style) -> Result<Doc> {
        let list_style = with(style, if attrs.is_some() { "NumList" } else { "BulList" });
        let mut numbering = Vec::new();
        if let Some(ListAttributes(start, number_style, _)) = attrs {
            if *start > 1 {
                numbering.push(format!("beginsWith-{start}"));
            }
            match number_style {
                ListNumberStyle::UpperRoman => numbering.push("upperRoman".into()),
                ListNumberStyle::LowerRoman => numbering.push("lowerRoman".into()),
                ListNumberStyle::UpperAlpha => numbering.push("upperAlpha".into()),
                ListNumberStyle::LowerAlpha => numbering.push("lowerAlpha".into()),
                ListNumberStyle::DefaultStyle | ListNumberStyle::Example | ListNumberStyle::Decimal => {}
            }
        }
        let mut out = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let Some((first, rest)) = item.split_first() else { continue };
            let mut first_style = list_style.clone();
            if i == 0 {
                first_style.push("first".into());
            }
            first_style.extend(numbering.iter().cloned());
            out.push(self.block(first, &first_style)?);
            for b in rest {
                out.push(match b {
                    Block::Para(i) => self.paragraph(&with(&with(&list_style, "subParagraph"), "Paragraph"), &tabbed(i), "")?,
                    b => self.block(b, &list_style)?,
                });
            }
        }
        Ok(join_paragraphs(out))
    }

    fn table(&mut self, t: &Table, style: &Style) -> Result<Doc> {
        let table = SimpleTable::new(t);
        let has_header = table.has_header();
        let mut rows: Vec<&Vec<Vec<Block>>> = Vec::with_capacity(table.rows.len() + 1);
        if has_header {
            rows.push(&table.header);
        }
        rows.extend(&table.rows);
        let columns = if table.rows.is_empty() { 0 } else { table.alignments.len() };
        let cell_style = with(style, "TablePar");
        let mut out = Vec::new();
        for (i, width) in table.widths[..columns].iter().enumerate() {
            let mut attrs: Attrs = vec![("Name", i.to_string().into())];
            if *width > 0.0 {
                attrs.push(("SingleColumnWidth", show_double(500.0 * width).into()));
            }
            out.push(empty_tag("Column", &attrs));
        }
        for (r, row) in rows.iter().enumerate() {
            for (c, (cell, alignment)) in row.iter().zip(&table.alignments).enumerate() {
                let mut style = cell_style.clone();
                if r == 0 && has_header {
                    style.push("TableHeader".into());
                }
                match alignment {
                    Alignment::AlignLeft => style.push("LeftAlign".into()),
                    Alignment::AlignRight => style.push("RightAlign".into()),
                    Alignment::AlignCenter => style.push("CenterAlign".into()),
                    Alignment::AlignDefault => {}
                }
                let contents = self.blocks(cell, &style)?;
                let attrs = [("Name", format!("{c}:{r}").into()), ("AppliedCellStyle", "CellStyle/Cell".into())];
                out.push(block_tag("Cell", &attrs, contents));
            }
        }
        let name = key(t.attr, "custom-style").unwrap_or("Table");
        let attrs = [
            ("AppliedTableStyle", format!("TableStyle/{name}").into()),
            ("HeaderRowCount", if has_header { "1" } else { "0" }.into()),
            ("BodyRowCount", table.rows.len().to_string().into()),
            ("ColumnCount", columns.to_string().into()),
        ];
        let caption = blocks_to_inlines(&t.caption.1, &[Inline::LineBreak]);
        let caption = self.paragraph(&with(style, "TableCaption"), &caption, "")?;
        Ok(block_tag("Table", &attrs, vcat(out)).above(caption))
    }

    fn paragraph(&mut self, style: &Style, inl: &[Inline], id: &str) -> Result<Doc> {
        let contents = self.inlines(inl, &Vec::new(), id)?;
        let name = style.join(" > ");
        let applied = if name.is_empty() { String::new() } else { format!("ParagraphStyle/{name}") };
        let is_first = style.iter().any(|s| s == "first");
        let mut attrs = Attrs::new();
        if is_first {
            let start = style.iter().find_map(|s| s.strip_prefix("beginsWith-"));
            attrs.extend(start.map(|n| ("NumberingStartAt", n.into())));
        }
        attrs.push(("AppliedParagraphStyle", applied.into()));
        if is_first {
            attrs.push(("NumberingContinue", "false".into()));
        }
        let doc = block_tag("ParagraphStyleRange", &attrs, contents);
        self.paragraph_styles.insert(name);
        Ok(doc)
    }

    fn inlines(&mut self, inl: &[Inline], style: &Style, id: &str) -> Result<Doc> {
        let mut out = Vec::with_capacity(inl.len());
        let mut text: Option<String> = None;
        for i in inl {
            let piece = match i {
                Inline::Str(s) => s.as_str(),
                Inline::Space => " ",
                Inline::SoftBreak if self.opts.wrap == WrapOption::Preserve => "\n",
                Inline::SoftBreak => " ",
                i => {
                    if let Some(t) = text.take() {
                        out.push(self.range(style, id, &t));
                    }
                    out.push(self.inline(i, style, id)?);
                    continue;
                }
            };
            text.get_or_insert_with(String::new).push_str(piece);
        }
        if let Some(t) = text {
            out.push(self.range(style, id, &t));
        }
        Ok(vcat(out))
    }

    fn inline(&mut self, i: &Inline, style: &Style, id: &str) -> Result<Doc> {
        Ok(match i {
            Inline::Str(s) => self.range(style, id, s),
            Inline::Space | Inline::SoftBreak => self.range(style, id, " "),
            Inline::Emph(v) => self.inlines(v, &with(style, "Italic"), id)?,
            Inline::Underline(v) => self.inlines(v, &with(style, "Underline"), id)?,
            Inline::Strong(v) => self.inlines(v, &with(style, "Bold"), id)?,
            Inline::Strikeout(v) => self.inlines(v, &with(style, "Strikeout"), id)?,
            Inline::Superscript(v) => self.inlines(v, &with(style, "Superscript"), id)?,
            Inline::Subscript(v) => self.inlines(v, &with(style, "Subscript"), id)?,
            Inline::SmallCaps(v) => self.inlines(v, &with(style, "SmallCaps"), id)?,
            Inline::Quoted(kind, v) => {
                let (open, close) = if *kind == QuoteType::SingleQuote { ("‘", "’") } else { ("“", "”") };
                let mut quoted = Vec::with_capacity(v.len() + 2);
                quoted.push(Inline::Str(open.into()));
                quoted.extend_from_slice(v);
                quoted.push(Inline::Str(close.into()));
                self.inlines(&quoted, style, id)?
            }
            Inline::Cite(_, v) => self.inlines(v, &with(style, "Cite"), id)?,
            Inline::Code(_, s) => self.range(&with(style, "Code"), id, s),
            Inline::LineBreak => self.range(style, id, "\u{2028}"),
            Inline::Math(kind, tex) => {
                let inl = math_inlines(self.env, *kind, tex);
                inl.iter().map(|i| self.inline(i, style, id)).collect::<Result<Doc>>()?
            }
            Inline::RawInline(f, s) if f == "icml" => literal(s),
            Inline::RawInline(..) => Doc::Empty,
            Inline::Link(_, label, Target(url, title)) => {
                let url = match url.strip_prefix('#') {
                    Some(id) => format!("#{}", xml_id(id)),
                    None => url.clone(),
                };
                let contents = self.inlines(label, &with(style, "Link"), id)?;
                self.links.push(url);
                let source = format!("htss-{}", self.links.len());
                let attrs = [
                    ("Self", source.into()),
                    ("Name", title.as_str().into()),
                    ("Hidden", "false".into()),
                ];
                block_tag("HyperlinkTextSource", &attrs, contents)
            }
            Inline::Image(attr, _, Target(url, _)) => self.image(attr, url, style)?,
            Inline::Note(bs) => self.note(bs, style)?,
            Inline::Span(attr, v) => {
                let id = &attr.0;
                match key(attr, "custom-style") {
                    Some(name) => self.inlines(v, &with(style, name), id)?,
                    None => self.inlines(v, style, id)?,
                }
            }
        })
    }

    /// Text in one character style.
    fn range(&mut self, style: &Style, id: &str, s: &str) -> Doc {
        let mut out = Vec::new();
        if !s.is_empty() {
            if !id.is_empty() {
                let destination = format!("HyperlinkTextDestination/#{}", xml_id(id).replace(' ', "-"));
                let attrs = [
                    ("Self", destination.into()),
                    ("Name", "Destination".into()),
                    ("DestinationUniqueKey", "1".into()),
                ];
                out.push(empty_tag("HyperlinkTextDestination", &attrs));
            }
            let contents = if s == "\u{2028}" { literal("&#x2028;") } else { flush(text(s)) };
            out.push(inline_tag("Content", &[], contents));
        }
        self.character_range(style, false, vcat(out))
    }

    /// A range in a character style. The empty style is declared only for images.
    fn character_range(&mut self, style: &Style, declare: bool, contents: Doc) -> Doc {
        let name = style.iter().map(String::as_str).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(" ");
        let applied: Cow<str> =
            if name.is_empty() { "$ID/NormalCharacterStyle".into() } else { format!("CharacterStyle/{name}").into() };
        let doc = block_tag("CharacterStyleRange", &[("AppliedCharacterStyle", applied)], contents);
        if declare || !name.is_empty() {
            self.character_styles.insert(name);
        }
        doc
    }

    fn note(&mut self, bs: &[Block], style: &Style) -> Result<Doc> {
        let style = with(style, "Footnote");
        let mut out = Vec::with_capacity(bs.len());
        for b in bs {
            out.push(match b {
                Block::Para(i) => self.paragraph(&with(&style, "Paragraph"), &tabbed(i), "")?,
                b => self.block(b, &style)?,
            });
        }
        let number = inline_tag("Content", &[], literal("<?ACE 4?>"));
        let number = block_tag("ParagraphStyleRange", &[], block_tag("CharacterStyleRange", &[], number));
        let contents = block_tag("Footnote", &[], number.above(join_paragraphs(out)));
        let attrs =
            [("AppliedCharacterStyle", "$ID/NormalCharacterStyle".into()), ("Position", "Superscript".into())];
        Ok(block_tag("CharacterStyleRange", &attrs, contents))
    }

    fn image(&mut self, attr: &Attr, url: &str, style: &Style) -> Result<Doc> {
        let embedded = url.strip_prefix("data:").and_then(|u| u.split_once(";base64,")).map(|(_, data)| data);
        let size = match fetch(url, self.env) {
            Ok((data, _)) => {
                let size = image_size(&data, i64::from(self.opts.dpi));
                size.map(|s| s.points()).map_err(|e| {
                    self.env.warn(format!("Could not determine image size for {url}: {e}"));
                })
            }
            Err(e) => {
                self.env.warn(match &e {
                    FetchError::NotFound(p) => format!("Could not fetch resource {url}: PandocResourceNotFound {p:?}"),
                    FetchError::Io(p, m) => format!("Could not fetch resource {url}: PandocIOError {p:?} {m}"),
                    FetchError::Http(p, m) => format!("Could not fetch resource {url}: PandocHttpError {p:?} {m:?}"),
                });
                Err(())
            }
        };
        let (width, height) = size.unwrap_or((300.0, 200.0));
        let dimension = |name| match Dimension::from_attr(attr, name) {
            None | Some(Dimension::Percent(_)) => None,
            Some(d) => Some(d.points(i64::from(self.opts.dpi))),
        };
        let (scale_x, scale_y) = match (dimension("width"), dimension("height")) {
            (Some(w), Some(h)) => (w / width, h / height),
            (Some(w), None) => (w / width, w / width),
            (None, Some(h)) => (h / height, h / height),
            (None, None) => (1.0, 1.0),
        };
        let (hw, hh) = (decimal(width / 2.0), decimal(height / 2.0));
        let scale = format!("{} 0 0 {}", decimal(scale_x), decimal(scale_y));
        let point = |x: &str, y: &str| {
            let p = format!("{x}{hw} {y}{hh}");
            let attrs = ["Anchor", "LeftDirection", "RightDirection"].map(|n| (n, p.as_str().into()));
            empty_tag("PathPointType", &attrs)
        };
        let points = vcat([point("-", "-"), point("-", ""), point("", ""), point("", "-")]);
        let path = block_tag("PathPointArray", &[], points);
        let path = block_tag("GeometryPathType", &[("PathOpen", "false".into())], path);
        let geometry = block_tag("Properties", &[], block_tag("PathGeometry", &[], path));

        let profile = block_tag("Profile", &[("type", "string".into())], literal("$ID/Embedded"));
        let bounds = [
            ("Left", "0".into()),
            ("Top", "0".into()),
            ("Right", decimal(width / scale_x).into()),
            ("Bottom", decimal(height / scale_y).into()),
        ];
        let mut properties = vec![profile, empty_tag("GraphicBounds", &bounds)];
        if let Some(data) = embedded {
            properties.push(block_tag("Contents", &[], literal(&format!("<![CDATA[{data}]]>"))));
        }
        let mut image = vec![block_tag("Properties", &[], vcat(properties))];
        if embedded.is_none() {
            let uri: Cow<str> = if is_uri(url) { url.into() } else { format!("file:{url}").into() };
            image.push(empty_tag("Link", &[("Self", "ueb".into()), ("LinkResourceURI", uri)]));
        }
        let attrs = [("Self", "ue6".into()), ("ItemTransform", format!("{scale} -{hw} -{hh}").into())];
        let image = block_tag("Image", &attrs, vcat(image));

        let mut attrs: Attrs = vec![
            ("Self", "uec".into()),
            ("StrokeWeight", "0".into()),
            ("ItemTransform", format!("{scale} {hw} -{hh}").into()),
        ];
        if let Some(name) = key(attr, "object-style") {
            self.object_styles.insert(name.to_string());
            attrs.push(("AppliedObjectStyle", format!("ObjectStyle/{name}").into()));
        }
        let rectangle = block_tag("Rectangle", &attrs, geometry.above(image));
        Ok(self.character_range(style, true, rectangle))
    }
}

/// Up to five decimals, without trailing zeros.
fn decimal(x: f64) -> String {
    let s = format!("{x:.5}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn tabbed(inl: &[Inline]) -> Vec<Inline> {
    let mut v = Vec::with_capacity(inl.len() + 1);
    v.push(Inline::Str("\t".into()));
    v.extend_from_slice(inl);
    v
}

/// Paragraphs are separated, not ended, by breaks.
fn join_paragraphs(docs: Vec<Doc>) -> Doc {
    let docs = docs.into_iter().filter(|d| !d.is_empty());
    docs.reduce(|a, b| a + cr() + literal("<Br />") + cr() + b).unwrap_or_default()
}

fn based_on(kind: &str, name: &str) -> Doc {
    inline_tag("BasedOn", &[("type", kind.to_string().into())], literal(name))
}

fn character_style(name: &str) -> Doc {
    let has = |s: &str| name.contains(s);
    let mut attrs: Attrs = vec![("Self", format!("CharacterStyle/{name}").into()), ("Name", name.into())];
    match (has("Bold"), has("Italic")) {
        (true, true) => attrs.push(("FontStyle", "Bold Italic".into())),
        (true, false) => attrs.push(("FontStyle", "Bold".into())),
        (false, true) => attrs.push(("FontStyle", "Italic".into())),
        (false, false) => {}
    }
    if has("Strikeout") {
        attrs.push(("StrikeThru", "true".into()));
    }
    if has("Subscript") {
        attrs.push(("Position", "Subscript".into()));
    } else if has("Superscript") {
        attrs.push(("Position", "Superscript".into()));
    }
    if has("SmallCaps") {
        attrs.push(("Capitalization", "SmallCaps".into()));
    }
    let mut properties = vec![based_on("object", "$ID/NormalCharacterStyle")];
    if has("Code") {
        properties.push(monospace());
    }
    block_tag("CharacterStyle", &attrs, block_tag("Properties", &[], vcat(properties)))
}

fn monospace() -> Doc {
    inline_tag("AppliedFont", &[("type", "string".into())], literal("Courier New"))
}

fn object_style(name: &str) -> Doc {
    let attrs = [("Self", format!("ObjectStyle/{name}").into()), ("Name", name.into())];
    block_tag("ObjectStyle", &attrs, block_tag("Properties", &[], based_on("string", "$ID/None")))
}

fn paragraph_style(name: &str) -> Doc {
    let has = |s: &str| name.contains(s);
    let parts: Vec<&str> = name.split(" > ").collect();
    let count = |s: &str| parts.iter().filter(|p| **p == s).count();
    let (numbered, bullets) = (count("NumList"), count("BulList"));
    let lists = numbered + bullets;
    let innermost = parts.iter().rfind(|p| ["NumList", "BulList"].contains(p)).copied();
    // Quotations and definitions are indented by two steps, lists by one, the outermost level by one less.
    let indent = (2 * (count("Blockquote") + count("DefListDef")) + lists).saturating_sub(1) * 10;

    let mut attrs: Attrs = vec![("Self", format!("ParagraphStyle/{name}").into()), ("Name", name.into())];
    if innermost == Some("NumList") {
        attrs.push(("NumberingExpression", "^#.^t".into()));
        attrs.push(("NumberingLevel", numbered.to_string().into()));
    }
    if let Some(list) = innermost.filter(|_| !parts.contains(&"subParagraph")) {
        let kind = if list == "NumList" { "NumberedList" } else { "BulletList" };
        attrs.push(("BulletsAndNumberingListType", kind.into()));
    }
    attrs.push(("LeftIndent", indent.to_string().into()));
    if has("DefListTerm") {
        attrs.push(("BulletsAndNumberingListType", "BulletList".into()));
        attrs.push(("FontStyle", "Bold".into()));
    } else if has("TableHeader") {
        attrs.push(("FontStyle", "Bold".into()));
    }
    if has("RightAlign") && !has("CenterAlign") {
        attrs.push(("Justification", "RightAlign".into()));
    } else if has("CenterAlign") {
        attrs.push(("Justification", "CenterAlign".into()));
    } else if has("LeftAlign") {
        attrs.push(("Justification", "LeftAlign".into()));
    }
    let sizes = [("Header1", "36"), ("Header2", "30"), ("Header3", "24"), ("Header4", "18"), ("Header5", "14")];
    if let Some((_, size)) = sizes.iter().find(|(h, _)| has(h)) {
        attrs.push(("PointSize", (*size).into()));
    }

    let mut properties = vec![based_on("object", "$ID/NormalParagraphStyle")];
    if has("CodeBlock") {
        properties.push(monospace());
    }
    if innermost == Some("BulList") {
        let item = |tag, kind: &str, value: &str| inline_tag(tag, &[("type", kind.to_string().into())], literal(value));
        let tab = vcat([
            item("Alignment", "enumeration", "LeftAlign"),
            item("AlignmentCharacter", "string", "."),
            empty_tag("Leader", &[("type", "string".into())]),
            item("Position", "unit", &(lists * 10).to_string()),
        ]);
        let tab = block_tag("ListItem", &[("type", "record".into())], tab);
        properties.push(block_tag("TabList", &[("type", "list".into())], tab));
    }
    let formats = [
        ("lowerRoman", "i, ii, iii, iv..."),
        ("upperRoman", "I, II, III, IV..."),
        ("lowerAlpha", "a, b, c, d..."),
        ("upperAlpha", "A, B, C, D..."),
    ];
    if let Some((_, format)) = formats.iter().find(|(f, _)| has(f)) {
        properties.push(inline_tag("NumberingFormat", &[("type", "string".into())], literal(format)));
    }
    block_tag("ParagraphStyle", &attrs, block_tag("Properties", &[], vcat(properties)))
}

fn hyperlink(number: usize, url: &str) -> Doc {
    let (destination, declaration) = if url.starts_with('#') {
        (format!("HyperlinkTextDestination/{url}"), Doc::Empty)
    } else {
        let destination = format!("HyperlinkURLDestination/{}", url.replace(':', "%3a"));
        let attrs = [
            ("Self", destination.clone().into()),
            ("Name", "link".into()),
            ("DestinationURL", url.into()),
            ("DestinationUniqueKey", "1".into()),
        ];
        (destination, empty_tag("HyperlinkURLDestination", &attrs))
    };
    let attrs = [
        ("Self", format!("uf-{number}").into()),
        ("Name", url.into()),
        ("Source", format!("htss-{number}").into()),
        ("Visible", "false".into()),
        ("DestinationUniqueKey", "1".into()),
    ];
    let properties = vcat([
        inline_tag("BorderColor", &[("type", "enumeration".into())], literal("Black")),
        inline_tag("Destination", &[("type", "object".into())], text(&destination)),
    ]);
    declaration.above(block_tag("Hyperlink", &attrs, block_tag("Properties", &[], properties)))
}
