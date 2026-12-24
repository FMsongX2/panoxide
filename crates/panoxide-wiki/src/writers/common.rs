//! Helpers shared by the wiki writers.

use panoxide_core::ast::{Alignment, Attr, Block, Inline, ListAttributes, ListNumberStyle, MathType, Pandoc};
use panoxide_core::image::Dimension;
use panoxide_core::util::stringify;
use panoxide_core::walk::{walk_inline, Visitor};
use panoxide_core::{Env, Output, Result, WrapOption, WriterOptions};
use panoxide_layout::{blankline, cr, literal, space, Doc};
use panoxide_template::{finish, meta_context, Context};
use std::borrow::Cow;

/// Attribute names of HTML5 and RDFa, sorted; others get a `data-` prefix.
const HTML_ATTRIBUTES: &[&str] = &[
    "abbr",
    "about",
    "accept",
    "accept-charset",
    "accesskey",
    "action",
    "allow",
    "allowfullscreen",
    "allowpaymentrequest",
    "allowusermedia",
    "alt",
    "as",
    "async",
    "autocapitalize",
    "autocomplete",
    "autofocus",
    "autoplay",
    "charset",
    "checked",
    "cite",
    "class",
    "color",
    "cols",
    "colspan",
    "content",
    "contenteditable",
    "controls",
    "coords",
    "crossorigin",
    "data",
    "datatype",
    "datetime",
    "decoding",
    "default",
    "defer",
    "dir",
    "dirname",
    "disabled",
    "download",
    "draggable",
    "enctype",
    "enterkeyhint",
    "for",
    "form",
    "formaction",
    "formenctype",
    "formmethod",
    "formnovalidate",
    "formtarget",
    "headers",
    "height",
    "hidden",
    "high",
    "href",
    "hreflang",
    "http-equiv",
    "id",
    "imagesizes",
    "integrity",
    "inputmode",
    "is",
    "ismap",
    "itemid",
    "itemprop",
    "itemref",
    "itemscope",
    "itemtype",
    "kind",
    "lang",
    "list",
    "loading",
    "loop",
    "low",
    "manifest",
    "max",
    "maxlength",
    "media",
    "method",
    "min",
    "minlength",
    "multiple",
    "muted",
    "name",
    "nomodule",
    "nonce",
    "novalidate",
    "onabort",
    "onafterprint",
    "onauxclick",
    "onbeforeprint",
    "onbeforeunload",
    "onblur",
    "oncancel",
    "oncanplay",
    "oncanplaythrough",
    "onchange",
    "onclick",
    "onclose",
    "oncontextmenu",
    "oncopy",
    "oncuechange",
    "oncut",
    "ondblclick",
    "ondrag",
    "ondragend",
    "ondragenter",
    "ondragexit",
    "ondragleave",
    "ondragover",
    "ondragstart",
    "ondrop",
    "ondurationchange",
    "onemptied",
    "onended",
    "onerror",
    "onfocus",
    "onhashchange",
    "oninput",
    "oninvalid",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onlanguagechange",
    "onload",
    "onloadeddata",
    "onloadedmetadata",
    "onloadend",
    "onloadstart",
    "onmessage",
    "onmessageerror",
    "onmousedown",
    "onmouseenter",
    "onmouseleave",
    "onmousemove",
    "onmouseout",
    "onmouseover",
    "onmouseup",
    "onoffline",
    "ononline",
    "onpagehide",
    "onpageshow",
    "onpaste",
    "onpause",
    "onplay",
    "onplaying",
    "onpopstate",
    "onprogress",
    "onratechange",
    "onrejectionhandled",
    "onreset",
    "onresize",
    "onscroll",
    "onsecuritypolicyviolation",
    "onseeked",
    "onseeking",
    "onselect",
    "onstalled",
    "onstorage",
    "onsubmit",
    "onsuspend",
    "ontimeupdate",
    "ontoggle",
    "onunhandledrejection",
    "onunload",
    "onvolumechange",
    "onwaiting",
    "onwheel",
    "open",
    "optimum",
    "pattern",
    "ping",
    "placeholder",
    "playsinline",
    "poster",
    "prefix",
    "preload",
    "property",
    "readonly",
    "referrerpolicy",
    "rel",
    "required",
    "resource",
    "rev",
    "reversed",
    "role",
    "rows",
    "rowspan",
    "sandbox",
    "scope",
    "selected",
    "shape",
    "size",
    "sizes",
    "slot",
    "span",
    "spellcheck",
    "src",
    "srcdoc",
    "srclang",
    "srcset",
    "start",
    "step",
    "style",
    "tabindex",
    "target",
    "title",
    "translate",
    "type",
    "typemustmatch",
    "typeof",
    "updateviacache",
    "usemap",
    "value",
    "vocab",
    "width",
    "workertype",
    "wrap",
];

