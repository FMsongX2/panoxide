//! Conversion between the pandoc AST and generic `Show` values.

use crate::value::{show_double, Value};
use panoxide_core::ast::*;
use std::collections::BTreeMap;

fn s(x: &str) -> Value {
    Value::str(x)
}

fn list<T>(xs: &[T], f: impl Fn(&T) -> Value) -> Value {
    Value::List(xs.iter().map(f).collect())
}

pub fn attr(a: &Attr) -> Value {
    Value::Tuple(vec![s(&a.0), list(&a.1, |c| s(c)), list(&a.2, |(k, v)| Value::Tuple(vec![s(k), s(v)]))])
}

fn target(t: &Target) -> Value {
    Value::Tuple(vec![s(&t.0), s(&t.1)])
}

fn format(f: &str) -> Value {
    Value::con("Format", vec![s(f)])
}

pub fn inlines(xs: &[Inline]) -> Value {
    list(xs, inline)
}

pub fn blocks(xs: &[Block]) -> Value {
    list(xs, block)
}

fn con(name: &str, args: Vec<Value>) -> Value {
    Value::con(name, args)
}

pub fn inline(i: &Inline) -> Value {
    match i {
        Inline::Str(t) => con("Str", vec![s(t)]),
        Inline::Emph(v) => con("Emph", vec![inlines(v)]),
        Inline::Underline(v) => con("Underline", vec![inlines(v)]),
        Inline::Strong(v) => con("Strong", vec![inlines(v)]),
        Inline::Strikeout(v) => con("Strikeout", vec![inlines(v)]),
        Inline::Superscript(v) => con("Superscript", vec![inlines(v)]),
        Inline::Subscript(v) => con("Subscript", vec![inlines(v)]),
        Inline::SmallCaps(v) => con("SmallCaps", vec![inlines(v)]),
        Inline::Quoted(q, v) => con(
            "Quoted",
            vec![
                Value::atom(match q {
                    QuoteType::SingleQuote => "SingleQuote",
                    QuoteType::DoubleQuote => "DoubleQuote",
                }),
                inlines(v),
            ],
        ),
        Inline::Cite(cs, v) => con("Cite", vec![list(cs, citation), inlines(v)]),
        Inline::Code(a, t) => con("Code", vec![attr(a), s(t)]),
        Inline::Space => Value::atom("Space"),
        Inline::SoftBreak => Value::atom("SoftBreak"),
        Inline::LineBreak => Value::atom("LineBreak"),
        Inline::Math(m, t) => con(
            "Math",
            vec![
                Value::atom(match m {
                    MathType::DisplayMath => "DisplayMath",
                    MathType::InlineMath => "InlineMath",
                }),
                s(t),
            ],
        ),
        Inline::RawInline(f, t) => con("RawInline", vec![format(f), s(t)]),
        Inline::Link(a, v, t) => con("Link", vec![attr(a), inlines(v), target(t)]),
        Inline::Image(a, v, t) => con("Image", vec![attr(a), inlines(v), target(t)]),
        Inline::Note(b) => con("Note", vec![blocks(b)]),
        Inline::Span(a, v) => con("Span", vec![attr(a), inlines(v)]),
    }
}

fn citation(c: &Citation) -> Value {
    Value::Rec(
        "Citation".into(),
        vec![
            ("citationId".into(), s(&c.id)),
            ("citationPrefix".into(), inlines(&c.prefix)),
            ("citationSuffix".into(), inlines(&c.suffix)),
            (
                "citationMode".into(),
                Value::atom(match c.mode {
                    CitationMode::AuthorInText => "AuthorInText",
                    CitationMode::SuppressAuthor => "SuppressAuthor",
                    CitationMode::NormalCitation => "NormalCitation",
                }),
            ),
            ("citationNoteNum".into(), Value::int(c.note_num)),
            ("citationHash".into(), Value::int(c.hash)),
        ],
    )
}

