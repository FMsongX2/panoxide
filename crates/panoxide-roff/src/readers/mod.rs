//! Readers for man, mdoc and Pod.

mod inlines;
mod lexer;
mod man;
mod mdoc;
mod pod;

use panoxide_core::{ast::Pandoc, Env, Input, ReaderOptions, Result};

/// The text of the input with another end of line, which shows where the input
/// ends inside of verbatim text. Several inputs already have it.
fn with_final_newline<'a>(input: &'a Input, env: &Env) -> std::borrow::Cow<'a, str> {
    let mut text = input.text();
    if env.sources.len() < 2 {
        text.to_mut().push('\n');
    }
    text
}

/// Reads `man`.
pub fn read_man(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    man::read(input, opts, env)
}

/// Reads `mdoc`.
pub fn read_mdoc(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    mdoc::read(input, opts, env)
}

/// Reads `pod`.
pub fn read_pod(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    pod::read(input, opts, env)
}
