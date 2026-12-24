//! `pandoc.utils`

use crate::ctx::{ctx, host, with_env};
use crate::func::{Args, Func};
use crate::lua::*;
use crate::peek::*;
use crate::push::push_list;
use crate::types::*;
use crate::userdata::*;
use panoxide_core::ast::*;
use panoxide_writer::SectionOptions;
use std::ffi::c_int;

pub static FUNCTIONS: &[Func] = &[
    Func::new("Version", |l| {
        push_ud(l, Args::new(l, "Version").req(1, "v", super::types::peek_version)?).map(|_| 1)
    }),
    Func::new("blocks_to_inlines", |l| {
        let a = Args::new(l, "blocks_to_inlines");
        let b = a.req(1, "blocks", |l, i| peek_list(l, i, peek_block))?;
        let sep = a.opt(2, "sep", |l, i| peek_list(l, i, peek_inline))?.unwrap_or_else(|| vec![Inline::LineBreak]);
        push_inlines(l, &panoxide_core::util::blocks_to_inlines(&b, &sep)).map(|_| 1)
    }),
    Func::new("citeproc", |l| {
        let mut doc = Args::new(l, "citeproc").req(1, "doc", peek_pandoc)?;
        let f = host()?.citeproc;
        with_env(l, |e| f(&mut doc, e))?;
        push_ud(l, doc).map(|_| 1)
    }),
    Func::new("documentation", super::documentation::documentation),
    Func::new("equals", equals),
    Func::new("from_simple_table", |l| {
        let t = Args::new(l, "from_simple_table").req(1, "simple_tbl", peek_simple_table)?;
        push_ud(l, from_simple_table(t)).map(|_| 1)
    }),
    Func::new("make_sections", |l| {
        let a = Args::new(l, "make_sections");
        let number_sections = a.req(1, "number_sections", peek_bool)?;
        let base_level = a.opt(2, "baselevel", peek_int)?;
        let blocks = a.req(3, "blocks", |l, i| peek_list(l, i, peek_block))?;
        let opts = SectionOptions { number_sections, base_level, ..Default::default() };
        push_blocks(l, &panoxide_writer::make_sections(&opts, blocks)).map(|_| 1)
    }),
    Func::new("normalize_date", |l| {
        match crate::dates::normalize_date(&Args::new(l, "normalize_date").req(1, "date", peek_text)?) {
            Some(d) => l.push_str(&d),
            None => l.push_nil(),
        }
        Ok(1)
    }),
    Func::new("references", |l| {
        let doc = Args::new(l, "references").req(1, "doc", peek_pandoc)?;
        let f = host()?.references;
        let refs = with_env(l, |e| f(&doc, e))?;
        push_list(l, &refs, push_data).map(|_| 1)
    }),
    Func::new("run_json_filter", |l| {
        let a = Args::new(l, "run_json_filter");
        let doc = a.req(1, "doc", peek_pandoc)?;
        let path = a.req(2, "filter", peek_text)?;
        let args = match a.opt(3, "args", |l, i| peek_list(l, i, peek_text))? {
            Some(v) => v,
            None => {
                l.global("FORMAT");
                vec![force(peek_text(l, l.top()))?]
            }
        };
        let f = host()?.json_filter;
        let ropts = ctx(l).reader_options.clone();
        push_ud(l, with_env(l, |e| f(&path, &args, &doc, &ropts, e))?).map(|_| 1)
    }),
    Func::new("run_lua_filter", |l| {
        let a = Args::new(l, "run_lua_filter");
        let doc = a.req(1, "doc", peek_pandoc)?;
        let path = a.req(2, "filter", peek_text)?;
        let table = |l: Lua, i: c_int| if l.ty(i) == LUA_TTABLE { Ok(i) } else { mismatch(l, "table", i) };
        let env = match a.opt(3, "env", table)? {
            Some(i) => i,
            None => {
                crate::engine::push_globals_copy(l)?;
                l.top()
            }
        };
        push_ud(l, crate::engine::apply_filter_file(l, &path, Some(env), doc)?).map(|_| 1)
    }),
    Func::new("sha1", sha1),
    Func::new("stringify", |l| {
        let s = Args::new(l, "stringify").req(1, "element", peek_stringified)?;
        l.push_str(&s);
        Ok(1)
    }),
    Func::new("to_roman_numeral", |l| {
        let n = Args::new(l, "to_roman_numeral").req(1, "n", peek_int)?;
        l.push_str(&if (0..4000).contains(&n) { panoxide_writer::lists::roman(n) } else { "?".into() });
        Ok(1)
    }),
    Func::new("to_simple_table", |l| {
        let b = Args::new(l, "to_simple_table").req(1, "tbl", peek_block)?;
        push_ud(l, to_simple_table(b)?).map(|_| 1)
    }),
    Func::new("type", |l| {
        let name = match l.get_metafield(1, c"__name") {
            LUA_TSTRING => l.to_string_lossy(-1).unwrap_or_default(),
            _ => l.type_name(l.ty(1)).to_string(),
        };
        l.push_str(&name);
        Ok(1)
    }),
];

