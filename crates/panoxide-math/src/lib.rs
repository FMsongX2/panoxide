//! Conversion between math notations. Behaviour is specified by observing pandoc's output.
//!
//! Every function returns `Err(message)` when the input cannot be parsed;
//! callers then fall back to raw TeX and warn, like pandoc.

mod alphabets;
pub mod ast;
mod eqn;
mod inlines;
mod mathml;
mod omml;
mod space;
mod starmath;
mod symbols;
mod tables;
mod tex;
mod tex_tables;
mod typst;
mod xml;

pub use ast::{Align, Class, Exp, Fence, FracKind, Strike, Style};
pub use xml::{Element, Node};

use panoxide_core::ast::{Inline, MathType};

type Res<T> = Result<T, String>;

/// `<math>...</math>` as emitted by `pandoc --mathml` (without the TeX annotation when `annotate` is false).
pub fn tex_to_mathml(kind: MathType, tex: &str, annotate: bool) -> Res<String> {
    let mut math = tex_to_mathml_element(kind, tex)?;
    if annotate {
        let body = std::mem::take(&mut math.children);
        let mut semantics = Element::new("semantics");
        semantics.children = body;
        math = math.child(
            semantics.child(
                Element::new("annotation")
                    .attr("encoding", "application/x-tex")
                    .text(tex),
            ),
        );
    }
    Ok(math.to_html())
}

/// The `<math>` element without annotation, for writers that need another
/// prefix or serialization.
pub fn tex_to_mathml_element(kind: MathType, tex: &str) -> Res<Element> {
    Ok(mathml::write(is_display(kind), &tex::parse(tex)?))
}

fn is_display(kind: MathType) -> bool {
    matches!(kind, MathType::DisplayMath)
}

/// `<m:oMath>` / `<m:oMathPara>` as emitted in docx output.
pub fn tex_to_omml(kind: MathType, tex: &str) -> Res<String> {
    let math = omml::write(is_display(kind), &tex::parse(tex)?);
    Ok(if is_display(kind) {
        let jc = Element::new("m:jc").attr("m:val", "center");
        Element::new("m:oMathPara")
            .child(Element::new("m:oMathParaPr").child(jc))
            .child(math)
            .to_xml()
    } else {
        math.to_xml()
    })
}

/// Typst math source, without the surrounding dollar signs.
pub fn tex_to_typst(kind: MathType, tex: &str) -> Res<String> {
    Ok(typst::write(is_display(kind), &tex::parse(tex)?))
}

/// eqn source, without delimiters.
pub fn tex_to_eqn(kind: MathType, tex: &str) -> Res<String> {
    Ok(eqn::write(is_display(kind), &tex::parse(tex)?))
}

/// StarMath 5.0 source for OpenDocument formulas, without the comment that
/// repeats the TeX.
pub fn tex_to_starmath(kind: MathType, tex: &str) -> Res<String> {
    starmath::write(is_display(kind), &tex::parse(tex)?)
        .ok_or_else(|| "delimiter without StarMath name".into())
}

/// Unicode/emphasis approximation used by formats without math support.
/// `Err` when the formula is too complex and must be shown as raw TeX.
pub fn tex_to_inlines(_kind: MathType, tex: &str) -> Res<Vec<Inline>> {
    inlines::write(&tex::parse(tex)?).ok_or_else(|| "too complex for plain text".into())
}

/// TeX for a MathML `<math>` element.
pub fn mathml_to_tex(xml: &str) -> Res<String> {
    mathml_element_to_tex(&single_element(xml)?)
}

/// TeX for a parsed MathML `<math>` element. Empty when nothing is visible.
pub fn mathml_element_to_tex(math: &panoxide_core::xml::Element) -> Res<String> {
    Ok(tex::write(&mathml::read(math)?))
}

fn single_element(xml: &str) -> Res<panoxide_core::xml::Element> {
    use panoxide_core::xml::{parse_nodes, Node};
    let opts = panoxide_core::ReaderOptions::default();
    let nodes = parse_nodes(xml, &opts, true).map_err(|e| e.to_string())?;
    nodes
        .into_iter()
        .find_map(|n| match n {
            Node::Elem(e) => Some(e),
            Node::Text(_) => None,
        })
        .ok_or_else(|| "no element".into())
}

/// TeX for an OMML `<m:oMath>` element.
pub fn omml_to_tex(xml: &str) -> Res<String> {
    Ok(omml_element_to_tex(&single_element(xml)?))
}

/// TeX for a parsed OMML `<m:oMath>` or `<m:oMathPara>` element. Empty when
/// nothing is visible.
pub fn omml_element_to_tex(math: &panoxide_core::xml::Element) -> String {
    tex::write(&omml::read(math))
}

/// TeX for an expression tree; the writer behind [`mathml_to_tex`] and [`omml_to_tex`].
pub fn exprs_to_tex(_kind: MathType, exps: &[Exp]) -> String {
    tex::write(exps)
}

