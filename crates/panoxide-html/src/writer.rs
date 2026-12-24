//! Rendering of blocks and inlines.

mod table;

use crate::attributes::{is_html4_attribute, is_html4_heading_attribute, is_html5_attribute};
use crate::buf::Buf;
use crate::Flavor;
use panoxide_ast::{Attr, Block, Caption, Inline, ListAttributes, ListNumberStyle, MathType, QuoteType, Target};
use panoxide_core::image::Dimension;
use panoxide_core::media::mime_type_for;
use panoxide_core::uri::decode_entities;
use panoxide_core::util::stringify;
use panoxide_core::walk::{walk_block, Visitor};
use panoxide_core::{
    ext, CaptionPosition, Env, Highlighting, HtmlMathMethod, ObfuscationMethod, ReferenceLocation, WrapOption,
    WriterOptions,
};
use panoxide_writer::{math_warning, not_rendered, sections::EMPTY_SLIDE_TITLE};
use std::fmt::Write;

/// Whether anything was written; elements that vanish leave no blank line behind.
type Written = bool;

/// Features used by a document, which decide what the template has to include.
#[derive(Debug, Clone, Copy, Default)]
pub struct Used {
    pub math: bool,
    pub quotes: bool,
    pub highlighting: bool,
    pub citations: bool,
    /// Space between entries of the bibliography, in em.
    pub entry_spacing: Option<i64>,
}

pub struct Writer<'a> {
    pub opts: &'a WriterOptions,
    pub env: &'a mut Env,
    pub flavor: Flavor,
    pub used: Used,
    /// Level of the headings that start a slide.
    pub slide_level: i64,
    pub out: Buf,
    html5: bool,
    /// Lines may be broken at spaces.
    wrap: bool,
    /// Rendered footnotes that have not been written yet.
    notes: Vec<Buf>,
    notes_written: usize,
    note_groups: usize,
    code_blocks: usize,
    /// Inside a stack of vertical reveal.js slides.
    in_stack: bool,
    incremental: bool,
    in_link: bool,
    /// Whether a `Div` that is not a section surrounds the current block.
    in_div: bool,
    /// In the table of contents, where reveal.js has a slash before identifiers.
    pub in_toc: bool,
}

impl<'a> Writer<'a> {
    pub fn new(opts: &'a WriterOptions, flavor: Flavor, env: &'a mut Env) -> Self {
        Writer {
            opts,
            env,
            flavor,
            used: Used::default(),
            slide_level: 0,
            out: Buf::default(),
            html5: flavor.is_html5(),
            wrap: opts.wrap == WrapOption::Auto || opts.standalone(),
            notes: Vec::new(),
            notes_written: 0,
            note_groups: 0,
            code_blocks: 0,
            in_stack: false,
            incremental: opts.incremental,
            in_link: false,
            in_div: false,
            in_toc: false,
        }
    }

    /// Runs `f` with an empty buffer and returns what it wrote.
    pub fn capture(&mut self, f: impl FnOnce(&mut Self)) -> Buf {
        let outer = std::mem::take(&mut self.out);
        f(self);
        std::mem::replace(&mut self.out, outer)
    }

    /// The document body: sections made by `make_sections` and remaining footnotes.
    pub fn body(&mut self, sections: &[Block]) {
        self.list(sections, true);
        if !self.notes.is_empty() {
            self.out.push("\n");
            self.footnotes(ReferenceLocation::EndOfDocument);
        }
    }

    // ------------------------------------------------------------ text

    /// Escapes text. Single spaces are places to break the line.
    fn text(&mut self, s: &str, quotes: bool) {
        let bytes = s.as_bytes();
        let mut start = 0;
        let mut i = 0;
        while i < bytes.len() {
            let entity = match bytes[i] {
                b'&' => "&amp;",
                b'<' => "&lt;",
                b'>' => "&gt;",
                b'"' if quotes => "&quot;",
                b'\'' if quotes => "&#39;",
                b' ' if self.wrap => {
                    let n = bytes[i..].iter().take_while(|&&b| b == b' ').count();
                    if n == 1 {
                        self.out.push(&s[start..i]);
                        self.out.brk();
                        start = i + 1;
                    }
                    i += n;
                    continue;
                }
                // ↔ and ↩ should not turn into emoji.
                0xe2 if !quotes && (s[i..].starts_with('\u{2194}') || s[i..].starts_with('\u{21a9}')) => {
                    i += 3;
                    self.out.push(&s[start..i]);
                    if !s[i..].starts_with('\u{fe0e}') {
                        self.out.push("\u{fe0e}");
                    }
                    self.out.seam();
                    start = i;
                    continue;
                }
                _ => {
                    i += 1;
                    continue;
                }
            };
            self.out.push(&s[start..i]);
            self.out.push(entity);
            i += 1;
            start = i;
        }
        self.out.push(&s[start..]);
    }

    /// Like [`Self::text`], but all spaces are fixed.
    fn verbatim(&mut self, s: &str, quotes: bool) {
        let wrap = std::mem::replace(&mut self.wrap, false);
        self.text(s, quotes);
        self.wrap = wrap;
    }

    fn space(&mut self) {
        if self.wrap {
            self.out.brk();
        } else {
            self.out.push(" ");
        }
    }

    // ------------------------------------------------------------ attributes

    /// ` name="value"`, where the line may be broken before the name.
    fn attr(&mut self, name: &str, value: &str) {
        self.raw_attr(name, |out| escape_attribute(value, out));
    }

    fn raw_attr(&mut self, name: &str, value: impl FnOnce(&mut Buf)) {
        if self.wrap {
            self.out.brk();
        } else {
            self.out.push(" ");
        }
        self.out.push(name);
        self.out.push("=\"");
        value(&mut self.out);
        self.out.push("\"");
    }

    fn id(&mut self, id: &str) {
        if !id.is_empty() {
            let id = self.prefixed_id(id);
            let slash = if self.in_toc && self.flavor == Flavor::RevealJs { "/" } else { "" };
            self.attr("id", &format!("{slash}{id}"));
        }
    }

    /// An identifier as written in the output. In HTML4 it has to start with a letter.
    fn prefixed_id(&self, id: &str) -> String {
        let prefix = &self.opts.identifier_prefix;
        match id.chars().next() {
            Some(c) if !self.html5 && !panoxide_core::util::is_alpha(c) => format!("{prefix}id_{id}"),
            _ => format!("{prefix}{id}"),
        }
    }

    /// URL of an identifier in the same document.
    fn anchor(&self, id: &str) -> String {
        match self.flavor {
            Flavor::RevealJs => format!("#/{id}"),
            _ => format!("#{}", self.prefixed_id(id)),
        }
    }

