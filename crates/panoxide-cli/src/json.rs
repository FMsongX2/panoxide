//! The `json` reader and writer: pandoc's AST in JSON.

use panoxide_ast::Pandoc;
use panoxide_core::{Env, Error, Input, Output, ReaderOptions, Result, WriterOptions};
use panoxide_data::json::{self, Json};

pub fn read(input: &Input, _opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    let text = input.text();
    Pandoc::from_json(&text).map_err(|e| {
        let reason = match json::parse(&text) {
            Err(m) => m,
            Ok((_, false)) => "Trailing garbage".into(),
            Ok((Json::Object(o), _)) if !o.contains_key("pandoc-api-version") => {
                "Error in $: JSON missing pandoc-api-version.".into()
            }
            Ok(_) => e.to_string(),
        };
        Error::Parse(format!("JSON parse error: {reason}"))
    })
}

pub fn write(doc: &Pandoc, opts: &WriterOptions, _env: &mut Env) -> Result<Output> {
    // Standalone output has no final newline.
    let end = if opts.standalone_requested { "" } else { "\n" };
    Ok(Output::Text(doc.to_json() + end))
}