/// Apostrophes for a symbol made of primes.
fn prime_marks(s: &str) -> Option<String> {
    let mut n = 0;
    for c in s.chars() {
        n += match c {
            '′' => 1,
            '″' => 2,
            '‴' => 3,
            '⁗' => 4,
            _ => return None,
        };
    }
    (n > 0).then(|| "'".repeat(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INLINE: MathType = MathType::InlineMath;
    const DISPLAY: MathType = MathType::DisplayMath;

    fn mathml(tex: &str) -> String {
        tex_to_mathml(INLINE, tex, false).unwrap()
    }

    #[test]
    fn malformed_tex_is_an_error_not_a_panic() {
        for tex in [
            "{",
            "}",
            "\\frac{a}",
            "a^b^",
            "\\begin{matrix} a",
            "\\nosuchcommand",
            "\\",
        ] {
            assert!(tex_to_mathml(INLINE, tex, true).is_err(), "{tex}");
        }
    }

    #[test]
    fn mathml_fences_and_accents() {
        for (mathml, tex) in [
            ("<mfenced><mrow><mn>1</mn><mo>|</mo><mi>j</mi></mrow></mfenced>", "\\left( 1 \\middle| j \\right)"),
            ("<mfenced open='' close=''><mi>S</mi></mfenced>", "S"),
            ("<mo>(</mo><mfrac linethickness='0pt'><mi>a</mi><mi>b</mi></mfrac><mo>)</mo>", "\\binom{a}{b}"),
            ("<mover accent='true'><mrow><mi>a</mi><mo>+</mo></mrow><mo>¯</mo></mover>", "\\overline{a+}"),
            ("<mover accent='false'><mi>a</mi><mo>¯</mo></mover>", "\\overset{¯}{a}"),
        ] {
            assert_eq!(mathml_to_tex(&format!("<math>{mathml}</math>")).unwrap(), tex);
        }
    }

    #[test]
    fn deep_nesting_terminates() {
        for (open, close) in [("{", "}"), ("\\sqrt{", "}"), ("\\left(", "\\right)")] {
            let tex = open.repeat(20_000) + "a" + &close.repeat(20_000);
            let _ = tex_to_mathml(INLINE, &tex, false);
        }
        let xml = format!(
            "<math>{}<mi>a</mi>{}</math>",
            "<mrow>".repeat(1000),
            "</mrow>".repeat(1000)
        );
        let _ = mathml_to_tex(&xml);
    }

    #[test]
    fn leading_minus_is_not_an_operator() {
        assert!(!mathml("-a").contains("<mo>"));
        assert!(mathml("b-a").contains("<mo>\u{2212}</mo>"));
    }

    #[test]
    fn mathml_round_trip_keeps_structure() {
        let cases = [
            ("a_{1}^{2} + b", "a_{1}^{2} + b"),
            ("\\frac{a}{b + c}", "\\frac{a}{b + c}"),
            ("\\sqrt[3]{x}", "\\sqrt[3]{x}"),
            (
                "\\left( \\frac{a}{b} \\right)^{2}",
                "\\left( \\frac{a}{b} \\right)^{2}",
            ),
            ("\\hat{ab}", "\\widehat{ab}"),
            (
                "\\begin{pmatrix}a&b\\\\c&d\\end{pmatrix}",
                "\\begin{pmatrix}\na & b \\\\\nc & d\n\\end{pmatrix}",
            ),
        ];
        for (tex, expected) in cases {
            assert_eq!(mathml_to_tex(&mathml(tex)).unwrap(), expected);
        }
    }

    #[test]
    fn unmatched_mathml_fences_get_empty_partners() {
        let xml = "<math><mo>(</mo><mfrac><mi>a</mi><mi>b</mi></mfrac></math>";
        assert_eq!(mathml_to_tex(xml).unwrap(), "\\left( \\frac{a}{b} \\right.");
        let xml = "<math><mi>x</mi><mo>\u{2192}</mo><mi>y</mi></math>";
        assert_eq!(
            mathml_to_tex(xml).unwrap(),
            "\\left. x\\rightarrow y \\right."
        );
    }

    #[test]
    fn mathml_with_missing_arguments_is_an_error() {
        assert!(mathml_to_tex("<math><mfrac><mi>a</mi></mfrac></math>").is_err());
        assert!(mathml_to_tex("<math><mtable><mi>a</mi></mtable></math>").is_err());
    }

    #[test]
    fn omml_round_trip() {
        let cases = [
            ("x^{2} + 1", "x^{2} + 1"),
            ("\\sum_{i=1}^n i", "\\sum_{i = 1}^{n}i"),
            ("\\binom{n}{k}", "\\binom{n}{k}"),
        ];
        for (tex, expected) in cases {
            let omml = tex_to_omml(DISPLAY, tex).unwrap();
            assert_eq!(omml_to_tex(&omml).unwrap(), expected);
        }
    }

    #[test]
    fn omml_skips_incomplete_elements() {
        let xml = "<m:oMath><m:f/><m:r><m:t>b</m:t></m:r></m:oMath>";
        assert_eq!(omml_to_tex(xml).unwrap(), "b");
    }

    #[test]
    fn display_decides_about_limits_and_fraction_size() {
        assert_eq!(
            tex_to_starmath(DISPLAY, "\\sum_a^b x").unwrap(),
            "sum from a to b x"
        );
        assert_eq!(tex_to_starmath(INLINE, "\\sum_a^b x").unwrap(), "sum_a^b x");
        assert_eq!(
            tex_to_starmath(INLINE, "\\frac ab").unwrap(),
            "size*0.7 {a over b}"
        );
    }

    #[test]
    fn text_stays_in_one_piece() {
        let inlines = tex_to_inlines(INLINE, "a\\text{ is odd}").unwrap();
        assert!(matches!(&inlines[1], Inline::Str(s) if &**s == " is odd"));
    }
}