/// Escapes `& < > "` for HTML text and attribute values.
pub(super) fn escape_html(s: &str) -> Cow<'_, str> {
    if !s.contains(['&', '<', '>', '"']) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(panoxide_core::util::escape_xml(s, true))
}

/// ` id="…" class="…" key="…"`, with a leading space per attribute.
pub(super) fn html_attrs(Attr(id, classes, kvs): &Attr) -> String {
    let mut s = String::new();
    let mut put = |prefix: &str, k: &str, v: &str| {
        s.push(' ');
        s.push_str(prefix);
        s.push_str(k);
        s.push_str("=\"");
        s.push_str(&escape_html(v));
        s.push('"');
    };
    if !id.is_empty() {
        put("", "id", id);
    }
    if !classes.is_empty() {
        put("", "class", &classes.join(" "));
    }
    for (k, v) in kvs {
        let known = k.starts_with("data-")
            || k.starts_with("aria-")
            || k.contains(':')
            || HTML_ATTRIBUTES.binary_search(&k.as_str()).is_ok();
        put(if known { "" } else { "data-" }, k, v);
    }
    s
}

/// Finishes a document whose body and metadata come from the same functions.
/// `reflow` is false for formats in which a line break is significant.
#[allow(clippy::too_many_arguments)]
pub(super) fn standalone<S>(
    doc: &Pandoc,
    opts: &WriterOptions,
    env: &mut Env,
    state: &mut S,
    blocks: fn(&mut S, &[Block], &mut Env) -> Result<Doc>,
    inlines: fn(&mut S, &[Inline], &mut Env) -> Result<Doc>,
    body: Doc,
    reflow: bool,
) -> Result<Output> {
    let ctx = if opts.template.is_some() { context(doc, opts, env, state, blocks, inlines)? } else { Context::new() };
    finish_with(opts, env, body, ctx, reflow)
}

/// Like [`standalone`] for writers that build strings: a fragment keeps all of its blank lines.
pub(super) fn standalone_text<S>(
    doc: &Pandoc,
    opts: &WriterOptions,
    env: &mut Env,
    state: &mut S,
    blocks: fn(&mut S, &[Block], &mut Env) -> Result<Doc>,
    inlines: fn(&mut S, &[Inline], &mut Env) -> Result<Doc>,
    mut body: String,
) -> Result<Output> {
    if opts.template.is_some() {
        return standalone(doc, opts, env, state, blocks, inlines, literal(&body), false);
    }
    if !body.ends_with('\n') {
        body.push('\n');
    }
    Ok(Output::Text(body))
}

/// Metadata as template values, plus `toc`.
pub(super) fn context<S>(
    doc: &Pandoc,
    opts: &WriterOptions,
    env: &mut Env,
    state: &mut S,
    blocks: fn(&mut S, &[Block], &mut Env) -> Result<Doc>,
    inlines: fn(&mut S, &[Inline], &mut Env) -> Result<Doc>,
) -> Result<Context> {
    let cell = std::cell::RefCell::new((state, env));
    let mut ctx = meta_context(
        &doc.meta,
        &mut |b| {
            let (s, e) = &mut *cell.borrow_mut();
            blocks(s, b, e)
        },
        &mut |i| {
            let (s, e) = &mut *cell.borrow_mut();
            inlines(s, i, e)
        },
    )?;
    if opts.table_of_contents {
        ctx.define("toc", true);
    }
    Ok(ctx)
}