fn alignment(a: &Alignment) -> Value {
    Value::atom(match a {
        Alignment::AlignLeft => "AlignLeft",
        Alignment::AlignRight => "AlignRight",
        Alignment::AlignCenter => "AlignCenter",
        Alignment::AlignDefault => "AlignDefault",
    })
}

fn caption(c: &Caption) -> Value {
    let short = match &c.0 {
        None => Value::atom("Nothing"),
        Some(v) => con("Just", vec![inlines(v)]),
    };
    con("Caption", vec![short, blocks(&c.1)])
}

fn row(r: &Row) -> Value {
    con("Row", vec![attr(&r.0), list(&r.1, cell)])
}

fn cell(c: &Cell) -> Value {
    con(
        "Cell",
        vec![
            attr(&c.0),
            alignment(&c.1),
            con("RowSpan", vec![Value::int(c.2)]),
            con("ColSpan", vec![Value::int(c.3)]),
            blocks(&c.4),
        ],
    )
}

fn list_attributes(l: &ListAttributes) -> Value {
    Value::Tuple(vec![
        Value::int(l.0),
        Value::atom(match l.1 {
            ListNumberStyle::DefaultStyle => "DefaultStyle",
            ListNumberStyle::Example => "Example",
            ListNumberStyle::Decimal => "Decimal",
            ListNumberStyle::LowerRoman => "LowerRoman",
            ListNumberStyle::UpperRoman => "UpperRoman",
            ListNumberStyle::LowerAlpha => "LowerAlpha",
            ListNumberStyle::UpperAlpha => "UpperAlpha",
        }),
        Value::atom(match l.2 {
            ListNumberDelim::DefaultDelim => "DefaultDelim",
            ListNumberDelim::Period => "Period",
            ListNumberDelim::OneParen => "OneParen",
            ListNumberDelim::TwoParens => "TwoParens",
        }),
    ])
}

pub fn block(b: &Block) -> Value {
    match b {
        Block::Plain(v) => con("Plain", vec![inlines(v)]),
        Block::Para(v) => con("Para", vec![inlines(v)]),
        Block::LineBlock(ls) => con("LineBlock", vec![list(ls, |l| inlines(l))]),
        Block::CodeBlock(a, t) => con("CodeBlock", vec![attr(a), s(t)]),
        Block::RawBlock(f, t) => con("RawBlock", vec![format(f), s(t)]),
        Block::BlockQuote(v) => con("BlockQuote", vec![blocks(v)]),
        Block::OrderedList(la, items) => con("OrderedList", vec![list_attributes(la), list(items, |i| blocks(i))]),
        Block::BulletList(items) => con("BulletList", vec![list(items, |i| blocks(i))]),
        Block::DefinitionList(items) => {
            con("DefinitionList", vec![list(items, |(t, ds)| Value::Tuple(vec![inlines(t), list(ds, |d| blocks(d))]))])
        }
        Block::Header(n, a, v) => con("Header", vec![Value::int(*n), attr(a), inlines(v)]),
        Block::HorizontalRule => Value::atom("HorizontalRule"),
        Block::Table(a, cap, specs, TableHead(ha, hrows), bodies, TableFoot(fa, frows)) => con(
            "Table",
            vec![
                attr(a),
                caption(cap),
                list(specs, |ColSpec(al, w)| {
                    Value::Tuple(vec![
                        alignment(al),
                        match w {
                            ColWidth::ColWidth(x) => con("ColWidth", vec![Value::Num(show_double(*x))]),
                            ColWidth::ColWidthDefault => Value::atom("ColWidthDefault"),
                        },
                    ])
                }),
                con("TableHead", vec![attr(ha), list(hrows, row)]),
                list(bodies, |TableBody(ba, rhc, h, r)| {
                    con(
                        "TableBody",
                        vec![attr(ba), con("RowHeadColumns", vec![Value::int(*rhc)]), list(h, row), list(r, row)],
                    )
                }),
                con("TableFoot", vec![attr(fa), list(frows, row)]),
            ],
        ),
        Block::Figure(a, cap, v) => con("Figure", vec![attr(a), caption(cap), blocks(v)]),
        Block::Div(a, v) => con("Div", vec![attr(a), blocks(v)]),
    }
}

