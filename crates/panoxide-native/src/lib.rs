//! The `native` reader and writer: pandoc's AST in Haskell `Show` syntax.

pub mod convert;
pub mod parse;
pub mod pretty;
pub mod value;

use panoxide_core::ast::{Block, Inline, Meta, Pandoc};
use panoxide_core::{Env, Error, Input, Output, ReaderOptions, Result, WrapOption, WriterOptions};
use value::Value;

/// Reads `native`: a `Pandoc` value, a list of blocks or inlines, or a single block or inline.
pub fn read_native(input: &Input, _opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let fail = |_| Error::Parse("couldn't read native".into());
    let v = parse::parse(&input.text()).map_err(fail)?;
    let doc = match &v {
        Value::Con(c, a) if c == "Pandoc" && a.len() == 2 => {
            Pandoc::new(convert::to_meta(&a[0]).map_err(fail)?, convert::to_blocks(&a[1]).map_err(fail)?)
        }
        Value::List(items) => {
            if let Ok(bs) = convert::to_blocks(&v) {
                Pandoc::new(Meta::new(), bs)
            } else {
                let inl: Vec<Inline> = convert::to_inlines(&v).map_err(fail)?;
                let _ = items;
                Pandoc::new(Meta::new(), vec![Block::Plain(inl)])
            }
        }
        _ => {
            if let Ok(b) = convert::to_block(&v) {
                Pandoc::new(Meta::new(), vec![b])
            } else {
                let i = convert::to_inline(&v).map_err(fail)?;
                Pandoc::new(Meta::new(), vec![Block::Plain(vec![i])])
            }
        }
    };
    Ok(doc)
}

/// Writes `native`: the block list, or the whole `Pandoc` value with `-s`.
pub fn write_native(doc: &Pandoc, opts: &WriterOptions, _env: &mut Env) -> Result<Output> {
    let value = if opts.standalone_requested { convert::pandoc(doc) } else { convert::blocks(&doc.blocks) };
    let columns = match opts.wrap {
        WrapOption::None => usize::MAX / 4,
        _ => opts.columns,
    };
    // pandoc breaks a whole document one column earlier than a block list.
    let mut out = value.render(columns, usize::from(opts.standalone_requested));
    out.push('\n');
    Ok(Output::Text(out))
}
