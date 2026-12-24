//! Readers: csv, tsv, xlsx, ipynb, rtf. Writers: ipynb, rtf.

mod csv;
mod ipynb;
mod rtf;
mod writers;
mod xlsx;

pub use ipynb::filter_output as filter_ipynb_output;
pub use ipynb::json;
pub use writers::{write_ipynb, write_rtf};

use panoxide_core::{ast::Pandoc, Env, Input, ReaderOptions, Result};

/// Reads `csv`.
pub fn read_csv(input: &Input, opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    csv::read(input, opts, ',', true)
}

/// Reads `tsv`.
pub fn read_tsv(input: &Input, opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    csv::read(input, opts, '\t', false)
}

/// Reads `xlsx`.
pub fn read_xlsx(input: &Input, _opts: &ReaderOptions, _env: &mut Env) -> Result<Pandoc> {
    xlsx::read(input)
}

/// Reads `ipynb`.
pub fn read_ipynb(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    ipynb::read(input, opts, env)
}

/// Reads `rtf`.
pub fn read_rtf(input: &Input, opts: &ReaderOptions, env: &mut Env) -> Result<Pandoc> {
    rtf::read(input, opts, env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoxide_core::ast::{Block, Inline};
    use panoxide_core::util::stringify_blocks;

    fn read_with(reader: fn(&Input, &ReaderOptions, &mut Env) -> Result<Pandoc>, src: &str) -> Vec<Block> {
        reader(&Input::Text(src.into()), &ReaderOptions::default(), &mut Env::default()).unwrap().blocks
    }

    #[test]
    fn csv_quotes_may_hold_separators() {
        let blocks = read_with(read_csv, "a,\"b, \"\"c\"\"\"\n1,2\n");
        let [Block::Table(_, _, specs, head, bodies, _)] = &blocks[..] else { panic!("{blocks:?}") };
        let cells: Vec<_> = head.1[0].1.iter().map(|c| stringify_blocks(&c.4)).collect();
        assert_eq!((specs.len(), cells), (2, vec!["a".to_string(), "b, \"c\"".to_string()]));
        assert_eq!(bodies[0].3.len(), 1);
    }

    #[test]
    fn rtf_groups_limit_formatting() {
        let blocks = read_with(read_rtf, "{\\rtf1\\ansi a{\\b b\\'e9}c\\par}");
        let s = |s: &str| Inline::Str(s.into());
        assert_eq!(blocks, [Block::Para(vec![s("a"), Inline::Strong(vec![s("b"), s("é")]), s("c")])]);
    }

    #[test]
    fn rtf_hidden_destinations_still_define_styles() {
        let blocks = read_with(read_rtf, "{\\rtf1{\\*\\ud x{\\stylesheet{\\s1\\b Bold;}}\\par}{\\s1 a}\\par}");
        assert_eq!(blocks, [Block::Para(vec![Inline::Strong(vec![Inline::Str("a".into())])])]);
    }

    #[test]
    fn notebooks_are_checked() {
        let read = |src: &str| read_ipynb(&Input::Text(src.into()), &ReaderOptions::default(), &mut Env::default());
        let cell = r#"{"cell_type":"code","execution_count":2,"metadata":{},"outputs":[],"source":["x\n","y"]}"#;
        let doc = read(&format!(r#"{{"cells":[{cell}],"metadata":{{}},"nbformat":4,"nbformat_minor":5}}"#)).unwrap();
        let [Block::Div(attr, blocks)] = &doc.blocks[..] else { panic!("{doc:?}") };
        assert_eq!(attr.1, ["cell", "code"]);
        assert!(matches!(&blocks[..], [Block::CodeBlock(_, s)] if s == "x\ny"));
        assert!(read("{").is_err());
    }
}