pub fn meta_value(m: &MetaValue) -> Value {
    match m {
        MetaValue::MetaMap(map) => con("MetaMap", vec![from_list(map)]),
        MetaValue::MetaList(l) => con("MetaList", vec![list(l, meta_value)]),
        MetaValue::MetaBool(b) => con("MetaBool", vec![Value::atom(if *b { "True" } else { "False" })]),
        MetaValue::MetaString(t) => con("MetaString", vec![s(t)]),
        MetaValue::MetaInlines(v) => con("MetaInlines", vec![inlines(v)]),
        MetaValue::MetaBlocks(v) => con("MetaBlocks", vec![blocks(v)]),
    }
}

fn from_list(map: &BTreeMap<String, MetaValue>) -> Value {
    con("fromList", vec![Value::List(map.iter().map(|(k, v)| Value::Tuple(vec![s(k), meta_value(v)])).collect())])
}

pub fn pandoc(doc: &Pandoc) -> Value {
    con("Pandoc", vec![Value::Rec("Meta".into(), vec![("unMeta".into(), from_list(&doc.meta))]), blocks(&doc.blocks)])
}

// ------------------------------------------------------------------ back

pub type R<T> = Result<T, String>;

fn bad<T>(what: &str, v: &Value) -> R<T> {
    Err(format!("expected {what}, got {v:?}"))
}

fn args<'a>(v: &'a Value, name: &str, n: usize) -> R<&'a [Value]> {
    match v {
        Value::Con(c, a) if c == name && a.len() == n => Ok(a),
        _ => bad(name, v),
    }
}

pub fn to_string(v: &Value) -> R<String> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        _ => bad("string", v),
    }
}

fn to_int(v: &Value) -> R<i64> {
    match v {
        Value::Num(n) => n.parse().map_err(|_| format!("bad integer {n}")),
        _ => bad("integer", v),
    }
}

fn to_list(v: &Value) -> R<&[Value]> {
    match v {
        Value::List(l) => Ok(l),
        _ => bad("list", v),
    }
}

fn to_tuple(v: &Value, n: usize) -> R<&[Value]> {
    match v {
        Value::Tuple(t) if t.len() == n => Ok(t),
        _ => bad("tuple", v),
    }
}

fn nullary(v: &Value) -> R<&str> {
    match v {
        Value::Con(c, a) if a.is_empty() => Ok(c),
        _ => bad("constructor", v),
    }
}

pub fn to_attr(v: &Value) -> R<Attr> {
    let t = to_tuple(v, 3)?;
    Ok(Attr(
        to_string(&t[0])?,
        to_list(&t[1])?.iter().map(to_string).collect::<R<_>>()?,
        to_list(&t[2])?
            .iter()
            .map(|kv| {
                let p = to_tuple(kv, 2)?;
                Ok((to_string(&p[0])?, to_string(&p[1])?))
            })
            .collect::<R<_>>()?,
    ))
}

fn to_target(v: &Value) -> R<Target> {
    let t = to_tuple(v, 2)?;
    Ok(Target(to_string(&t[0])?, to_string(&t[1])?))
}

fn to_format(v: &Value) -> R<String> {
    match v {
        Value::Con(c, a) if c == "Format" && a.len() == 1 => to_string(&a[0]),
        Value::Str(s) => Ok(s.clone()),
        _ => bad("Format", v),
    }
}

pub fn to_inlines(v: &Value) -> R<Vec<Inline>> {
    to_list(v)?.iter().map(to_inline).collect()
}

pub fn to_blocks(v: &Value) -> R<Vec<Block>> {
    to_list(v)?.iter().map(to_block).collect()
}