    fn classes<'c>(&mut self, classes: impl IntoIterator<Item = &'c str>) {
        let mut classes = classes.into_iter().filter(|c| !c.is_empty()).peekable();
        if classes.peek().is_some() {
            let mut seen: Vec<&str> = Vec::new();
            for c in classes {
                if !seen.contains(&c) {
                    seen.push(c);
                }
            }
            self.raw_attr("class", |out| {
                for (i, c) in seen.into_iter().enumerate() {
                    if i > 0 {
                        out.push(" ");
                    }
                    escape_attribute(c, out);
                }
            });
        }
    }

    fn key_value(&mut self, k: &str, v: &str) {
        if k.is_empty() || (self.flavor == Flavor::Epub2 && !is_html4_attribute(k)) {
        } else if !self.html5 || is_html5_attribute(k) {
            self.attr(k, v);
        } else {
            self.attr(&format!("data-{k}"), v);
        }
    }

    /// Attributes without identifier and classes; of repeated ones, the first is written.
    fn key_values(&mut self, kvs: &[(String, String)]) {
        self.key_values_except(kvs, |_| false);
    }

    fn key_values_except(&mut self, kvs: &[(String, String)], skip: impl Fn(&str) -> bool) {
        for (i, (k, v)) in kvs.iter().enumerate() {
            if !skip(k) && !kvs[..i].iter().any(|(earlier, _)| earlier == k) {
                self.key_value(k, v);
            }
        }
    }

    fn attrs(&mut self, Attr(id, classes, kvs): &Attr) {
        self.id(id);
        self.classes(classes.iter().map(String::as_str));
        self.key_values(kvs);
    }

    fn url(&mut self, name: &str, url: &str) {
        if self.html5 {
            self.attr(name, url);
        } else {
            self.attr(name, &escape_url(url));
        }
    }

    // ------------------------------------------------------------ inlines

    fn is_html_format(&self, format: &str) -> bool {
        const HTML4: &[&str] = &["html", "html4", "s5", "slidy", "slideous", "dzslides", "revealjs"];
        let is = |f: &&str| format.eq_ignore_ascii_case(f);
        HTML4.iter().any(is)
            || (self.html5 && is(&"html5"))
            || (self.flavor.is_epub() && (is(&"epub") || is(&self.opts.format.as_str())))
    }

    /// References to equations, which MathJax resolves.
    fn is_equation_reference(&self, format: &str, s: &str) -> bool {
        matches!(self.opts.html_math_method, HtmlMathMethod::MathJax(_))
            && matches!(format, "tex" | "latex")
            && (s.starts_with("\\ref{") || s.starts_with("\\eqref{"))
    }

    /// Raw TeX that is shown as math: environments.
    fn raw_math(&self, format: &str, s: &str) -> Option<MathType> {
        if !matches!(format, "tex" | "latex") {
            return None;
        }
        let shown = self.opts.html_math_method != HtmlMathMethod::Plain;
        let env = s.strip_prefix("\\begin{")?.split('}').next()?;
        (shown && MATH_ENVIRONMENTS.contains(&env)).then_some(MathType::DisplayMath)
    }

    /// Whether these inlines leave no trace in the output.
    fn vanish(&self, inlines: &[Inline]) -> bool {
        inlines.iter().all(|i| match i {
            Inline::RawInline(f, s) => {
                !self.is_html_format(f) && self.raw_math(f, s).is_none() && !self.is_equation_reference(f, s)
            }
            _ => false,
        })
    }

    pub fn inlines(&mut self, inlines: &[Inline]) {
        for i in inlines {
            self.inline(i);
        }
    }

    fn element(&mut self, name: &str, inlines: &[Inline]) {
        self.tagged(name, |_| {}, |w| w.inlines(inlines));
    }

    /// `<name attributes>contents</name>`
    fn tagged(&mut self, name: &str, attributes: impl FnOnce(&mut Self), contents: impl FnOnce(&mut Self)) {
        self.out.push("<");
        self.out.push(name);
        attributes(self);
        self.out.push(">");
        contents(self);
        self.out.push("</");
        self.out.push(name);
        self.out.push(">");
    }

    fn inline(&mut self, i: &Inline) {
        match i {
            Inline::Str(s) => self.text(s, false),
            Inline::Space => self.space(),
            Inline::SoftBreak => match self.opts.wrap {
                // A template does not keep empty lines made of these.
                WrapOption::Preserve if self.wrap && self.out.text().trim_end_matches(' ').ends_with('\n') => {}
                WrapOption::Preserve => self.out.push("\n"),
                _ => self.space(),
            },
            Inline::LineBreak => self.out.push("<br />\n"),
            Inline::Emph(v) => self.element("em", v),
            Inline::Underline(v) => self.element("u", v),
            Inline::Strong(v) => self.element("strong", v),
            Inline::Strikeout(v) => self.element("del", v),
            Inline::Superscript(v) => self.element("sup", v),
            Inline::Subscript(v) => self.element("sub", v),
            Inline::SmallCaps(v) => self.tagged("span", |w| w.classes(["smallcaps"]), |w| w.inlines(v)),
            Inline::Quoted(kind, v) => self.quoted(*kind, v),
            Inline::Cite(citations, v) => self.tagged(
                "span",
                |w| {
                    w.classes(["citation"]);
                    if w.html5 {
                        let ids: Vec<&str> = citations.iter().map(|c| c.id.as_str()).collect();
                        w.attr("data-cites", &ids.join(" "));
                    }
                },
                |w| w.inlines(v),
            ),
            Inline::Code(attr, s) => self.code(attr, s),
            Inline::Math(kind, tex) => self.math(*kind, tex),
            Inline::RawInline(format, s) => {
                if self.is_html_format(format) {
                    self.out.push(s);
                } else if let Some(kind) = self.raw_math(format, s) {
                    self.math(kind, s);
                } else if self.is_equation_reference(format, s) {
                    self.math(MathType::InlineMath, s);
                } else {
                    not_rendered(self.env, "RawInline", format, s);
                }
            }
            Inline::Link(attr, v, _) if self.in_link => self.span(attr, v),
            Inline::Link(attr, v, target) => self.link(attr, v, target),
            Inline::Image(attr, v, target) => self.image(attr, v, target),
            Inline::Note(blocks) => self.note(blocks),
            Inline::Span(attr, v) => self.span(attr, v),
        }
    }

    fn quoted(&mut self, kind: QuoteType, v: &[Inline]) {
        if self.opts.html_q_tags {
            self.used.quotes = true;
            if let [Inline::Span(attr, v)] = v {
                if attr.2.iter().any(|(k, _)| k == "cite") {
                    return self.tagged("q", |w| w.attrs(attr), |w| w.inlines(v));
                }
            }
            return self.element("q", v);
        }
        let (open, close) = match kind {
            QuoteType::SingleQuote => ("\u{2018}", "\u{2019}"),
            QuoteType::DoubleQuote => ("\u{201c}", "\u{201d}"),
        };
        self.text(open, false);
        self.inlines(v);
        self.text(close, false);
    }

    fn code(&mut self, attr: &Attr, s: &str) {
        let named = |class, tag| attr.1.iter().any(|c| c == class).then_some((class, tag));
        let semantic = named("sample", "samp").or_else(|| named("variable", "var"));
        if matches!(self.opts.highlighting, Highlighting::Style(_)) {
            let highlighted = panoxide_highlight::html_inline(attr, s, &self.opts.identifier_prefix);
            if let Some(h) = self.highlighted(highlighted) {
                let Some((_, tag)) = semantic else {
                    return self.highlighted_code(&h, &h.id, &h.attributes);
                };
                let outer = Attr(attr.0.clone(), Vec::new(), attr.2.clone());
                return self.tagged(tag, |w| w.attrs(&outer), |w| w.highlighted_code(&h, "", &[]));
            }
        }
        match semantic {
            None => self.tagged("code", |w| w.attrs(attr), |w| w.verbatim(s, false)),
            Some((class, tag)) => {
                let mut attr = attr.clone();
                attr.1.retain(|c| c != class);
                self.tagged(tag, |w| w.attrs(&attr), |w| w.text(s, false));
            }
        }
    }

    fn highlighted_code(&mut self, h: &panoxide_highlight::HtmlInline, id: &str, attributes: &[(String, String)]) {
        self.out.push("<code");
        self.classes([h.classes.as_str()]);
        if let Some(style) = &h.style {
            self.attr("style", style);
        }
        if !id.is_empty() {
            self.attr("id", id);
        }
        self.key_values(attributes);
        self.out.push(">");
        self.out.push(&h.body);
        self.out.push("</code>");
    }

    fn highlighted<T>(&mut self, result: Result<Option<T>, String>) -> Option<T> {
        match result {
            Ok(h) => {
                self.used.highlighting |= h.is_some();
                h
            }
            Err(e) => {
                self.env.warn(format!("Could not highlight code block:\n{e}"));
                None
            }
        }
    }

    fn math(&mut self, kind: MathType, tex: &str) {
        self.used.math = true;
        let class = match kind {
            MathType::InlineMath => "math inline",
            MathType::DisplayMath => "math display",
        };
        let inline = kind == MathType::InlineMath;
        match &self.opts.html_math_method {
            HtmlMathMethod::WebTeX(url) => {
                let style = if inline { "\\textstyle " } else { "\\displaystyle " };
                let tex = tex.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r'));
                self.out.push("<img");
                self.attr("style", "vertical-align:middle");
                self.attr("src", &format!("{url}{}", encode_query(&format!("{style}{tex}"))));
                self.attr("alt", tex);
                self.attr("title", tex);
                self.classes([class]);
                self.out.push(" />");
            }
            HtmlMathMethod::GladTeX => {
                self.tagged(
                    "eq",
                    |w| w.attr("env", if inline { "math" } else { "displaymath" }),
                    |w| w.text(tex, false),
                );
            }
            HtmlMathMethod::MathJax(_) => {
                let (open, close) = if inline { ("\\(", "\\)") } else { ("\\[", "\\]") };
                self.tagged(
                    "span",
                    |w| w.classes([class]),
                    |w| {
                        w.out.push(open);
                        w.text(tex, true);
                        w.out.push(close);
                    },
                );
            }
            HtmlMathMethod::KaTeX(_) => {
                self.tagged("span", |w| w.classes([class]), |w| w.text(tex, true));
            }
            HtmlMathMethod::MathML => match panoxide_math::tex_to_mathml(kind, tex, true) {
                Ok(xml) => self.out.push(&xml),
                Err(e) => self.tex_fallback(class, inline, tex, &e),
            },
            HtmlMathMethod::Plain => match panoxide_math::tex_to_inlines(kind, tex) {
                Ok(v) => self.tagged("span", |w| w.classes([class]), |w| w.inlines(&v)),
                Err(e) => self.tex_fallback(class, inline, tex, &e),
            },
        }
    }

    /// Shows the TeX source of a formula that cannot be converted.
    fn tex_fallback(&mut self, class: &str, inline: bool, tex: &str, error: &str) {
        self.env.warn(math_warning(tex, error));
        let delimiter = if inline { "$" } else { "$$" };
        self.tagged(
            "span",
            |w| w.classes([class]),
            |w| {
                w.out.push(delimiter);
                w.text(tex, false);
                w.out.push(delimiter);
            },
        );
    }

    fn link(&mut self, attr: &Attr, v: &[Inline], Target(url, title): &Target) {
        if let (Some(address), true) =
            (url.strip_prefix("mailto:"), self.opts.email_obfuscation != ObfuscationMethod::None)
        {
            return self.obfuscated_link(attr, v, url, address);
        }
        self.out.push("<a");
        match url.strip_prefix('#') {
            Some(anchor) => {
                let url = self.anchor(anchor);
                self.url("href", &url);
            }
            None => self.url("href", url),
        }
        self.attrs(attr);
        if !title.is_empty() && !url.starts_with("mailto:") {
            self.attr("title", title);
        }
        self.out.push(">");
        self.link_text(v);
        self.out.push("</a>");
    }

    /// Links do not nest; inner ones become spans.
    fn link_text(&mut self, v: &[Inline]) {
        let outer = std::mem::replace(&mut self.in_link, true);
        self.inlines(v);
        self.in_link = outer;
    }

    fn obfuscated_link(&mut self, attr: &Attr, v: &[Inline], url: &str, address: &str) {
        let Attr(id, classes, kvs) = attr;
        let javascript = self.opts.email_obfuscation == ObfuscationMethod::JavaScript;
        let wrap = std::mem::replace(&mut self.wrap, false);
        let text = self.capture(|w| w.link_text(v)).into_text();
        self.wrap = wrap;
        let text = obfuscate_markup(&text);
        if !javascript {
            self.out.push("<a");
            self.raw_attr("href", |out| out.push(&obfuscate(url)));
            self.id(id);
            self.classes(std::iter::once("email").chain(classes.iter().map(String::as_str).filter(|c| *c != "email")));
            self.key_values(kvs);
            self.out.push(">");
            self.out.push(&text);
            return self.out.push("</a>");
        }
        let (name, domain) = address.split_once('@').unwrap_or((address, ""));
        let readable = format!("{name} at {}", domain.replace('.', " dot "));
        let (link_text, alternative) = if stringify(v) == address {
            ("e".to_string(), obfuscate(&readable))
        } else {
            let shown = format!("'{}'", text.replace("</", "<\\/"));
            (shown, format!("{text}{}", obfuscate(&format!(" ({readable})"))))
        };
        let mut attributes = Buf::default();
        for c in classes {
            attributes.push(" ");
            escape_attribute(c, &mut attributes);
        }
        let id = Some(("id", id.as_str())).filter(|(_, id)| !id.is_empty());
        for (k, v) in id.into_iter().chain(kvs.iter().map(|(k, v)| (k.as_str(), v.as_str()))) {
            attributes.push("\" ");
            attributes.push(k);
            attributes.push("=\"");
            escape_attribute(v, &mut attributes);
        }
        let attributes = attributes.into_text();
        self.out.push("<script");
        self.attr("type", "text/javascript");
        self.out.push(">");
        self.out.begin_flush();
        self.out.push(&format!(
            "\n<!--\nh='{}';a='{}';n='{}';e=n+a+h;\n\
             document.write('<a h'+'ref'+'=\"ma'+'ilto'+':'+e+'\" clas'+'s=\"em' + 'ail{attributes}\">'+{link_text}+'<\\/'+'a'+'>');\n\
             // -->\n",
            obfuscate(domain),
            obfuscate("@"),
            obfuscate(name),
        ));
        self.out.end_flush();
        self.out.push("</script><noscript>");
        self.out.push(&alternative);
        self.out.push("</noscript>");
    }

    fn image(&mut self, attr: &Attr, v: &[Inline], Target(url, title): &Target) {
        let alt = stringify(v);
        let media = media_kind(url);
        self.out.push("<");
        self.out.push(media.unwrap_or("img"));
        self.url(if self.flavor == Flavor::RevealJs { "data-src" } else { "src" }, url);
        if !title.is_empty() {
            self.attr("title", title);
        }
        self.id(&attr.0);
        self.classes(attr.1.iter().map(String::as_str));
        self.image_attributes(&attr.2);
        match media {
            None => {
                let described = attr.2.iter().any(|(k, _)| k == "alt");
                if !described && (!v.is_empty() || self.flavor.is_epub()) {
                    self.attr("alt", &alt);
                }
                self.out.push(" />");
            }
            Some("embed") => self.out.push(" />"),
            Some(name) => {
                self.attr("controls", "");
                self.out.push(">");
                self.out.push("<a");
                self.url("href", url);
                self.out.push(">");
                if v.is_empty() {
                    self.out.push(if name == "video" { "Video" } else { "Audio" });
                } else {
                    self.text(&alt, true);
                }
                self.out.push("</a></");
                self.out.push(name);
                self.out.push(">");
            }
        }
    }

    /// Relative and physical sizes go to the `style`, pixels to attributes of their own.
    fn image_attributes(&mut self, kvs: &[(String, String)]) {
        let dimension = |name: &str| kvs.iter().find(|(k, _)| k == name).and_then(|(_, v)| Dimension::parse(v));
        let mut styles: Vec<String> = kvs.iter().filter(|(k, _)| k == "style").map(|(_, v)| v.clone()).collect();
        let sizes = ["width", "height"].map(|name| (name, dimension(name)));
        for (name, dim) in &sizes {
            if let Some(size) = dim.as_ref().and_then(css_size) {
                styles.push(format!("{name}:{size}"));
            }
        }
        if !styles.is_empty() {
            self.attr("style", &styles.join(";"));
        }
        self.key_values_except(kvs, |k| matches!(k, "style" | "width" | "height"));
        for (name, dim) in sizes {
            if let Some(Dimension::Pixel(n)) = dim {
                self.attr(name, &n.to_string());
            }
        }
    }

    /// A `Span`. Some classes select an element of their own; as in pandoc,
    /// classes before the first of these are lost, and later ones are reversed.
    fn span(&mut self, attr: &Attr, v: &[Inline]) {
        let Attr(id, classes, kvs) = attr;
        let is_element = |c: &str| matches!(c, "kbd" | "mark" | "dfn" | "abbr" | "underline" | "smallcaps");
        let has = |c: &str| classes.iter().any(|x| x == c);
        let style: String = [
            ("csl-no-emph", "font-style:normal;"),
            ("csl-no-strong", "font-weight:normal;"),
            ("csl-no-smallcaps", "font-variant:normal;"),
        ]
        .into_iter()
        .filter_map(|(c, css)| has(c).then_some(css))
        .collect();
        let mut elements: Vec<&str> = Vec::new();
        let mut kept: Vec<&str> = Vec::new();
        match classes.iter().position(|c| is_element(c)) {
            Some(first) => {
                for c in &classes[first..] {
                    if is_element(c) {
                        elements.push(c);
                    } else {
                        kept.insert(0, c);
                    }
                }
            }
            None => {
                let displayed = ["csl-block", "csl-left-margin", "csl-right-inline", "csl-indent"];
                let block = id.is_empty() && kvs.is_empty() && classes.len() == 1 && displayed.into_iter().any(has);
                elements.push(if block { "div" } else { "span" });
                let styles = ["csl-no-emph", "csl-no-strong", "csl-no-smallcaps"];
                kept.extend(classes.iter().map(String::as_str).filter(|c| !styles.contains(c)));
            }
        }
        let tags: Vec<&str> = elements
            .iter()
            .map(|e| match *e {
                "underline" => "u",
                "smallcaps" => "span",
                e => e,
            })
            .collect();
        for (i, (element, tag)) in elements.iter().zip(&tags).enumerate() {
            self.out.push("<");
            self.out.push(tag);
            if *element == "smallcaps" {
                self.classes(["smallcaps"]);
            }
            if i == 0 {
                self.id(id);
                self.classes(kept.iter().copied());
                if !style.is_empty() {
                    self.attr("style", &style);
                }
                self.key_values_except(kvs, |k| k == "style" && !style.is_empty());
            }
            self.out.push(">");
        }
        self.inlines(v);
        for tag in tags.iter().rev() {
            self.out.push("</");
            self.out.push(tag);
            self.out.push(">");
        }
    }

    // ------------------------------------------------------------ footnotes

    fn note(&mut self, blocks: &[Block]) {
        let n = self.notes_written + self.notes.len() + 1;
        // Notes inside of notes are dropped, but still get a reference.
        let pending = self.notes.len();
        let wrap = std::mem::replace(&mut self.wrap, self.opts.wrap == WrapOption::Auto || self.opts.standalone());
        let contents = self.capture(|w| w.note_contents(n, blocks));
        self.wrap = wrap;
        self.notes.truncate(pending);
        self.notes.push(contents);
        // Unlike in other links, the prefix is part of this one in reveal.js too.
        let slash = if self.flavor == Flavor::RevealJs { "/" } else { "" };
        let href = format!("#{slash}{}", self.prefixed_id(&format!("fn{n}")));
        self.out.push("<a");
        self.attr("href", &href);
        self.classes(["footnote-ref"]);
        self.id(&format!("fnref{n}"));
        self.role("doc-noteref", "noteref");
        if self.flavor.is_epub() {
            self.out.push(&format!(">{n}</a>"));
        } else {
            self.out.push(&format!("><sup>{n}</sup></a>"));
        }
    }

    /// The ARIA role, or the EPUB type in EPUB 3.
    fn role(&mut self, role: &str, epub_type: &str) {
        if self.flavor == Flavor::Epub3 {
            self.attr("epub:type", epub_type);
        }
        if self.html5 {
            self.attr("role", role);
        }
    }

    fn note_contents(&mut self, n: usize, blocks: &[Block]) {
        match self.flavor {
            Flavor::Epub2 => return self.epub2_note(n, blocks),
            Flavor::Epub3 => return self.epub3_note(n, blocks),
            _ => {}
        }
        self.out.push("<li");
        self.id(&format!("fn{n}"));
        self.out.push(">");
        if let Some((last, init)) = blocks.split_last() {
            if self.list(init, false) {
                self.out.push("\n");
            }
            match last {
                Block::Para(v) => {
                    self.out.push("<p>");
                    self.inlines(v);
                    self.backlink(n);
                    self.out.push("</p>");
                }
                Block::Plain(v) => {
                    self.inlines(v);
                    self.backlink(n);
                }
                b => {
                    if self.list(std::slice::from_ref(b), false) {
                        self.out.push("\n");
                    }
                    self.backlink(n);
                }
            }
        }
        self.out.push("</li>");
    }

    fn epub3_note(&mut self, n: usize, blocks: &[Block]) {
        self.out.push("<aside");
        self.role("doc-footnote", "footnote");
        self.id(&format!("fn{n}"));
        self.out.push(">\n");
        self.list(blocks, false);
        self.out.push("\n</aside>");
    }

    /// Starts with a numbered link to the reference.
    fn epub2_note(&mut self, n: usize, blocks: &[Block]) {
        self.out.push("<div");
        self.id(&format!("fn{n}"));
        self.out.push(">\n");
        let (paragraph, first, rest) = match blocks {
            [Block::Para(v), rest @ ..] => (true, Some(v), rest),
            [Block::Plain(v), rest @ ..] => (false, Some(v), rest),
            _ => (true, None, blocks),
        };
        if paragraph {
            self.out.push("<p>");
        }
        self.out.push("<a");
        self.attr("href", &self.anchor(&format!("fnref{n}")));
        self.classes(["footnote-back"]);
        self.out.push(&format!(">{n}</a>."));
        if let Some(v) = first {
            self.space();
            self.inlines(v);
        }
        if paragraph {
            self.out.push("</p>");
        }
        if !rest.is_empty() {
            self.out.push("\n");
            self.list(rest, false);
        }
        self.out.push("\n</div>");
    }

    fn backlink(&mut self, n: usize) {
        let href = self.anchor(&format!("fnref{n}"));
        self.out.push("<a");
        self.attr("href", &href);
        self.classes(["footnote-back"]);
        if self.html5 {
            self.attr("role", "doc-backlink");
        }
        self.out.push(">\u{21a9}\u{fe0e}</a>");
    }

    /// Writes the pending footnotes.
    fn footnotes(&mut self, location: ReferenceLocation) {
        let notes = std::mem::take(&mut self.notes);
        self.note_groups += 1;
        let class = match location {
            ReferenceLocation::EndOfBlock => "footnotes-end-of-block",
            ReferenceLocation::EndOfSection => "footnotes-end-of-section",
            ReferenceLocation::EndOfDocument => "footnotes-end-of-document",
        };
        let at_end = location == ReferenceLocation::EndOfDocument;
        let tag = match self.html5 {
            false => "div",
            true if at_end || self.flavor.is_epub() => "section",
            true => "aside",
        };
        self.out.push("<");
        self.out.push(tag);
        if self.html5 {
            match self.note_groups {
                1 => self.id("footnotes"),
                n => self.id(&format!("footnotes-{n}")),
            }
            self.classes(["footnotes", class]);
            match at_end {
                _ if self.flavor.is_epub() => self.attr("epub:type", "footnotes"),
                true => self.attr("role", "doc-endnotes"),
                false => self.attr("role", "doc-footnote"),
            }
        } else if self.flavor.is_slides() {
            self.classes(["footnotes", "slide"]);
        } else {
            self.classes(["footnotes", class]);
        }
        self.out.push(">\n");
        if location != ReferenceLocation::EndOfBlock {
            self.out.push("<hr />\n");
        }
        if !self.flavor.is_epub() {
            self.out.push("<ol");
            if self.notes_written > 0 {
                let start = (self.notes_written + 1).to_string();
                self.attr("start", &start);
            }
            self.out.push(">\n");
        }
        for n in &notes {
            self.out.append(n);
            self.out.push("\n");
        }
        self.notes_written += notes.len();
        if !self.flavor.is_epub() {
            self.out.push("</ol>\n");
        }
        self.out.push("</");
        self.out.push(tag);
        self.out.push(">");
    }

    // ------------------------------------------------------------ blocks

    /// Blocks separated by newlines. With `notes`, footnotes follow the
    /// blocks that refer to them if `--reference-location=block`.
    fn list(&mut self, blocks: &[Block], notes: bool) -> Written {
        self.separated(blocks, "\n", notes)
    }

    fn separated(&mut self, blocks: &[Block], sep: &str, notes: bool) -> Written {
        let mut written = false;
        for b in blocks {
            let start = self.out.pos();
            if written {
                self.out.push(sep);
            }
            let shown = match b {
                Block::Div(Attr(_, classes, _), step) if classes.first().is_some_and(|c| c == STEP) => {
                    self.step(step, sep)
                }
                b => self.block(b),
            };
            let noted = self.out.pos();
            if notes {
                self.notes_after_block();
            }
            if shown || self.out.pos() != noted {
                written = true;
            } else {
                self.out.truncate(start);
            }
        }
        written
    }

    /// The part of a slide after a pause.
    fn step(&mut self, bs: &[Block], sep: &str) -> Written {
        self.out.push(match self.flavor {
            Flavor::RevealJs => "<div class=\"fragment\">",
            _ => "<div class=\"incremental\">",
        });
        self.out.push(sep);
        if self.separated(bs, sep, true) {
            self.out.push(sep);
        }
        self.out.push("</div>");
        true
    }

    pub fn blocks(&mut self, blocks: &[Block]) -> Written {
        self.list(blocks, false)
    }

    pub fn block(&mut self, b: &Block) -> Written {
        match b {
            Block::Plain(v) => {
                if self.vanish(v) {
                    return false;
                }
                self.inlines(v);
            }
            Block::Para(v) => {
                if self.vanish(v) && !(v.is_empty() && self.opts.has(ext::EMPTY_PARAGRAPHS)) {
                    return false;
                }
                self.element("p", v);
            }
            Block::LineBlock(lines) => self.tagged(
                "div",
                |w| w.classes(["line-block"]),
                |w| {
                    for (i, line) in lines.iter().enumerate() {
                        if i > 0 {
                            w.out.push("<br />\n");
                        }
                        w.inlines(line);
                    }
                },
            ),
            Block::CodeBlock(attr, code) => self.code_block(attr, code),
            Block::RawBlock(format, s) => {
                if self.is_html_format(format) {
                    self.out.push(s);
                } else if let Some(kind) = self.raw_math(format, s) {
                    self.math(kind, s);
                } else {
                    not_rendered(self.env, "RawBlock", format, s);
                    return false;
                }
            }
            Block::BlockQuote(bs) => {
                // A list in a block quote is incremental if others are not, and vice versa.
                if let (true, [Block::BulletList(_) | Block::OrderedList(..) | Block::DefinitionList(_)]) =
                    (self.flavor.is_slides(), bs.as_slice())
                {
                    self.incremental = !self.incremental;
                    let written = self.block(&bs[0]);
                    self.incremental = !self.incremental;
                    return written;
                }
                self.out.push("<blockquote>\n");
                self.blocks(bs);
                self.out.push("\n</blockquote>");
            }
            Block::BulletList(items) => {
                let tasks = items.iter().all(|i| task(i).is_some());
                self.open_list("ul", |w| {
                    if w.incremental_class() {
                        w.classes(["incremental"]);
                    }
                    if tasks {
                        w.classes(["task-list"]);
                    }
                });
                self.items(items);
                self.out.push("</ul>");
            }
            Block::OrderedList(ListAttributes(start, style, _), items) => {
                self.open_list("ol", |w| {
                    if w.incremental_class() {
                        w.classes(["incremental"]);
                    }
                    if *start != 1 {
                        w.attr("start", &start.to_string());
                    }
                    if *style == ListNumberStyle::Example {
                        w.classes(["example"]);
                    }
                    if let Some((html5, css)) = list_style(*style) {
                        match w.html5 {
                            true => w.attr("type", html5),
                            false => w.attr("style", &format!("list-style-type: {css}")),
                        }
                    }
                });
                self.items(items);
                self.out.push("</ol>");
            }
            Block::DefinitionList(items) => self.definition_list(items),
            Block::Header(level, attr, title) => self.heading(*level, attr, title, false),
            Block::HorizontalRule => self.out.push("<hr />"),
            Block::Table(..) => self.table(b),
            Block::Figure(attr, caption, bs) => self.figure(attr, caption, bs),
            Block::Div(attr, bs) => return self.div(attr, bs),
        }
        true
    }

    fn code_block(&mut self, attr: &Attr, code: &str) {
        let has = |c: &str| attr.1.iter().any(|x| x == c);
        let literate = self.opts.has(ext::LITERATE_HASKELL) && has("haskell") && has("literate");
        let bird_tracks = || code.split_terminator('\n').map(|l| format!("> {l}\n")).collect::<String>();
        if matches!(self.opts.highlighting, Highlighting::Style(_)) && self.highlighted_block(attr, code, literate) {
            return;
        }
        // For highlight.js, the attributes are on the inner element.
        let highlight_js = self.flavor == Flavor::RevealJs && self.opts.highlighting == Highlighting::Idiomatic;
        self.out.push("<pre");
        if !highlight_js {
            self.attrs(attr);
        }
        self.out.push(">");
        self.out.begin_flush();
        self.out.push("<code");
        if highlight_js {
            let wrap = std::mem::replace(&mut self.wrap, false);
            self.id(&attr.0);
            if let Some((language, others)) = attr.1.split_first() {
                let language = format!("language-{language}");
                self.classes([language.as_str()].into_iter().chain(others.iter().map(String::as_str)));
            }
            self.key_values(&attr.2);
            self.wrap = wrap;
        }
        self.out.push(">");
        if literate {
            self.verbatim(&bird_tracks(), true);
        } else {
            self.verbatim(code, true);
        }
        self.out.push("</code>");
        self.out.end_flush();
        self.out.push("</pre>");
    }

    fn highlighted_block(&mut self, attr: &Attr, code: &str, literate: bool) -> bool {
        let mut attr = attr.clone();
        if attr.0.is_empty() {
            self.code_blocks += 1;
            attr.0 = format!("cb{}", self.code_blocks);
        }
        let tracks;
        let mut code = code;
        if literate {
            for c in attr.1.iter_mut().filter(|c| *c == "haskell") {
                *c = "literatehaskell".into();
            }
            tracks = code.split_terminator('\n').map(|l| format!("> {l}\n")).collect::<String>();
            code = &tracks;
        }
        let prefix = &self.opts.identifier_prefix;
        let highlighted = panoxide_highlight::html_block(&attr, code, prefix, !self.html5);
        let Some(h) = self.highlighted(highlighted) else { return false };
        self.out.push("<div");
        self.classes(["sourceCode"]);
        self.attr("id", &h.container.0);
        self.key_values(&h.container.2);
        self.out.push("><pre");
        self.classes([h.pre_classes.as_str()]);
        self.out.push(">");
        self.out.begin_flush();
        let wrap = std::mem::replace(&mut self.wrap, false);
        self.out.push("<code");
        self.classes([h.code_classes.as_str()]);
        if let Some(style) = &h.code_style {
            self.attr("style", style);
        }
        self.out.push(">");
        self.out.push(&h.body);
        self.out.push("</code>");
        self.wrap = wrap;
        self.out.end_flush();
        self.out.push("</pre></div>");
        true
    }

    /// Lists shown step by step are marked on the list; reveal.js marks the items.
    fn incremental_class(&self) -> bool {
        self.incremental && self.flavor != Flavor::RevealJs
    }

    fn open_list(&mut self, tag: &str, attributes: impl FnOnce(&mut Self)) {
        self.out.push("<");
        self.out.push(tag);
        attributes(self);
        self.out.push(">\n");
    }

    /// `<li>`, `<dt>` or `<dd>`
    fn open_item(&mut self, tag: &str) {
        self.out.push("<");
        self.out.push(tag);
        if self.incremental && self.flavor == Flavor::RevealJs {
            self.classes(["fragment"]);
        }
        self.out.push(">");
    }

    fn items(&mut self, items: &[Vec<Block>]) {
        for item in items {
            self.open_item("li");
            match task(item) {
                Some((checked, inlines)) => self.task(checked, inlines, item),
                None => {
                    self.blocks(item);
                }
            }
            self.out.push("</li>\n");
        }
    }

    fn task(&mut self, checked: bool, inlines: &[Inline], item: &[Block]) {
        let para = matches!(item[0], Block::Para(_));
        self.out.push(if para { "<p><label><input" } else { "<label><input" });
        self.attr("type", "checkbox");
        if checked {
            self.attr("checked", "");
        }
        self.out.push(" />");
        self.inlines(inlines);
        self.out.push(if para { "</label></p>" } else { "</label>" });
        if item.len() > 1 {
            self.out.push("\n");
            self.blocks(&item[1..]);
        }
    }

    fn definition_list(&mut self, items: &[(Vec<Inline>, Vec<Vec<Block>>)]) {
        self.open_list("dl", |w| {
            if w.incremental_class() {
                w.classes(["incremental"]);
            }
        });
        for (term, definitions) in items {
            self.open_item("dt");
            self.inlines(term);
            self.out.push("</dt>\n");
            for (i, d) in definitions.iter().enumerate() {
                if i > 0 {
                    self.out.push("\n");
                }
                self.open_item("dd");
                self.out.push("\n");
                self.blocks(d);
                self.out.push("\n</dd>");
            }
            self.out.push("\n");
        }
        self.out.push("</dl>");
    }

    /// A heading. The identifier comes last if it was `moved` from the section.
    fn heading(&mut self, level: i64, Attr(id, classes, kvs): &Attr, title: &[Inline], moved: bool) {
        let tag = if (1..=6).contains(&level) { format!("h{level}") } else { "p".into() };
        self.out.push("<");
        self.out.push(&tag);
        if !moved {
            self.id(id);
        }
        let extra = (level > 6).then_some("heading");
        self.classes(extra.into_iter().chain(classes.iter().map(String::as_str)));
        let html5 = self.html5;
        self.key_values_except(kvs, |k| !html5 && !is_html4_heading_attribute(k));
        if moved {
            self.id(id);
        }
        self.out.push(">");
        let number = kvs.iter().find(|(k, _)| k == "number").map(|(_, v)| v.as_str());
        self.section_number(number, classes, "header-section-number");
        self.inlines(title);
        self.out.push("</");
        self.out.push(&tag);
        self.out.push(">");
    }

    pub fn section_number(&mut self, number: Option<&str>, classes: &[String], class: &str) {
        if let (true, Some(number)) = (self.opts.number_sections, number) {
            if !classes.iter().any(|c| c == "unnumbered") {
                self.tagged("span", |w| w.classes([class]), |w| w.text(number, false));
                self.space();
            }
        }
    }

    fn figure(&mut self, attr: &Attr, Caption(_, caption): &Caption, bs: &[Block]) {
        let tag = if self.html5 { "figure" } else { "div" };
        self.out.push("<");
        self.out.push(tag);
        if !self.html5 {
            self.classes(["float"]);
        }
        self.attrs(attr);
        self.out.push(">\n");
        let above = self.opts.figure_caption_position == CaptionPosition::Above;
        if above {
            self.figure_caption(caption, bs, "", "\n");
        }
        self.blocks(bs);
        if !above {
            self.figure_caption(caption, bs, "\n", "");
        }
        self.out.push("\n</");
        self.out.push(tag);
        self.out.push(">");
    }

    fn figure_caption(&mut self, caption: &[Block], bs: &[Block], before: &str, after: &str) {
        if caption.is_empty() {
            return;
        }
        self.out.push(before);
        // Screen readers would read the text twice if it repeats the image description.
        let repeated = match bs {
            [Block::Plain(v)] => match v.as_slice() {
                [Inline::Image(attr, v, _)] => match attr.2.iter().find(|(k, _)| k == "alt") {
                    Some((_, alt)) => *alt == text_of_blocks(caption),
                    None => stringify(v) == text_of_blocks(caption),
                },
                _ => false,
            },
            _ => false,
        };
        let tag = if self.html5 { "figcaption" } else { "div" };
        self.tagged(
            tag,
            |w| {
                if !w.html5 {
                    w.classes(["figcaption"]);
                } else if repeated {
                    w.attr("aria-hidden", "true");
                }
            },
            |w| {
                w.blocks(caption);
            },
        );
        self.out.push(after);
    }

    fn div(&mut self, attr: &Attr, bs: &[Block]) -> Written {
        let Attr(id, classes, kvs) = attr;
        let has = |c: &str| classes.iter().any(|x| x == c);
        let titled = classes.first().is_some_and(|c| c == "section") && matches!(bs.first(), Some(Block::Header(..)));
        let wrapper = kvs.iter().any(|(k, v)| k == "wrapper" && v == "1");
        if (id == "refs" || has("csl-bib-body")) && !titled && !wrapper {
            self.used.citations = true;
            let spacing = kvs.iter().find(|(k, _)| k == "entry-spacing");
            self.used.entry_spacing = spacing.and_then(|(_, v)| v.parse().ok());
        }
        if let ([only], true, false) = (bs, wrapper && !is_step(bs), titled) {
            let kvs = kvs.iter().filter(|(k, _)| k != "wrapper").cloned().collect();
            self.unwrapped(&Attr(id.clone(), classes.clone(), kvs), only);
            return true;
        }
        if has("csl-entry") && !titled {
            // Entries of a bibliography are written without paragraphs.
            struct Plain;
            impl Visitor for Plain {
                fn block(&mut self, b: &mut Block) {
                    if let Block::Para(v) = b {
                        *b = Block::Plain(std::mem::take(v));
                    }
                }
            }
            let mut plain = bs.to_vec();
            Plain.blocks(&mut plain);
            if plain != bs {
                return self.div(attr, &plain);
            }
        }
        if titled {
            self.section(attr, bs);
            return true;
        }
        if has("notes") {
            return self.speaker_notes(attr, bs);
        }
        if has("section") {
            self.section(attr, bs);
            return true;
        }
        if has("incremental") || has("nonincremental") {
            let outer = std::mem::replace(&mut self.incremental, has("incremental"));
            let written = if self.flavor.is_slides() {
                // The class only has an effect on lists; what is left may be nothing.
                let rest = classes.iter().filter(|c| *c != "incremental" && *c != "nonincremental").cloned();
                let attr = Attr(id.clone(), rest.collect(), kvs.clone());
                if attr.is_empty() {
                    self.blocks(bs)
                } else {
                    self.div(&attr, bs)
                }
            } else {
                self.container(attr, bs)
            };
            self.incremental = outer;
            return written;
        }
        self.container(attr, bs)
    }

    /// A `Div` that is neither a section nor changes how lists are shown.
    fn container(&mut self, attr: &Attr, bs: &[Block]) -> Written {
        let Attr(id, classes, kvs) = attr;
        let has = |c: &str| classes.iter().any(|x| x == c);
        self.out.push("<div");
        let width = kvs.iter().find(|(k, _)| k == "width").filter(|_| has("column"));
        self.id(id);
        self.classes(classes.iter().map(String::as_str));
        if let Some((_, width)) = width {
            self.key_values_except(kvs, |k| k == "width");
            if !kvs.iter().any(|(k, _)| k == "style") {
                self.attr("style", &format!("width:{width};"));
            }
        } else {
            self.key_values(kvs);
        }
        self.role_of_bibliography(attr);
        self.out.push(">\n");
        // Columns are not separated by white space, which would be visible.
        let outer = std::mem::replace(&mut self.in_div, true);
        self.separated(bs, if has("columns") { "" } else { "\n" }, false);
        self.in_div = outer;
        self.out.push("\n</div>");
        true
    }

    fn role_of_bibliography(&mut self, Attr(id, classes, kvs): &Attr) {
        let has = |c: &str| classes.iter().any(|x| x == c);
        if self.html5 && !kvs.iter().any(|(k, _)| k == "role") {
            if id == "refs" || has("csl-bib-body") {
                self.attr("role", "list");
            } else if has("csl-entry") {
                self.attr("role", "listitem");
            }
        }
    }

    /// The only block in a `Div` with `wrapper="1"`, which takes over its attributes.
    fn unwrapped(&mut self, attr: &Attr, b: &Block) {
        match b {
            Block::Plain(v) => {
                for i in v {
                    let out = self.capture(|w| w.inline(i));
                    match i {
                        Inline::Str(_) | Inline::Space | Inline::SoftBreak | Inline::RawInline(..) => {
                            self.out.append(&out)
                        }
                        _ => self.with_attrs(out, attr),
                    }
                }
            }
            b => {
                let out = self.capture(|w| {
                    w.block(b);
                });
                match b {
                    Block::RawBlock(..) => self.out.append(&out),
                    _ => self.with_attrs(out, attr),
                }
            }
        }
    }

    /// Appends an element with more attributes in its start tag.
    fn with_attrs(&mut self, element: Buf, attr: &Attr) {
        let text = element.text();
        let mut quoted = false;
        let end = text.starts_with('<').then(|| {
            text.bytes().position(|b| {
                quoted ^= b == b'"';
                b == b'>' && !quoted
            })
        });
        let Some(Some(mut end)) = end else { return self.out.append(&element) };
        if text[..end].ends_with(" /") {
            end -= 2;
        }
        let (start, rest) = element.split_at(end);
        self.out.append(&start);
        self.attrs(attr);
        self.out.append(&rest);
    }

    fn speaker_notes(&mut self, attr: &Attr, bs: &[Block]) -> Written {
        let outer = std::mem::replace(&mut self.incremental, false);
        let start = self.out.pos();
        let mut close = "\n</div>";
        match self.flavor {
            Flavor::RevealJs => {
                self.out.push("<aside");
                self.attrs(attr);
                close = "\n</aside>";
            }
            flavor => {
                self.out.push("<div");
                self.attrs(attr);
                if flavor == Flavor::DzSlides {
                    self.attr("role", "note");
                }
            }
        }
        self.out.push(">\n");
        self.blocks(bs);
        self.out.push(close);
        self.incremental = outer;
        if matches!(self.flavor, Flavor::S5 | Flavor::Slidy | Flavor::Slideous) {
            self.out.truncate(start);
            return false;
        }
        true
    }

    // ------------------------------------------------------------ sections

    fn section(&mut self, attr: &Attr, bs: &[Block]) {
        let Attr(id, classes, kvs) = attr;
        let titled = classes.first().is_some_and(|c| c == "section") && matches!(bs.first(), Some(Block::Header(..)));
        // The class added by `make_sections` is not written, but one of the heading is.
        let mut classes = classes.clone();
        if titled {
            classes.remove(0);
        } else {
            classes.retain(|c| c != "section");
        }
        let tag = if self.html5 { "section" } else { "div" };
        let class_names = || classes.iter().map(String::as_str);
        let heading = bs.first().filter(|_| titled);
        let Some(Block::Header(level, Attr(heading_id, heading_classes, heading_kvs), title)) = heading else {
            self.out.push("<");
            self.out.push(tag);
            self.id(id);
            match self.html5 {
                true => self.classes(class_names()),
                false => self.classes(attr.1.iter().map(String::as_str)),
            }
            self.key_values(kvs);
            self.role_of_bibliography(attr);
            self.out.push(">\n");
            let columns = classes.iter().any(|c| c == "columns");
            self.separated(bs, if columns { "" } else { "\n" }, true);
            self.out.push("\n</");
            self.out.push(tag);
            return self.out.push(">");
        };
        let (level, bs) = (*level, &bs[1..]);
        let moved = |k: &str| k == "role" || k == "epub:type";
        let heading_attr = |id: &str| {
            let in_section = |k: &str| kvs.iter().any(|(s, _)| s == k);
            let kvs = heading_kvs.iter().filter(|(k, _)| !(moved(k) && in_section(k))).cloned().collect();
            Attr(id.to_string(), heading_classes.clone(), kvs)
        };
        let level_class = format!("level{level}");
        let untitled = matches!(title.as_slice(), [Inline::Str(s)] if s == EMPTY_SLIDE_TITLE);

        if self.flavor.is_slides() && level <= self.slide_level {
            let is_title = level < self.slide_level;
            let split = bs.iter().position(has_section).filter(|_| is_title).unwrap_or(bs.len());
            let (own, rest) = bs.split_at(split);
            let stack = self.flavor == Flavor::RevealJs && !rest.is_empty() && !self.in_stack;
            if stack {
                self.out.push("<section>\n");
            }
            self.out.push("<");
            self.out.push(tag);
            self.id(id);
            let first = [
                is_title.then_some("title-slide"),
                Some("slide"),
                (!self.html5).then_some("section"),
                Some(level_class.as_str()),
            ];
            self.classes(first.into_iter().flatten().chain(class_names()));
            self.key_values(kvs);
            self.out.push(">\n");
            if !untitled {
                // All titles of slides are at the top level in Slidy.
                let level = if self.flavor == Flavor::Slidy { 1 } else { level };
                self.heading(level, &heading_attr(heading_id), title, false);
                self.notes_after_block();
            }
            self.out.push("\n");
            let steps = split_at_pauses(own);
            let own = steps.as_deref().unwrap_or(own);
            self.list(own, true);
            if !is_title {
                self.section_notes(own.is_empty());
            }
            if is_title || !own.is_empty() {
                self.out.push("\n");
            }
            self.out.push("</");
            self.out.push(tag);
            self.out.push(">");
            if is_title {
                self.out.push("\n");
                let outer = self.in_stack;
                self.in_stack |= stack;
                self.list(rest, true);
                self.section_notes(rest.is_empty());
                self.in_stack = outer;
                if stack {
                    self.out.push("</section>");
                } else if !rest.is_empty() {
                    self.out.push("\n");
                }
            }
            self.notes_after_section();
            return;
        }

        let wrapped = self.opts.section_divs
            || self.flavor.is_epub()
            || !(heading_id.is_empty() || id.is_empty())
            || classes != *heading_classes
            || kvs != heading_kvs
            || heading_kvs.iter().any(|(k, _)| moved(k));
        if wrapped {
            self.out.push("<");
            self.out.push(tag);
            self.id(id);
            let leveled = self.opts.section_divs || self.flavor.is_epub();
            let first = [(!self.html5).then_some("section"), Some(level_class.as_str())];
            self.classes(first.into_iter().flatten().filter(|_| leveled).chain(class_names()));
            self.key_values(kvs);
            self.out.push(">\n");
        }
        if !untitled {
            let moved = !wrapped && heading_id.is_empty();
            self.heading(level, &heading_attr(if moved { id } else { heading_id }), title, moved);
            if !bs.is_empty() {
                self.notes_after_block();
            }
        }
        if !bs.is_empty() {
            self.out.push("\n");
        }
        self.list(bs, true);
        self.section_notes(bs.is_empty());
        if wrapped {
            self.out.push("\n</");
            self.out.push(tag);
            self.out.push(">");
        }
        self.notes_after_section();
    }

    /// Footnotes at the end of a section if they belong there. Like pandoc,
    /// loses those of an `empty` section.
    fn section_notes(&mut self, empty: bool) {
        if !self.notes.is_empty() && self.opts.reference_location == ReferenceLocation::EndOfSection {
            let start = self.out.pos();
            self.out.push("\n");
            self.footnotes(ReferenceLocation::EndOfSection);
            if empty {
                self.out.truncate(start);
            }
        }
    }

    fn notes_after_block(&mut self) {
        if !self.notes.is_empty() && !self.in_div && self.opts.reference_location == ReferenceLocation::EndOfBlock {
            self.out.push("\n");
            self.footnotes(ReferenceLocation::EndOfBlock);
        }
    }

    /// Footnotes of a section in a `Div` that is not a section follow the section.
    fn notes_after_section(&mut self) {
        if std::mem::replace(&mut self.in_div, false) {
            self.notes_after_block();
            self.in_div = true;
        }
    }
}