pub fn push(l: Lua) -> LuaResult<()> {
    super::push_functions(l, FUNCTIONS);
    Ok(())
}

pub fn sha1(l: Lua) -> LuaResult<c_int> {
    let b = Args::new(l, "sha1").req(1, "input", peek_bytes)?;
    l.push_str(&panoxide_core::sha1::sha1_hex(&b));
    Ok(1)
}

fn push_data(l: Lua, d: &crate::ctx::Data) -> LuaResult<()> {
    use crate::ctx::Data;
    l.need(4)?;
    match d {
        Data::Text(s) => l.push_str(s),
        Data::Int(n) => l.push_int(*n),
        Data::Bool(b) => l.push_bool(*b),
        Data::Inlines(v) => push_inlines(l, v)?,
        Data::List(v) => push_list(l, v, push_data)?,
        Data::Table(t) => {
            l.new_table(0, t.len());
            for (k, v) in t {
                push_data(l, v)?;
                l.raw_set_field(-2, k);
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- stringify

/// Collects the text of inlines; footnotes and raw content are skipped.
struct Text(String);

impl Text {
    fn inlines(&mut self, v: &[Inline]) {
        for i in v {
            match i {
                Inline::Str(s) | Inline::Code(_, s) | Inline::Math(_, s) => self.0.push_str(s),
                Inline::Space | Inline::SoftBreak | Inline::LineBreak => self.0.push(' '),
                Inline::Quoted(q, v) => {
                    let (a, b) = match q {
                        QuoteType::SingleQuote => ('\u{2018}', '\u{2019}'),
                        QuoteType::DoubleQuote => ('\u{201c}', '\u{201d}'),
                    };
                    self.0.push(a);
                    self.inlines(v);
                    self.0.push(b);
                }
                Inline::Emph(v)
                | Inline::Underline(v)
                | Inline::Strong(v)
                | Inline::Strikeout(v)
                | Inline::Superscript(v)
                | Inline::Subscript(v)
                | Inline::SmallCaps(v)
                | Inline::Cite(_, v)
                | Inline::Link(_, v, _)
                | Inline::Image(_, v, _)
                | Inline::Span(_, v) => self.inlines(v),
                Inline::RawInline(..) | Inline::Note(_) => {}
            }
        }
    }
    fn caption(&mut self, c: &Caption) {
        if let Some(s) = &c.0 {
            self.inlines(s);
        }
        self.blocks(&c.1);
    }
    fn rows(&mut self, rows: &[Row]) {
        rows.iter().flat_map(|r| &r.1).for_each(|c| self.blocks(&c.4));
    }
    fn blocks(&mut self, v: &[Block]) {
        for b in v {
            match b {
                Block::Plain(i) | Block::Para(i) | Block::Header(_, _, i) => self.inlines(i),
                Block::LineBlock(ls) => ls.iter().for_each(|l| self.inlines(l)),
                Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
                Block::BlockQuote(b) | Block::Div(_, b) => self.blocks(b),
                Block::OrderedList(_, x) | Block::BulletList(x) => x.iter().for_each(|b| self.blocks(b)),
                Block::DefinitionList(x) => {
                    for (t, ds) in x {
                        self.inlines(t);
                        ds.iter().for_each(|d| self.blocks(d));
                    }
                }
                Block::Table(_, c, _, h, bodies, f) => {
                    self.caption(c);
                    self.rows(&h.1);
                    for b in bodies {
                        self.rows(&b.2);
                        self.rows(&b.3);
                    }
                    self.rows(&f.1);
                }
                Block::Figure(_, c, b) => {
                    self.caption(c);
                    self.blocks(b);
                }
            }
        }
    }
    fn meta(&mut self, m: &MetaValue) {
        match m {
            MetaValue::MetaMap(m) => m.values().for_each(|v| self.meta(v)),
            MetaValue::MetaList(v) => v.iter().for_each(|v| self.meta(v)),
            MetaValue::MetaBool(b) => self.0.push_str(if *b { "true" } else { "false" }),
            MetaValue::MetaString(s) => self.0.push_str(s),
            MetaValue::MetaInlines(i) => self.inlines(i),
            MetaValue::MetaBlocks(b) => self.blocks(b),
        }
    }
}

fn peek_stringified(l: Lua, i: c_int) -> Peek<String> {
    let mut t = Text(String::new());
    let is = |name: &std::ffi::CStr| to_name(l, i).as_deref() == Some(&*name.to_string_lossy());
    match l.ty(i) {
        LUA_TNONE | LUA_TNIL | LUA_TFUNCTION | LUA_TLIGHTUSERDATA => {
            // Attributes are tried last and determine the message.
            return peek_attr(l, i).map(|_| String::new()).map_err(|e| match e {
                PeekError::Mismatch { msg, .. } => PeekError::Raise(LuaError::Str(msg)),
                e => e,
            });
        }
        LUA_TSTRING => return peek_text(l, i),
        LUA_TUSERDATA => {
            if is(Inline::ty().name) {
                t.inlines(&[peek_ud::<Inline>(l, i)?]);
            } else if is(Block::ty().name) {
                t.blocks(&[peek_ud::<Block>(l, i)?]);
            } else if is(Pandoc::ty().name) {
                let d = peek_ud::<Pandoc>(l, i)?;
                t.blocks(&d.blocks);
            } else if is(Caption::ty().name) {
                t.caption(&peek_ud::<Caption>(l, i)?);
            } else if is(Cell::ty().name) {
                t.blocks(&peek_ud::<Cell>(l, i)?.4);
            } else if is(Citation::ty().name) {
                let c = peek_ud::<Citation>(l, i)?;
                t.inlines(&c.prefix);
                t.inlines(&c.suffix);
            } else if is(TableHead::ty().name) {
                t.rows(&peek_ud::<TableHead>(l, i)?.1);
            } else if is(TableFoot::ty().name) {
                t.rows(&peek_ud::<TableFoot>(l, i)?.1);
            } else if !is(Attr::ty().name) && !is(ListAttributes::ty().name) {
                return raise_mismatch(l, "table", i);
            }
        }
        LUA_TTABLE => {
            let p = peek_inlines_fuzzy(l, i).map(MetaValue::MetaInlines);
            let p = or_else(p, || peek_blocks_fuzzy(l, i).map(MetaValue::MetaBlocks));
            t.meta(&match p {
                Ok(m) if l.raw_len(i) > 0 => m,
                _ => peek_meta_value(l, i)?,
            });
        }
        _ => t.meta(&peek_meta_value(l, i)?),
    }
    Ok(t.0)
}

/// The `__name` of a value's metatable.
fn to_name(l: Lua, i: c_int) -> Option<String> {
    if l.get_metafield(i, c"__name") == LUA_TNIL {
        return None;
    }
    let s = l.to_string_lossy(-1);
    l.pop(1);
    s
}

// ---------------------------------------------------------------- equality and tables

fn equals(l: Lua) -> LuaResult<c_int> {
    /// Any AST value.
    #[derive(PartialEq)]
    #[allow(clippy::large_enum_variant)]
    enum Any {
        Inline(Inline),
        Block(Block),
        Pandoc(Pandoc),
        Meta(MetaValue),
        Attr(Attr),
        Citation(Citation),
        ListAttributes(ListAttributes),
    }
    let any = |l: Lua, i: c_int| {
        let p = peek_ud(l, i).map(Any::Inline);
        let p = or_else(p, || peek_ud(l, i).map(Any::Block));
        let p = or_else(p, || peek_ud(l, i).map(Any::Pandoc));
        let p = or_else(p, || peek_ud(l, i).map(Any::Attr));
        let p = or_else(p, || peek_ud(l, i).map(Any::Citation));
        let p = or_else(p, || peek_ud(l, i).map(Any::ListAttributes));
        or_else(p, || peek_meta_value(l, i).map(Any::Meta))
    };
    let r = if l.raw_equal(1, 2) {
        true
    } else {
        let a = force(optional(any(l, 1)))?;
        let b = force(optional(any(l, 2)))?;
        a.is_some() && a == b && l.ty(1) != LUA_TTABLE
    };
    l.push_bool(r);
    Ok(1)
}

fn from_simple_table(t: SimpleTable) -> Block {
    let empty = |r: &[Vec<Block>]| r.iter().all(Vec::is_empty);
    let row = |r: Vec<Vec<Block>>| {
        Row(Attr::empty(), r.into_iter().map(panoxide_core::builder::simple_cell).collect())
    };
    let caption = if t.caption.is_empty() { vec![] } else { vec![Block::Plain(t.caption)] };
    let specs = t
        .aligns
        .into_iter()
        .zip(t.widths)
        .map(|(a, w)| ColSpec(a, if w > 0.0 { ColWidth::ColWidth(w) } else { ColWidth::ColWidthDefault }))
        .collect();
    let head = if empty(&t.headers) { vec![] } else { vec![row(t.headers)] };
    Block::Table(
        Attr::empty(),
        Caption(None, caption),
        specs,
        TableHead(Attr::empty(), head),
        if t.rows.is_empty() {
            vec![]
        } else {
            vec![TableBody(Attr::empty(), 0, vec![], t.rows.into_iter().map(row).collect())]
        },
        TableFoot(Attr::empty(), vec![]),
    )
}

pub fn to_simple_table(b: Block) -> LuaResult<SimpleTable> {
    let Block::Table(_, caption, specs, head, bodies, foot) = b else {
        return Err(LuaError::msg(format!("Expected Table, got {}.", block_tag(&b))));
    };
    let columns = specs.len();
    let mut rows: Vec<Row> = Vec::new();
    let mut header = Vec::new();
    // Spans are flattened: covered positions become empty cells.
    let normalized = panoxide_core::builder::table(Attr::empty(), Caption::default(), specs.clone(), head, bodies, foot);
    let Block::Table(_, _, _, head, bodies, foot) = normalized else { unreachable!() };
    let mut head_rows = flatten(columns, head.1).into_iter();
    if let Some(h) = head_rows.next() {
        header = h;
    }
    let mut body: Vec<Vec<Vec<Block>>> = head_rows.collect();
    for TableBody(_, _, h, b) in bodies {
        rows.extend(h);
        body.extend(flatten(columns, std::mem::take(&mut rows)));
        body.extend(flatten(columns, b));
    }
    body.extend(flatten(columns, foot.1));
    if header.is_empty() {
        header = vec![vec![]; columns];
    }
    Ok(SimpleTable {
        caption: panoxide_core::util::blocks_to_inlines(&caption.1, &[Inline::LineBreak]),
        aligns: specs.iter().map(|s| s.0).collect(),
        widths: specs.iter().map(|s| if let ColWidth::ColWidth(w) = s.1 { w } else { 0.0 }).collect(),
        headers: header,
        rows: body,
    })
}

/// Rows as plain cells, one per column.
fn flatten(columns: usize, rows: Vec<Row>) -> Vec<Vec<Vec<Block>>> {
    let mut hang = vec![0i64; columns];
    rows.into_iter()
        .map(|Row(_, cells)| {
            let mut out: Vec<Vec<Block>> = Vec::with_capacity(columns);
            let mut cells = cells.into_iter();
            while out.len() < columns {
                let c = out.len();
                if hang[c] > 0 {
                    hang[c] -= 1;
                    out.push(vec![]);
                    continue;
                }
                match cells.next() {
                    Some(Cell(_, _, rs, cs, b)) => {
                        let end = (c + cs.max(1) as usize).min(columns);
                        hang[c..end].fill(rs - 1);
                        out.push(b);
                        out.resize(end, vec![]);
                    }
                    None => out.push(vec![]),
                }
            }
            out
        })
        .collect()
}