pub fn to_inline(v: &Value) -> R<Inline> {
    let (c, a) = match v {
        Value::Con(c, a) => (c.as_str(), a.as_slice()),
        _ => return bad("Inline", v),
    };
    Ok(match (c, a.len()) {
        ("Str", 1) => Inline::Str(to_string(&a[0])?),
        ("Emph", 1) => Inline::Emph(to_inlines(&a[0])?),
        ("Underline", 1) => Inline::Underline(to_inlines(&a[0])?),
        ("Strong", 1) => Inline::Strong(to_inlines(&a[0])?),
        ("Strikeout", 1) => Inline::Strikeout(to_inlines(&a[0])?),
        ("Superscript", 1) => Inline::Superscript(to_inlines(&a[0])?),
        ("Subscript", 1) => Inline::Subscript(to_inlines(&a[0])?),
        ("SmallCaps", 1) => Inline::SmallCaps(to_inlines(&a[0])?),
        ("Quoted", 2) => Inline::Quoted(
            match nullary(&a[0])? {
                "SingleQuote" => QuoteType::SingleQuote,
                "DoubleQuote" => QuoteType::DoubleQuote,
                _ => return bad("QuoteType", &a[0]),
            },
            to_inlines(&a[1])?,
        ),
        ("Cite", 2) => Inline::Cite(to_list(&a[0])?.iter().map(to_citation).collect::<R<_>>()?, to_inlines(&a[1])?),
        ("Code", 2) => Inline::Code(to_attr(&a[0])?, to_string(&a[1])?),
        ("Space", 0) => Inline::Space,
        ("SoftBreak", 0) => Inline::SoftBreak,
        ("LineBreak", 0) => Inline::LineBreak,
        ("Math", 2) => Inline::Math(
            match nullary(&a[0])? {
                "DisplayMath" => MathType::DisplayMath,
                "InlineMath" => MathType::InlineMath,
                _ => return bad("MathType", &a[0]),
            },
            to_string(&a[1])?,
        ),
        ("RawInline", 2) => Inline::RawInline(to_format(&a[0])?, to_string(&a[1])?),
        ("Link", 3) => Inline::Link(to_attr(&a[0])?, to_inlines(&a[1])?, to_target(&a[2])?),
        ("Image", 3) => Inline::Image(to_attr(&a[0])?, to_inlines(&a[1])?, to_target(&a[2])?),
        ("Note", 1) => Inline::Note(to_blocks(&a[0])?),
        ("Span", 2) => Inline::Span(to_attr(&a[0])?, to_inlines(&a[1])?),
        _ => return bad("Inline", v),
    })
}

fn to_citation(v: &Value) -> R<Citation> {
    let fields = match v {
        Value::Rec(c, f) if c == "Citation" => f,
        _ => return bad("Citation", v),
    };
    let get = |name: &str| -> R<&Value> {
        fields.iter().find(|(f, _)| f == name).map(|(_, v)| v).ok_or(format!("missing {name}"))
    };
    Ok(Citation {
        id: to_string(get("citationId")?)?,
        prefix: to_inlines(get("citationPrefix")?)?,
        suffix: to_inlines(get("citationSuffix")?)?,
        mode: match nullary(get("citationMode")?)? {
            "AuthorInText" => CitationMode::AuthorInText,
            "SuppressAuthor" => CitationMode::SuppressAuthor,
            "NormalCitation" => CitationMode::NormalCitation,
            _ => return bad("CitationMode", v),
        },
        note_num: to_int(get("citationNoteNum")?)?,
        hash: to_int(get("citationHash")?)?,
    })
}

fn to_alignment(v: &Value) -> R<Alignment> {
    Ok(match nullary(v)? {
        "AlignLeft" => Alignment::AlignLeft,
        "AlignRight" => Alignment::AlignRight,
        "AlignCenter" => Alignment::AlignCenter,
        "AlignDefault" => Alignment::AlignDefault,
        _ => return bad("Alignment", v),
    })
}