/// LaTeX environments that are math by themselves.
const MATH_ENVIRONMENTS: &[&str] = &[
    "equation",
    "equation*",
    "align",
    "align*",
    "alignat",
    "alignat*",
    "aligned",
    "alignedat",
    "gather",
    "gather*",
    "gathered",
    "eqnarray",
    "eqnarray*",
    "multline",
    "multline*",
    "pmatrix",
    "bmatrix",
    "Bmatrix",
    "vmatrix",
    "Vmatrix",
    "smallmatrix",
    "matrix",
    "prooftree",
    "subarray",
    "cases",
    "split",
    "array",
    "CD",
];

/// Whether a block is a section or a `Div` around one.
fn has_section(b: &Block) -> bool {
    match b {
        Block::Div(Attr(_, classes, _), bs) => classes.iter().any(|c| c == "section") || bs.iter().any(has_section),
        _ => false,
    }
}

fn is_pause(b: &Block) -> bool {
    let Block::Para(v) = b else { return false };
    let [Inline::Str(a), Inline::Space, Inline::Str(b), Inline::Space, Inline::Str(c)] = v.as_slice() else {
        return false;
    };
    a == "." && b == "." && c == "."
}

/// Class of the `Div`s around what follows a pause in a slide.
const STEP: &str = "\0step";

