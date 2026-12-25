# Working on panoxide

panoxide is a drop-in replacement for pandoc written in Rust. The reference is
the `pandoc` binary on `PATH` (3.12.1). A feature is done only when panoxide's
exit code, standard output and standard error (warnings, `--verbose` and
`--trace` messages, error messages) are byte-identical to pandoc's for the same
arguments and input, with panoxide installed under the name `pandoc`.

## Licensing rules (strict)

panoxide is MIT OR Apache-2.0. pandoc is GPL-2.0-or-later.

- Never read, copy or translate the source code of pandoc
  (`jgm/pandoc`, including `pandoc-lua-engine`, `pandoc-server`), skylighting,
  texmath, or any other GPL package. Do not open those files on GitHub or
  Hackage either.
- Allowed sources of behaviour: running the `pandoc` binary, the pandoc manual
  (`MANUAL.txt`, pandoc.org docs, `doc/lua-filters.md`), and pandoc's test
  inputs and expected outputs in `target/upstream/` (used at test time only,
  never committed).
- BSD/MIT/ISC packages may be read and ported: pandoc-types, doclayout,
  doctemplates, commonmark-hs, commonmark-extensions, commonmark-pandoc,
  citeproc, unicode-collation, gridtables, djot, typst-hs, hslua modules,
  pandoc-lua-marshal, ipynb, zip-archive and the others listed under
  `licenses/`. texmath and skylighting are GPL and NOT allowed.
  A ported file starts with a comment naming the upstream package, version and
  module, followed by the upstream copyright line and license name, and the
  upstream license text is added under `licenses/`.
- No pandoc data files except the BSD templates already in
  `crates/panoxide-template/templates/`. `reference.docx`, `reference.odt`,
  `reference.pptx`, `epub.css` and the like are GPL: panoxide ships its own,
  independently written defaults, and `Env::data_file(name)` returns a user's
  replacement. The test runner points `PANOXIDE_DATA_DIR` at the files printed
  by the reference binary, so tests compare the code on equal data.

- Syntax definitions: `crates/panoxide-highlight/syntaxes/` holds only files
  that state one of these licenses: MIT, BSD, Apache-2.0 (also WITH
  LLVM-exception), ISC, CC0, public domain or WTFPL; list them in
  `licenses/kde-syntax-definitions.txt`. All others (GPL, LGPL, none stated, …)
  are pinned in `crates/panoxide-highlight/unbundled.txt`, which
  `panoxide install-syntax` downloads.

## Layout

- `crates/panoxide-ast`: AST with pandoc's JSON encoding. Stable; do not change
  its JSON shape.
- `crates/panoxide-core`: options, extensions, errors, walk, shared helpers.
  Changes here affect everyone: keep them additive and small.
- `crates/panoxide-layout` (pretty printer), `panoxide-template` (templates),
  `panoxide-math` (TeX/MathML/OMML/Typst/eqn), `panoxide-highlight` (code
  highlighting), `panoxide-citeproc`, `panoxide-lua`: shared engines. Format
  crates call these; they never reimplement them.
- Text writers build a `panoxide_layout::Doc`, turn metadata into a context
  with `panoxide_template::meta_context` (add the writer's own fields with
  `Context::set`/`define`) and return `panoxide_template::finish(..)`, which
  handles templates, `-V` variables, wrapping and the final newline.
- `crates/panoxide-writer`: sections, list markers, simple and grid tables
  shared by writers.
- One crate per format family (see `crates/`). Each exposes
  `read_<format>(&Input, &ReaderOptions, &mut Env) -> Result<Pandoc>` and/or
  `write_<format>(&Pandoc, &WriterOptions, &mut Env) -> Result<Output>`.
  The CLI registry (`crates/panoxide-cli/src/registry.rs`) already points to
  every function.
- Never emit output that you know differs from pandoc. `Error::not_implemented(..)`
  (exit code 99) is left only for input on which pandoc itself does not finish:
  it loops, or runs out of memory or time. Where pandoc finishes, panoxide
  gives the same result, however deep the nesting or large the input.

## Testing

Dependencies must be MIT, Apache-2.0, BSD, ISC, Zlib or MPL-2.0 licensed. Prefer
few, well-known crates, and reuse the ones other panoxide crates already use.

```bash
cargo xtask test --from markdown --show 5     # cases whose reader is markdown
cargo xtask test --to html --suite writer     # writer cases for html
cargo xtask test --filter command/1234        # one pandoc command test
cargo xtask test --scoreboard                 # everything; updates SCOREBOARD.md
```

The runner starts panoxide through a link named `pandoc`
(`target/difftest/bin/pandoc`) and compares standard error too. A case with the
same output but other messages has the status `Messages` and is listed in
`target/difftest/messages.md`.

Results: `target/difftest/failures.md`, `results.tsv`. Git worktrees share the
corpus and the cached pandoc outputs of the main checkout. To see what pandoc
does for an input, run `pandoc` directly.

Before committing: `cargo build --release`, `cargo clippy --all-targets`,
`cargo test`, and the relevant `cargo xtask test` subset with no regressions.
