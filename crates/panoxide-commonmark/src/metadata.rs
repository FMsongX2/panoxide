//! YAML metadata at the start of a document.

use panoxide_core::ast::{Block, Inline, Meta, MetaValue};
use panoxide_core::util::blocks_to_inlines;
use panoxide_core::yaml::{self, Yaml};
use panoxide_core::{Env, Error, Result};

/// Splits off a metadata block: a line `---`, YAML that does not start with a
/// blank line, and a line `---` or `...`. Returns the metadata, the text after
/// it and the number of lines taken. `parse` reads the text of a value.
pub fn split_metadata<'a>(
    text: &'a str,
    name: &str,
    env: &mut Env,
    parse: &mut dyn FnMut(&str) -> Result<Vec<Block>>,
) -> Result<Option<(Meta, &'a str, u32)>> {
    let is_line = |line: &str, s: &str| line.trim_end_matches([' ', '\t', '\n']) == s;
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next().filter(|l| is_line(l, "---")) else { return Ok(None) };
    let mut end = first.len();
    let mut count = 1;
    for line in lines {
        let blank = is_line(line, "");
        if count == 1 && blank {
            return Ok(None);
        }
        count += 1;
        if is_line(line, "---") || is_line(line, "...") {
            let source = &text[first.len()..end];
            let rest = &text[end + line.len()..];
            let Some(meta) = read_yaml(source, name, env, parse)? else { return Ok(None) };
            return Ok(Some((meta, rest, count)));
        }
        end += line.len();
    }
    Ok(None)
}

fn read_yaml(
    source: &str,
    name: &str,
    env: &mut Env,
    parse: &mut dyn FnMut(&str) -> Result<Vec<Block>>,
) -> Result<Option<Meta>> {
    let quoted = if name.is_empty() { String::new() } else { format!("{name:?} ") };
    let parsed = yaml::parse(source)
        .map_err(|e| Error::Parse(format!("Error parsing YAML metadata at {quoted}(line 1, column 1):\n{e}")))?;
    let map = match parsed.value {
        Yaml::Map(map) => map,
        Yaml::Null => Vec::new(),
        _ => return Ok(None),
    };
    for key in parsed.duplicate_keys {
        let place = if name.is_empty() { String::new() } else { format!("{name} ") };
        env.warn(format!("YAML warning ({place}line 1 column 1): Duplicate key: {key}"));
    }
    map.into_iter().map(|(k, v)| Ok((k, meta_value(v, parse)?))).collect::<Result<Meta>>().map(Some)
}

fn meta_value(value: Yaml, parse: &mut dyn FnMut(&str) -> Result<Vec<Block>>) -> Result<MetaValue> {
    Ok(match value {
        Yaml::Null => MetaValue::MetaString(String::new()),
        Yaml::Bool(b) => MetaValue::MetaBool(b),
        Yaml::Num(n) => MetaValue::MetaInlines(vec![Inline::Str(n)]),
        Yaml::Str(s) => {
            if s.trim_end_matches([' ', '\t']).ends_with('\n') {
                MetaValue::MetaBlocks(parse(&s)?)
            } else {
                let blocks = parse(s.trim_start_matches([' ', '\t', '\n', '\r']))?;
                MetaValue::MetaInlines(blocks_to_inlines(&blocks, &[Inline::LineBreak]))
            }
        }
        Yaml::Seq(items) => {
            MetaValue::MetaList(items.into_iter().map(|v| meta_value(v, parse)).collect::<Result<_>>()?)
        }
        Yaml::Map(map) => MetaValue::MetaMap(
            map.into_iter().map(|(k, v)| Ok((k, meta_value(v, parse)?))).collect::<Result<_>>()?,
        ),
    })
}