fn to_caption(v: &Value) -> R<Caption> {
    let a = args(v, "Caption", 2)?;
    let short = match &a[0] {
        Value::Con(c, x) if c == "Nothing" && x.is_empty() => None,
        Value::Con(c, x) if c == "Just" && x.len() == 1 => Some(to_inlines(&x[0])?),
        other => return bad("Maybe ShortCaption", other),
    };
    Ok(Caption(short, to_blocks(&a[1])?))
}

fn wrapped_int(v: &Value, name: &str) -> R<i64> {
    match v {
        Value::Con(c, a) if c == name && a.len() == 1 => to_int(&a[0]),
        Value::Num(_) => to_int(v),
        _ => bad(name, v),
    }
}

fn to_row(v: &Value) -> R<Row> {
    let a = args(v, "Row", 2)?;
    Ok(Row(to_attr(&a[0])?, to_list(&a[1])?.iter().map(to_cell).collect::<R<_>>()?))
}

fn to_cell(v: &Value) -> R<Cell> {
    let a = args(v, "Cell", 5)?;
    Ok(Cell(
        to_attr(&a[0])?,
        to_alignment(&a[1])?,
        wrapped_int(&a[2], "RowSpan")?,
        wrapped_int(&a[3], "ColSpan")?,
        to_blocks(&a[4])?,
    ))
}

fn to_rows(v: &Value) -> R<Vec<Row>> {
    to_list(v)?.iter().map(to_row).collect()
}

fn to_list_attributes(v: &Value) -> R<ListAttributes> {
    let t = to_tuple(v, 3)?;
    Ok(ListAttributes(
        to_int(&t[0])?,
        match nullary(&t[1])? {
            "DefaultStyle" => ListNumberStyle::DefaultStyle,
            "Example" => ListNumberStyle::Example,
            "Decimal" => ListNumberStyle::Decimal,
            "LowerRoman" => ListNumberStyle::LowerRoman,
            "UpperRoman" => ListNumberStyle::UpperRoman,
            "LowerAlpha" => ListNumberStyle::LowerAlpha,
            "UpperAlpha" => ListNumberStyle::UpperAlpha,
            _ => return bad("ListNumberStyle", &t[1]),
        },
        match nullary(&t[2])? {
            "DefaultDelim" => ListNumberDelim::DefaultDelim,
            "Period" => ListNumberDelim::Period,
            "OneParen" => ListNumberDelim::OneParen,
            "TwoParens" => ListNumberDelim::TwoParens,
            _ => return bad("ListNumberDelim", &t[2]),
        },
    ))
}

fn to_items(v: &Value) -> R<Vec<Vec<Block>>> {
    to_list(v)?.iter().map(to_blocks).collect()
}