/// The text of blocks without anything between them.
pub fn text_of_blocks(blocks: &[Block]) -> String {
    struct Text(String);
    impl Visitor for Text {
        fn inlines(&mut self, v: &mut Vec<Inline>) {
            self.0.push_str(&stringify(v));
        }
    }
    let mut text = Text(String::new());
    text.blocks(&mut blocks.to_vec());
    text.0
}

fn is_step(bs: &[Block]) -> bool {
    matches!(bs, [Block::Div(Attr(_, classes, _), _)] if classes.first().is_some_and(|c| c == STEP))
}

/// Blocks of a slide with everything after a pause (`. . .`) in a `Div` of
/// its own, on all levels. `None` if there are no pauses.
fn split_at_pauses(blocks: &[Block]) -> Option<Vec<Block>> {
    struct Finder(bool);
    impl Visitor for Finder {
        fn block(&mut self, b: &mut Block) {
            self.0 |= is_pause(b);
        }
    }
    struct Splitter;
    impl Visitor for Splitter {
        fn blocks(&mut self, v: &mut Vec<Block>) {
            for b in v.iter_mut() {
                walk_block(self, b);
            }
            if !v.iter().any(is_pause) {
                return;
            }
            let blocks = std::mem::take(v);
            for (i, step) in blocks.split(is_pause).enumerate() {
                if i == 0 {
                    v.extend_from_slice(step);
                } else if !step.is_empty() {
                    v.push(Block::Div(Attr(String::new(), vec![STEP.into()], Vec::new()), step.to_vec()));
                }
            }
        }
    }
    let mut blocks = blocks.to_vec();
    let mut finder = Finder(false);
    finder.blocks(&mut blocks);
    finder.0.then(|| {
        Splitter.blocks(&mut blocks);
        blocks
    })
}

