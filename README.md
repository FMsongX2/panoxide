# panoxide

*pandoc, oxidized.* Rust is iron oxide; panoxide is [pandoc](https://pandoc.org)
rebuilt in Rust.

panoxide converts documents between the same formats as pandoc, takes the same
command-line options, and aims for the same bytes of output. It is a single
binary, starts in milliseconds and is licensed MIT OR Apache-2.0.

```bash
panoxide report.md -o report.docx
panoxide -s --toc --citeproc paper.md -o paper.html
panoxide -f docx -t gfm --extract-media=img notes.docx -o notes.md
panoxide -L filter.lua -t typst book.org
```

## Compatibility

The reference is pandoc 3.12.1. The test runner feeds the same input and options
to both programs and compares exit code and output byte for byte, over pandoc's
own command and reader tests, the CommonMark specification, and eight documents
written to every output format.

**4570 of 4573 cases are identical.** The other three are the shell completion
scripts, which name the program. [SCOREBOARD.md](SCOREBOARD.md) has the result
per format, and CI repeats the comparison on every push.

Test suites only cover what someone thought of, so panoxide is also compared on
real documents that are in no test suite:

| Input | Compared | Identical |
|---|---:|---:|
| Markdown files, each with a random variant and extensions | 8137 | 8122 |
| Markdown files to random output formats and options | 3000 | 2997 |
| LaTeX sources of arXiv papers | 300 | 298 |
| Word documents | 1223 | 1219 |
| ODT, PowerPoint, Excel and RTF files | 868 | 866 |
| HTML pages, EPUB, FB2, JATS and DocBook files | 244 | 244 |
| Org and reStructuredText files | 678 | 678 |
| MediaWiki, DokuWiki and AsciiDoc pages | 208 | 208 |
| Unix manual pages | 1200 | 1199 |
| CSL citation styles, on a document with 25 citations | 825 | 825 |

In several of the remaining cases pandoc runs out of memory or the input is
damaged and only the error message differs.

What works:

- all input and output formats of pandoc 3.12.1, with their extensions
- templates, metadata files, defaults files, `--extract-media`, `--embed-resources`
- citations with CSL styles, BibTeX, BibLaTeX, CSL JSON and RIS bibliographies
- JSON filters, Lua filters, custom Lua readers and writers, `panoxide lua`
- TeX math to MathML, OMML, Typst, eqn and StarMath, and back to TeX
- syntax highlighting with KDE syntax definitions, pandoc's styles and theme files
- PDF output through the same external engines
- `panoxide server`, the HTTP API of `pandoc-server`

### Known differences

- **Default documents and style sheets.** pandoc's `reference.docx`,
  `reference.odt`, `reference.pptx` and `epub.css` are GPL. panoxide ships its
  own, so files made without `--reference-doc` or `--css` look different. The
  tests compare both programs with pandoc's files installed. To use them, put
  them into the user data directory:

  ```bash
  pandoc --print-default-data-file reference.docx > ~/.local/share/pandoc/reference.docx
  ```

- **Syntax definitions.** Definitions under a permissive license are built in.
  Those for many common languages (C, Python, Bash, HTML, ...) are GPL, LGPL or
  carry no license statement; `panoxide install-syntax` downloads them from KDE.
  Until then such code blocks are written without highlighting, with a warning.
- **Texts that name the program**, such as `--help`, `--version` and shell
  completion scripts.
- **Messages.** Warnings and error messages on standard error are not yet the
  same: with them compared, 162 more corpus cases differ, mostly by the detail
  text of math conversion warnings. `--trace` prints nothing.
- **Refused input.** Some input ends with `not implemented yet` and exit code
  99: documents nested hundreds to thousands of levels deep (the limit depends
  on the format), very large sparse spreadsheets, RTF styles based on each
  other, a `lang` with a Chinese collation keyword in citations, and in Lua
  `tostring` of writer options, highlighting styles other than the default as
  tables, and encrypted zip entries. pandoc itself loops forever on a few of
  these, such as footnotes that refer to themselves in djot.
- **Remote images.** They are downloaded where pandoc would, for example into
  docx and EPUB files. Some builds of pandoc have no HTTP support and leave them
  out.

If the output differs from pandoc 3.12.1 in any other way, it is a bug. Please
report it with the input and the command line.

## Installation

Download a binary for Linux, macOS or Windows from the
[releases](https://github.com/FMsongX2/panoxide/releases), or build it with a
Rust toolchain and a C compiler (for the bundled Lua interpreter):

```bash
cargo install --git https://github.com/FMsongX2/panoxide panoxide-cli
```

Then install the syntax definitions that cannot be bundled:

```bash
panoxide install-syntax
```

The user data directory is the same as pandoc's, so existing templates, filters
and defaults files are found. To use panoxide where a script calls `pandoc`,
link it under that name:

```bash
ln -s "$(command -v panoxide)" ~/.local/bin/pandoc
```

## Speed

Best of five runs on an Apple M5 Pro, process start included:

| Conversion | pandoc | panoxide |
|---|---:|---:|
| one line of Markdown to HTML | 26 ms | 4 ms |
| pandoc's manual (300 KB of Markdown) to HTML | 625 ms | 34 ms |
| the manual to LaTeX | 683 ms | 41 ms |
| the manual to docx | 710 ms | 47 ms |
| the manual to EPUB | 749 ms | 41 ms |
| a docx file with tables to Markdown | 41 ms | 5 ms |
| pandoc's LaTeX test document to HTML | 45 ms | 6 ms |

Converting the manual to HTML takes 56 MB of memory instead of 292 MB, and the
binary is 36 MB instead of 270 MB.

## Using it as a library

Every format is its own crate around the document model in `panoxide-ast`,
whose JSON form is pandoc's. A reader is a function from input to `Pandoc`, a
writer a function from `Pandoc` to output:

```rust
use panoxide_core::{ext::default_extensions, Env, Input, ReaderOptions, WriterOptions};

let mut env = Env::default();
let ropts = ReaderOptions { extensions: default_extensions("markdown"), ..Default::default() };
let doc = panoxide_markdown_reader::read_markdown(&Input::Text("*hi*".into()), &ropts, &mut env)?;
let wopts = WriterOptions { extensions: default_extensions("html"), ..Default::default() };
let html = panoxide_html::write_html(&doc, &wopts, &mut env)?;
```

| Crates | Contents |
|---|---|
| `panoxide-ast`, `panoxide-core` | document model, options, extensions, shared helpers |
| `panoxide-layout`, `panoxide-template` | pretty printer and template engine |
| `panoxide-math`, `panoxide-highlight`, `panoxide-citeproc`, `panoxide-lua` | math, code highlighting, citations, Lua |
| `panoxide-writer` | sections, tables, table of contents for writers |
| one crate per format family | `panoxide-commonmark`, `panoxide-markdown-reader`, `panoxide-html`, `panoxide-latex`, `panoxide-docx`, ... |
| `panoxide-cli` | the `panoxide` binary |

## Development

```bash
cargo xtask fetch                             # test corpus and test data
cargo xtask test --from markdown --show 5     # cases read from markdown
cargo xtask test --to html --suite writer     # writer cases for html
cargo xtask test --scoreboard                 # everything
```

The runner needs pandoc 3.12.1 on `PATH`. [AGENTS.md](AGENTS.md) describes the
layout of the code and the licensing rules for contributions.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

panoxide is an independent implementation and is not affiliated with pandoc.
pandoc is GPL-2.0-or-later; none of its source code, data files or tests are
included here, and its behaviour was determined from its documentation and by
running it. Parts of panoxide are ported from permissively licensed libraries,
several of them by pandoc's author John MacFarlane (doclayout, doctemplates,
commonmark-hs, citeproc, typst-hs and others); each ported file names its
origin, and the license texts are in [licenses/](licenses).

Some bundled data has its own license: the CSL locales and the default Chicago
style are CC BY-SA 3.0, pandoc's templates are used under their BSD-3-Clause
option, and the syntax definitions come from KDE under the licenses stated in
[licenses/kde-syntax-definitions.txt](licenses/kde-syntax-definitions.txt).
