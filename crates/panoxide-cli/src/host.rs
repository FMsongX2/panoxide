//! Converter functions for Lua scripts.

use crate::opts::Opts;
use crate::{args, filters, formats, media, registry};
use panoxide_ast::{Inline, Pandoc};
use panoxide_bib::model::Val;
use panoxide_core::*;
use panoxide_lua::{Data, Host};

pub fn register() {
    panoxide_lua::set_host(Host {
        read,
        write,
        citeproc: panoxide_citeproc::process_citations,
        references,
        json_filter: filters::json_filter,
        fetch: |src, env| resource::fetch(src, env).map_err(Error::from),
        fill_media: media::fill,
        format_from_paths: |paths| {
            let spec = paths.iter().find_map(|p| formats::from_path(p))?;
            Some(spec.split('+').next().unwrap_or(spec).to_string())
        },
        parse_options: |argv| match args::parse(argv, &mut Env::default()) {
            Ok(Some(o)) => Ok(o.to_json()),
            Ok(None) => Err(Error::Other(1, "Cannot process info option".into())),
            Err(e) => Err(e),
        },
        message_json: crate::log::message_json,
        default_options: || Opts::default().to_json(),
    });
}

fn read(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    let reader = registry::reader(&opts.format).ok_or_else(|| Error::UnknownReader(opts.format.clone()))?;
    reader(input, opts, env)
}

fn write(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let writer = registry::writer(&opts.format).ok_or_else(|| Error::UnknownWriter(opts.format.clone()))?;
    writer(doc, opts, env)
}

/// Cited references with the fields of CSL JSON.
fn references(doc: &Pandoc, env: &mut Env) -> Result<Vec<Data>> {
    let fields = |pairs: Vec<(&str, Option<Data>)>| {
        Data::Table(pairs.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect())
    };
    let text = |s: &Option<String>| s.clone().map(Data::Text);
    let on = |b: bool| b.then_some(Data::Bool(true));
    let value = |v: Val<Vec<Inline>>| {
        Some(match v {
            Val::Text(s) => Data::Text(s),
            Val::Fancy(i) => Data::Inlines(i),
            Val::Num(n) => Data::Int(n),
            Val::Names(names) => Data::List(
                names
                    .iter()
                    .map(|n| {
                        fields(vec![
                            ("family", text(&n.family)),
                            ("given", text(&n.given)),
                            ("dropping-particle", text(&n.dropping_particle)),
                            ("non-dropping-particle", text(&n.non_dropping_particle)),
                            ("suffix", text(&n.suffix)),
                            ("literal", text(&n.literal)),
                            ("comma-suffix", on(n.comma_suffix)),
                            ("static-ordering", on(n.static_ordering)),
                        ])
                    })
                    .collect(),
            ),
            Val::Date(d) => {
                let parts = d.parts.iter().map(|p| Data::List(p.iter().map(|n| Data::Int(*n)).collect())).collect();
                fields(vec![
                    ("date-parts", Some(Data::List(parts))),
                    ("circa", on(d.circa)),
                    ("season", d.season.map(Data::Int)),
                    ("literal", text(&d.literal)),
                ])
            }
            Val::Substituted => return None,
        })
    };
    let references = panoxide_citeproc::cited_references(doc, env)?;
    let table = |r: panoxide_bib::model::Reference<Vec<Inline>>| {
        let mut t = vec![("id".to_string(), Data::Text(r.id)), ("type".to_string(), Data::Text(r.type_))];
        t.extend(r.vars.into_iter().filter_map(|(k, v)| Some((k.as_str().to_string(), value(v)?))));
        Data::Table(t)
    };
    Ok(references.into_iter().map(table).collect())
}