/// Whether a list item starts with a checkbox that is checked or not, and the text after it.
fn task(item: &[Block]) -> Option<(bool, &[Inline])> {
    let (Block::Plain(v) | Block::Para(v)) = item.first()? else { return None };
    let (Inline::Str(mark), rest) = v.split_first()? else { return None };
    let checked = match mark.as_str() {
        "\u{2610}" => false,
        "\u{2612}" => true,
        _ => return None,
    };
    match rest {
        [] => Some((checked, rest)),
        [Inline::Space, rest @ ..] => Some((checked, rest)),
        _ => None,
    }
}

/// `type` attribute in HTML5 and `list-style-type` in HTML4.
fn list_style(style: ListNumberStyle) -> Option<(&'static str, &'static str)> {
    Some(match style {
        ListNumberStyle::DefaultStyle => return None,
        ListNumberStyle::Decimal | ListNumberStyle::Example => ("1", "decimal"),
        ListNumberStyle::LowerAlpha => ("a", "lower-alpha"),
        ListNumberStyle::UpperAlpha => ("A", "upper-alpha"),
        ListNumberStyle::LowerRoman => ("i", "lower-roman"),
        ListNumberStyle::UpperRoman => ("I", "upper-roman"),
    })
}

/// Element for images that are not images; `None` for pictures.
fn media_kind(url: &str) -> Option<&'static str> {
    let mime = match url.strip_prefix("data:") {
        Some(data) => data.split([';', ',']).next()?,
        // Files of unknown type are taken for pictures.
        None => mime_type_for(url.split(['?', '#']).next()?)?,
    };
    match mime.split('/').next() {
        Some("image") => None,
        Some("video") => Some("video"),
        Some("audio") => Some("audio"),
        _ => Some("embed"),
    }
}

