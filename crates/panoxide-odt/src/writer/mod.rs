//! Writers for `opendocument`, `odt` and `fodt`.

mod flat;
mod opendocument;
mod package;
mod reference;
mod styles;
mod xml;

pub use package::{default_reference_doc, write_fodt, write_odt};

use panoxide_core::ast::{MathType, Pandoc};
use panoxide_core::{Env, Output, Result, WriterOptions};
use panoxide_math::Element;

/// Writes `opendocument`: the content XML alone.
pub fn write_opendocument(doc: &Pandoc, opts: &WriterOptions, env: &mut Env) -> Result<Output> {
    let (body, context) = opendocument::write(doc, opts, env)?;
    panoxide_template::finish(opts, env, body, context)
}

/// MathML of a formula with a StarMath annotation, which is what LibreOffice
/// lets users edit, or `None` if it cannot be converted.
fn formula(kind: MathType, tex: &str) -> Option<String> {
    let starmath = panoxide_math::tex_to_starmath(kind, tex).ok()?;
    let mut math = panoxide_math::tex_to_mathml_element(kind, tex).ok()?;
    let source = tex.lines().collect::<Vec<_>>().join("\n%% ");
    let annotation = Element::new("annotation")
        .attr("encoding", "StarMath 5.0")
        .text(format!("{starmath}\n%% TeX: {source}"));
    let mut semantics = Element::new("semantics");
    semantics.children = std::mem::take(&mut math.children);
    Some(math.child(semantics.child(annotation)).to_html())
}