pub(super) fn finish_with(opts: &WriterOptions, env: &Env, body: Doc, ctx: Context, reflow: bool) -> Result<Output> {
    if reflow || opts.wrap != WrapOption::Auto {
        finish(opts, env, body, ctx)
    } else {
        finish(&WriterOptions { wrap: WrapOption::None, ..opts.clone() }, env, body, ctx)
    }
}

/// What a `SoftBreak` becomes in formats that build strings and never reflow text.
pub(super) fn soft_break(opts: &WriterOptions) -> &'static str {
    if opts.wrap == WrapOption::Preserve {
        "\n"
    } else {
        " "
    }
}

/// The text of a heading or link label with the line breaks of the source if they are to be preserved.
pub(super) fn plain_text(inl: &[Inline], opts: &WriterOptions) -> String {
    struct Breaks;
    impl Visitor for Breaks {
        fn inline(&mut self, i: &mut Inline) {
            if matches!(i, Inline::SoftBreak) {
                *i = Inline::Str("\n".to_string());
            }
        }
    }
    if opts.wrap != WrapOption::Preserve {
        return stringify(inl);
    }
    let mut inl = inl.to_vec();
    Breaks.inlines(&mut inl);
    stringify(&inl)
}

/// What a `SoftBreak` becomes in formats that build documents.
pub(super) fn soft_break_doc(opts: &WriterOptions) -> Doc {
    if opts.wrap == WrapOption::Preserve {
        cr()
    } else {
        space()
    }
}

pub(super) fn css_align(a: Alignment) -> Option<&'static str> {
    match a {
        Alignment::AlignLeft => Some("left"),
        Alignment::AlignRight => Some("right"),
        Alignment::AlignCenter => Some("center"),
        Alignment::AlignDefault => None,
    }
}

/// The dimension `name` of an element in pixels, unless it is a percentage.
pub(super) fn pixels(attr: &Attr, name: &str, opts: &WriterOptions) -> Option<i64> {
    match Dimension::from_attr(attr, name)? {
        Dimension::Percent(_) => None,
        d => Some(d.pixels(i64::from(opts.dpi))),
    }
}

/// Inlines without the footnotes in them.
pub(super) fn without_notes(inl: &[Inline]) -> Vec<Inline> {
    struct Strip;
    impl Visitor for Strip {
        fn inlines(&mut self, v: &mut Vec<Inline>) {
            v.retain(|i| !matches!(i, Inline::Note(_)));
            v.iter_mut().for_each(|i| walk_inline(self, i));
        }
    }
    let mut v = inl.to_vec();
    Strip.inlines(&mut v);
    v
}

/// Widths of the columns of a table drawn with spaces that show the alignment.
pub(super) fn column_widths(rows: &[Vec<String>], aligns: &[Alignment]) -> Vec<usize> {
    let mut widths = vec![0; aligns.len()];
    for r in rows {
        for (w, c) in widths.iter_mut().zip(r) {
            *w = (*w).max(c.chars().count());
        }
    }
    for (w, a) in widths.iter_mut().zip(aligns) {
        *w += match a {
            Alignment::AlignDefault => 0,
            Alignment::AlignLeft | Alignment::AlignRight => 2,
            Alignment::AlignCenter => 4,
        };
    }
    widths
}

/// Appends `text` padded to `width` according to `align`.
pub(super) fn pad(out: &mut String, text: &str, width: usize, align: Alignment) {
    let space = width.saturating_sub(text.chars().count());
    let left = match align {
        Alignment::AlignDefault | Alignment::AlignLeft => 0,
        Alignment::AlignRight => space,
        Alignment::AlignCenter => space / 2,
    };
    out.extend(std::iter::repeat_n(' ', left));
    out.push_str(text);
    out.extend(std::iter::repeat_n(' ', space - left));
}

/// Text of all inlines in `blocks`, without separators.
pub(super) fn inline_text(blocks: &[Block]) -> String {
    struct Collect(String);
    impl Visitor for Collect {
        fn inlines(&mut self, v: &mut Vec<Inline>) {
            self.0.push_str(&stringify(v));
        }
    }
    let mut c = Collect(String::new());
    c.blocks(&mut blocks.to_vec());
    c.0
}