/// CSS value of a size that is not given in pixels.
fn css_size(d: &Dimension) -> Option<String> {
    let (n, unit) = match *d {
        Dimension::Pixel(_) => return None,
        Dimension::Percent(n) => return Some(format!("{}%", show_double(n))),
        Dimension::Inch(n) => (n, "in"),
        Dimension::Centimeter(n) => (n, "cm"),
        Dimension::Millimeter(n) => (n, "mm"),
        Dimension::Point(n) => (n, "pt"),
        Dimension::Pica(n) => (n, "pc"),
        Dimension::Em(n) => (n, "em"),
    };
    let mut s = format!("{n:.5}");
    s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
    Some(s + unit)
}

fn show_double(n: f64) -> String {
    format!("{n:?}")
}

pub fn escape_attribute(s: &str, out: &mut Buf) {
    let mut start = 0;
    for (i, b) in s.bytes().enumerate() {
        let entity = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => continue,
        };
        out.push(&s[start..i]);
        out.push(entity);
        start = i + 1;
    }
    out.push(&s[start..]);
}

/// Percent-encodes characters not allowed in a URL, for HTML4.
fn escape_url(s: &str) -> std::borrow::Cow<'_, str> {
    let special = |c: char| !c.is_ascii() || c.is_whitespace() || "<>|\"{}[]^`".contains(c);
    if !s.contains(special) {
        return s.into();
    }
    percent_encode(s, special).into()
}