pub fn to_block(v: &Value) -> R<Block> {
    let (c, a) = match v {
        Value::Con(c, a) => (c.as_str(), a.as_slice()),
        _ => return bad("Block", v),
    };
    Ok(match (c, a.len()) {
        ("Plain", 1) => Block::Plain(to_inlines(&a[0])?),
        ("Para", 1) => Block::Para(to_inlines(&a[0])?),
        ("LineBlock", 1) => Block::LineBlock(to_list(&a[0])?.iter().map(to_inlines).collect::<R<_>>()?),
        ("CodeBlock", 2) => Block::CodeBlock(to_attr(&a[0])?, to_string(&a[1])?),
        ("RawBlock", 2) => Block::RawBlock(to_format(&a[0])?, to_string(&a[1])?),
        ("BlockQuote", 1) => Block::BlockQuote(to_blocks(&a[0])?),
        ("OrderedList", 2) => Block::OrderedList(to_list_attributes(&a[0])?, to_items(&a[1])?),
        ("BulletList", 1) => Block::BulletList(to_items(&a[0])?),
        ("DefinitionList", 1) => Block::DefinitionList(
            to_list(&a[0])?
                .iter()
                .map(|it| {
                    let t = to_tuple(it, 2)?;
                    Ok((to_inlines(&t[0])?, to_items(&t[1])?))
                })
                .collect::<R<_>>()?,
        ),
        ("Header", 3) => Block::Header(to_int(&a[0])?, to_attr(&a[1])?, to_inlines(&a[2])?),
        ("HorizontalRule", 0) => Block::HorizontalRule,
        ("Table", 6) => {
            let specs = to_list(&a[2])?
                .iter()
                .map(|sp| {
                    let t = to_tuple(sp, 2)?;
                    let w = match &t[1] {
                        Value::Con(c, x) if c == "ColWidthDefault" && x.is_empty() => ColWidth::ColWidthDefault,
                        Value::Con(c, x) if c == "ColWidth" && x.len() == 1 => match &x[0] {
                            Value::Num(n) => ColWidth::ColWidth(n.parse().map_err(|_| format!("bad width {n}"))?),
                            other => return bad("width", other),
                        },
                        other => return bad("ColWidth", other),
                    };
                    Ok(ColSpec(to_alignment(&t[0])?, w))
                })
                .collect::<R<_>>()?;
            let head = args(&a[3], "TableHead", 2)?;
            let bodies = to_list(&a[4])?
                .iter()
                .map(|b| {
                    let x = args(b, "TableBody", 4)?;
                    Ok(TableBody(
                        to_attr(&x[0])?,
                        wrapped_int(&x[1], "RowHeadColumns")?,
                        to_rows(&x[2])?,
                        to_rows(&x[3])?,
                    ))
                })
                .collect::<R<_>>()?;
            let foot = args(&a[5], "TableFoot", 2)?;
            Block::Table(
                to_attr(&a[0])?,
                to_caption(&a[1])?,
                specs,
                TableHead(to_attr(&head[0])?, to_rows(&head[1])?),
                bodies,
                TableFoot(to_attr(&foot[0])?, to_rows(&foot[1])?),
            )
        }
        ("Figure", 3) => Block::Figure(to_attr(&a[0])?, to_caption(&a[1])?, to_blocks(&a[2])?),
        ("Div", 2) => Block::Div(to_attr(&a[0])?, to_blocks(&a[1])?),
        _ => return bad("Block", v),
    })
}

pub fn to_meta_value(v: &Value) -> R<MetaValue> {
    let (c, a) = match v {
        Value::Con(c, a) => (c.as_str(), a.as_slice()),
        _ => return bad("MetaValue", v),
    };
    Ok(match (c, a.len()) {
        ("MetaMap", 1) => MetaValue::MetaMap(to_meta_map(&a[0])?),
        ("MetaList", 1) => MetaValue::MetaList(to_list(&a[0])?.iter().map(to_meta_value).collect::<R<_>>()?),
        ("MetaBool", 1) => MetaValue::MetaBool(nullary(&a[0])? == "True"),
        ("MetaString", 1) => MetaValue::MetaString(to_string(&a[0])?),
        ("MetaInlines", 1) => MetaValue::MetaInlines(to_inlines(&a[0])?),
        ("MetaBlocks", 1) => MetaValue::MetaBlocks(to_blocks(&a[0])?),
        _ => return bad("MetaValue", v),
    })
}

pub fn to_meta_map(v: &Value) -> R<BTreeMap<String, MetaValue>> {
    let items = match v {
        Value::Con(c, a) if c == "fromList" && a.len() == 1 => to_list(&a[0])?,
        Value::List(l) => l.as_slice(),
        _ => return bad("fromList", v),
    };
    items
        .iter()
        .map(|kv| {
            let t = to_tuple(kv, 2)?;
            Ok((to_string(&t[0])?, to_meta_value(&t[1])?))
        })
        .collect()
}

pub fn to_meta(v: &Value) -> R<Meta> {
    match v {
        Value::Rec(c, f) if c == "Meta" && f.len() == 1 => to_meta_map(&f[0].1),
        Value::Con(c, a) if c == "Meta" && a.len() == 1 => to_meta_map(&a[0]),
        _ => bad("Meta", v),
    }
}