/// Appends `s`, enclosing each occurrence of `marks` (two characters each) in `quote`.
pub(super) fn push_quoted(out: &mut String, s: &str, marks: &[&str], quote: &str) {
    let mut rest = s;
    while let Some(i) = marks.iter().filter_map(|m| rest.find(m)).min() {
        out.push_str(&rest[..i]);
        out.push_str(quote);
        out.push_str(&rest[i..i + 2]);
        out.push_str(quote);
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
}

/// Appends `src?WxH|text` between `open` and `close`.
pub(super) fn push_image(
    out: &mut String,
    open: &str,
    attr: &Attr,
    src: &str,
    text: Option<&str>,
    close: &str,
    opts: &WriterOptions,
) {
    out.push_str(open);
    out.push_str(src);
    match (pixels(attr, "width", opts), pixels(attr, "height", opts)) {
        (Some(w), Some(h)) => out.push_str(&format!("?{w}x{h}")),
        (Some(w), None) => out.push_str(&format!("?{w}")),
        (None, Some(h)) => out.push_str(&format!("?0x{h}")),
        (None, None) => {}
    }
    if let Some(text) = text {
        out.push('|');
        out.push_str(text);
    }
    out.push_str(close);
}

/// Joins neighbouring raw blocks of the same format.
pub(super) fn merge_raw(bs: &[Block]) -> Cow<'_, [Block]> {
    let same = |a: &Block, b: &Block| matches!((a, b), (Block::RawBlock(f, _), Block::RawBlock(g, _)) if f == g);
    if !bs.windows(2).any(|w| same(&w[0], &w[1])) {
        return Cow::Borrowed(bs);
    }
    let mut out: Vec<Block> = Vec::with_capacity(bs.len());
    for b in bs {
        match (out.last_mut(), b) {
            (Some(Block::RawBlock(f, s)), Block::RawBlock(g, t)) if f == g => {
                s.push('\n');
                s.push_str(t);
            }
            _ => out.push(b.clone()),
        }
    }
    Cow::Owned(out)
}

/// Inlines without a line break at the very end.
pub(super) fn without_final_break(inl: &[Inline]) -> Cow<'_, [Inline]> {
    match inl.split_last() {
        Some((Inline::LineBreak, rest)) => Cow::Borrowed(rest),
        Some((Inline::Span(attr, x), rest)) => match without_final_break(x) {
            Cow::Borrowed(y) if y.len() == x.len() => Cow::Borrowed(inl),
            y => {
                let mut v = rest.to_vec();
                v.push(Inline::Span(attr.clone(), y.into_owned()));
                Cow::Owned(v)
            }
        },
        _ => Cow::Borrowed(inl),
    }
}

/// The lines of a line block as the contents of one paragraph.
pub(super) fn joined_lines(lines: &[Vec<Inline>]) -> Vec<Inline> {
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            out.push(Inline::LineBreak);
        }
        out.extend_from_slice(l);
    }
    out
}

/// A formula as ordinary inlines, or its TeX source between dollar signs
/// (with a warning) when it is too complex for that.
pub(super) fn math_inlines(kind: MathType, tex: &str, env: &mut Env) -> Vec<Inline> {
    panoxide_math::tex_to_inlines(kind, tex).unwrap_or_else(|e| {
        env.warn(format!("Could not convert TeX math {tex}, rendering as TeX:\n{e}"));
        let d = if kind == MathType::DisplayMath { "$$" } else { "$" };
        vec![Inline::Str(format!("{d}{tex}{d}"))]
    })
}

/// The start tag of an ordered HTML list.
pub(super) fn html_ol(ListAttributes(start, style, _): &ListAttributes) -> String {
    let mut open = "<ol".to_string();
    if *start != 1 {
        open.push_str(&format!(" start=\"{start}\""));
    }
    if let Some(s) = list_style(*style) {
        open.push_str(&format!(" style=\"list-style-type: {s};\""));
    }
    open + ">"
}

fn list_style(s: ListNumberStyle) -> Option<&'static str> {
    Some(match s {
        ListNumberStyle::DefaultStyle => return None,
        ListNumberStyle::Example => "example",
        ListNumberStyle::Decimal => "decimal",
        ListNumberStyle::LowerRoman => "lower-roman",
        ListNumberStyle::UpperRoman => "upper-roman",
        ListNumberStyle::LowerAlpha => "lower-alpha",
        ListNumberStyle::UpperAlpha => "upper-alpha",
    })
}