/// Percent-encodes everything but unreserved characters.
fn encode_query(s: &str) -> String {
    percent_encode(s, |c| !(c.is_ascii_alphanumeric() || "-._~".contains(c)))
}

fn percent_encode(s: &str, special: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        if special(c) {
            for b in c.encode_utf8(&mut [0; 4]).bytes() {
                let _ = write!(out, "%{b:02X}");
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Obfuscates the text between tags.
fn obfuscate_markup(html: &str) -> String {
    let mut out = String::with_capacity(html.len() * 4);
    let mut rest = html;
    while !rest.is_empty() {
        let start = rest.find('<').unwrap_or(rest.len());
        out.push_str(&obfuscate(&decode_entities(&rest[..start])));
        let end = rest[start..].find('>').map_or(rest.len(), |i| start + i + 1);
        out.push_str(&rest[start..end]);
        rest = &rest[end..];
    }
    out
}

/// Every character as a reference: odd code points in hexadecimal, even ones in decimal.
fn obfuscate(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 6);
    for c in s.chars() {
        let n = c as u32;
        let _ = if n.is_multiple_of(2) { write!(out, "&#{n};") } else { write!(out, "&#x{n:x};") };
    }
    out
}

/// Text of the attributes in an HTML5 start tag.
pub fn attributes(attr: &Attr) -> String {
    let opts = WriterOptions { wrap: WrapOption::None, ..Default::default() };
    let mut env = Env::default();
    let mut w = Writer::new(&opts, Flavor::Html5, &mut env);
    w.attrs(attr);
    w.out.into_text()
}
