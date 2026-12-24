//! The typst reader: parses and evaluates a document like typst-hs does and
//! converts the resulting content.

mod builtins;
mod calc;
mod chars;
mod constructors;
mod convert;
mod datetime;
mod eval;
mod files;
mod func;
mod math;
mod mathclass;
mod methods;
mod parse;
mod pretty;
mod regex;
mod syntax;
mod value;

use panoxide_core::ast::{Block, Meta, Pandoc};
use panoxide_core::identifiers::UsedIdentifiers;
use panoxide_core::xml::expand_tabs;
use panoxide_core::{Env, Error, Input, ReaderOptions, Result};
use std::collections::{BTreeMap, HashSet};
use value::{Content, Fault};

/// Evaluation and conversion recurse deeply on nested documents.
const STACK_SIZE: usize = 1 << 29;

struct Converted {
    meta: Meta,
    blocks: Vec<Block>,
    infos: Vec<String>,
}

pub fn read(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let text = input.text();
    let text = expand_tabs(&text, opts);
    let core: &Env = env;
    let result = std::thread::scope(|s| {
        let worker = || convert(&text, opts, core);
        let thread = std::thread::Builder::new().stack_size(STACK_SIZE).spawn_scoped(s, worker);
        match thread.map(|t| t.join()) {
            Ok(Ok(r)) => r,
            Ok(Err(panic)) => std::panic::resume_unwind(panic),
            Err(e) => Err(Fault::Io(e.to_string())),
        }
    });
    match result {
        Ok(c) => {
            c.infos.into_iter().for_each(|i| env.info(i));
            Ok(Pandoc::new(c.meta, c.blocks))
        }
        Err(Fault::Doc(m)) => Err(Error::Parse(m)),
        Err(Fault::Io(m)) => Err(Error::Io(m)),
        Err(Fault::Resource(m)) => Err(Error::Other(99, m)),
        Err(Fault::Unsupported(m)) => Err(Error::not_implemented(m)),
    }
}

fn convert(text: &str, opts: &ReaderOptions, env: &Env) -> value::Res<Converted> {
    let file = env.sources.first().map_or("", |(name, _)| name.as_str());
    let markup = eval::parse(text, file)?;
    // The first value of a key counts.
    let mut inputs = BTreeMap::new();
    for (k, v) in &opts.typst_inputs {
        inputs.entry(k.clone()).or_insert_with(|| v.clone());
    }
    let (evaluator, doc) = eval::evaluate(env, markup, file, inputs.into_iter().collect())?;
    let mut labels = HashSet::new();
    convert::collect_labels(&[Content::Elt(doc.clone())], &mut labels);
    let mut converter = convert::Converter {
        env: evaluator,
        opts,
        labels,
        meta: Meta::new(),
        infos: Vec::new(),
        used_ids: UsedIdentifiers::new(),
        depth: 0,
    };
    let blocks = converter.document(&doc)?;
    Ok(Converted { meta: converter.meta, blocks, infos: converter.infos })
}