/// Whether an item ends with a list without blank lines between its items.
pub(super) fn ends_with_tight_list(item: &[Block]) -> bool {
    matches!(item.last(), Some(Block::BulletList(items) | Block::OrderedList(_, items)) if is_compact(items))
}

/// Whether the items of a list are written without blank lines between them.
pub(super) fn is_compact(items: &[Vec<Block>]) -> bool {
    items.iter().all(|i| match i.first() {
        None | Some(Block::Plain(_)) => true,
        Some(Block::BulletList(items) | Block::OrderedList(_, items)) => is_compact(items),
        _ => false,
    })
}

/// Replaces typographic quotation marks, dashes and ellipses by ASCII characters.
pub(super) fn to_ascii_punctuation(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '‘' | '’' => out.push('\''),
            '“' | '”' => out.push('"'),
            '–' => out.push_str("--"),
            '—' => out.push_str("---"),
            '…' => out.push_str("..."),
            c => out.push(c),
        }
    }
    out
}

/// Splits off space at the start and at the end.
pub(super) fn split_space(d: Doc) -> (Doc, Doc, Doc) {
    let mut parts = match d {
        Doc::Concat(v) => v,
        Doc::Empty => return Default::default(),
        d => vec![d],
    };
    let broken = |d: &Doc| matches!(d, Doc::CarriageReturn | Doc::NewLine | Doc::BlankLines(_));
    let blank = |d: &Doc| broken(d) || matches!(d, Doc::BreakingSpace);
    let end = parts.iter().rposition(|d| !blank(d)).map_or(parts.len(), |i| i + 1);
    let after = match &parts[end..] {
        [] => Doc::Empty,
        ds if ds.iter().any(broken) => cr(),
        _ => space(),
    };
    parts.truncate(end);
    let start = parts.iter().position(|d| !blank(d)).unwrap_or(parts.len());
    let before = parts.drain(..start).collect();
    (before, parts.into_iter().collect(), after)
}

/// Removes blank lines, but not line breaks, at the start.
pub(super) fn trim_start(d: Doc) -> Doc {
    match d {
        Doc::BlankLines(_) => Doc::Empty,
        Doc::Concat(mut parts) => {
            let blank = |d: &Doc| matches!(d, Doc::BlankLines(_) | Doc::CarriageReturn | Doc::BreakingSpace);
            let n = parts.iter().take_while(|d| blank(d)).count();
            if parts[..n].iter().any(|d| matches!(d, Doc::BlankLines(_))) {
                parts.drain(..n);
            }
            parts.into_iter().collect()
        }
        d => d,
    }
}

/// Like [`trim_start`], and removes all blank space at the end.
pub(super) fn trim_blank(d: Doc) -> Doc {
    trim_start(d).chomp()
}

/// What follows a list item: a blank line unless it ends with plain text.
pub(super) fn end_of(item: &[Block]) -> Doc {
    match item {
        [.., Block::Plain(_)] => cr(),
        [Block::Plain(_), .., Block::DefinitionList(items)] => {
            items.last().and_then(|(_, defs)| defs.last()).map_or(blankline(), |d| end_of(d))
        }
        [.., Block::BulletList(items) | Block::OrderedList(_, items)] if is_compact(items) => {
            items.last().map_or(blankline(), |i| end_of(i))
        }
        _ => blankline(),
    }
}

/// Whether a table cell consists of a single line of text.
pub(super) fn is_line(cell: &[Block]) -> bool {
    struct Breaks(bool);
    impl Visitor for Breaks {
        fn inline(&mut self, i: &mut Inline) {
            self.0 |= matches!(i, Inline::LineBreak);
        }
    }
    match cell {
        [] => true,
        [Block::Plain(i) | Block::Para(i)] => {
            let mut v = Breaks(false);
            panoxide_core::walk::Visitor::inlines(&mut v, &mut i.clone());
            !v.0
        }
        _ => false,
    }
}
