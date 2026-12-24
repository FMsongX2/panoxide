# panoxide scoreboard

Identical to pandoc 3.12.1: **4570/4573 cases (99.9%)**. Missing = format or option not implemented yet; fail = implemented but output differs.

3 of the 3 failures are intended: shell completion scripts name the program.

| Suite | Pass | Fail | Missing | Total | % |
|---|---:|---:|---:|---:|---:|
| command | 1844 | 3 | 0 | 1847 | 99.8 |
| reader | 206 | 0 | 0 | 206 | 100.0 |
| spec | 1304 | 0 | 0 | 1304 | 100.0 |
| writer | 1216 | 0 | 0 | 1216 | 100.0 |

## Readers

| Format | Pass | Fail | Missing | Total | % |
|---|---:|---:|---:|---:|---:|
| commonmark | 1319 | 0 | 0 | 1319 | 100.0 |
| markdown | 690 | 3 | 0 | 693 | 99.6 |
| latex | 363 | 0 | 0 | 363 | 100.0 |
| html | 173 | 0 | 0 | 173 | 100.0 |
| biblatex | 129 | 0 | 0 | 129 | 100.0 |
| native | 108 | 0 | 0 | 108 | 100.0 |
| docx | 96 | 0 | 0 | 96 | 100.0 |
| rst | 86 | 0 | 0 | 86 | 100.0 |
| org | 59 | 0 | 0 | 59 | 100.0 |
| odt | 53 | 0 | 0 | 53 | 100.0 |
| gfm | 30 | 0 | 0 | 30 | 100.0 |
| docbook | 29 | 0 | 0 | 29 | 100.0 |
| mediawiki | 27 | 0 | 0 | 27 | 100.0 |
| jats | 25 | 0 | 0 | 25 | 100.0 |
| rtf | 24 | 0 | 0 | 24 | 100.0 |
| typst | 20 | 0 | 0 | 20 | 100.0 |
| man | 17 | 0 | 0 | 17 | 100.0 |
| dokuwiki | 11 | 0 | 0 | 11 | 100.0 |
| csl | 10 | 0 | 0 | 10 | 100.0 |
| textile | 10 | 0 | 0 | 10 | 100.0 |
| epub | 8 | 0 | 0 | 8 | 100.0 |
| fb2 | 6 | 0 | 0 | 6 | 100.0 |
| bibtex | 5 | 0 | 0 | 5 | 100.0 |
| ipynb | 5 | 0 | 0 | 5 | 100.0 |
| markdown_mmd | 5 | 0 | 0 | 5 | 100.0 |
| djot | 4 | 0 | 0 | 4 | 100.0 |
| mdoc | 4 | 0 | 0 | 4 | 100.0 |
| muse | 4 | 0 | 0 | 4 | 100.0 |
| yaml | 4 | 0 | 0 | 4 | 100.0 |
| jira | 3 | 0 | 0 | 3 | 100.0 |
| opml | 3 | 0 | 0 | 3 | 100.0 |
| pod | 3 | 0 | 0 | 3 | 100.0 |
| tikiwiki | 3 | 0 | 0 | 3 | 100.0 |
| commonmark_x | 2 | 0 | 0 | 2 | 100.0 |
| csv | 2 | 0 | 0 | 2 | 100.0 |
| markdown_strict | 2 | 0 | 0 | 2 | 100.0 |
| asciidoc | 1 | 0 | 0 | 1 | 100.0 |
| creole | 1 | 0 | 0 | 1 | 100.0 |
| endnotexml | 1 | 0 | 0 | 1 | 100.0 |
| haddock | 1 | 0 | 0 | 1 | 100.0 |
| pptx | 1 | 0 | 0 | 1 | 100.0 |
| ris | 1 | 0 | 0 | 1 | 100.0 |
| t2t | 1 | 0 | 0 | 1 | 100.0 |
| tsv | 1 | 0 | 0 | 1 | 100.0 |
| twiki | 1 | 0 | 0 | 1 | 100.0 |
| vimwiki | 1 | 0 | 0 | 1 | 100.0 |
| xlsx | 1 | 0 | 0 | 1 | 100.0 |
| yml | 1 | 0 | 0 | 1 | 100.0 |

## Writers

| Format | Pass | Fail | Missing | Total | % |
|---|---:|---:|---:|---:|---:|
| html | 918 | 3 | 0 | 921 | 99.7 |
| json | 668 | 0 | 0 | 668 | 100.0 |
| native | 564 | 0 | 0 | 564 | 100.0 |
| markdown | 352 | 0 | 0 | 352 | 100.0 |
| plain | 148 | 0 | 0 | 148 | 100.0 |
| latex | 137 | 0 | 0 | 137 | 100.0 |
| typst | 88 | 0 | 0 | 88 | 100.0 |
| rst | 59 | 0 | 0 | 59 | 100.0 |
| gfm | 51 | 0 | 0 | 51 | 100.0 |
| opendocument | 48 | 0 | 0 | 48 | 100.0 |
| asciidoc | 47 | 0 | 0 | 47 | 100.0 |
| org | 43 | 0 | 0 | 43 | 100.0 |
| html5 | 41 | 0 | 0 | 41 | 100.0 |
| commonmark | 40 | 0 | 0 | 40 | 100.0 |
| markdown_strict | 37 | 0 | 0 | 37 | 100.0 |
| mediawiki | 37 | 0 | 0 | 37 | 100.0 |
| jats | 35 | 0 | 0 | 35 | 100.0 |
| revealjs | 31 | 0 | 0 | 31 | 100.0 |
| beamer | 27 | 0 | 0 | 27 | 100.0 |
| icml | 27 | 0 | 0 | 27 | 100.0 |
| csljson | 24 | 0 | 0 | 24 | 100.0 |
| texinfo | 24 | 0 | 0 | 24 | 100.0 |
| man | 22 | 0 | 0 | 22 | 100.0 |
| bibtex | 21 | 0 | 0 | 21 | 100.0 |
| context | 21 | 0 | 0 | 21 | 100.0 |
| docbook | 20 | 0 | 0 | 20 | 100.0 |
| biblatex | 19 | 0 | 0 | 19 | 100.0 |
| commonmark_x | 19 | 0 | 0 | 19 | 100.0 |
| djot | 19 | 0 | 0 | 19 | 100.0 |
| dokuwiki | 19 | 0 | 0 | 19 | 100.0 |
| html4 | 19 | 0 | 0 | 19 | 100.0 |
| ms | 19 | 0 | 0 | 19 | 100.0 |
| ansi | 18 | 0 | 0 | 18 | 100.0 |
| jira | 18 | 0 | 0 | 18 | 100.0 |
| markdown_mmd | 18 | 0 | 0 | 18 | 100.0 |
| muse | 18 | 0 | 0 | 18 | 100.0 |
| textile | 18 | 0 | 0 | 18 | 100.0 |
| fb2 | 17 | 0 | 0 | 17 | 100.0 |
| haddock | 17 | 0 | 0 | 17 | 100.0 |
| jats_archiving | 17 | 0 | 0 | 17 | 100.0 |
| jats_publishing | 17 | 0 | 0 | 17 | 100.0 |
| xwiki | 17 | 0 | 0 | 17 | 100.0 |
| zimwiki | 17 | 0 | 0 | 17 | 100.0 |
| asciidoc_legacy | 16 | 0 | 0 | 16 | 100.0 |
| asciidoctor | 16 | 0 | 0 | 16 | 100.0 |
| bbcode | 16 | 0 | 0 | 16 | 100.0 |
| bbcode_fluxbb | 16 | 0 | 0 | 16 | 100.0 |
| bbcode_hubzilla | 16 | 0 | 0 | 16 | 100.0 |
| bbcode_phpbb | 16 | 0 | 0 | 16 | 100.0 |
| bbcode_steam | 16 | 0 | 0 | 16 | 100.0 |
| bbcode_xenforo | 16 | 0 | 0 | 16 | 100.0 |
| chunkedhtml | 16 | 0 | 0 | 16 | 100.0 |
| docbook4 | 16 | 0 | 0 | 16 | 100.0 |
| docbook5 | 16 | 0 | 0 | 16 | 100.0 |
| docx | 16 | 0 | 0 | 16 | 100.0 |
| dzslides | 16 | 0 | 0 | 16 | 100.0 |
| epub | 16 | 0 | 0 | 16 | 100.0 |
| epub2 | 16 | 0 | 0 | 16 | 100.0 |
| epub3 | 16 | 0 | 0 | 16 | 100.0 |
| fodt | 16 | 0 | 0 | 16 | 100.0 |
| ipynb | 16 | 0 | 0 | 16 | 100.0 |
| jats_articleauthoring | 16 | 0 | 0 | 16 | 100.0 |
| markdown_github | 16 | 0 | 0 | 16 | 100.0 |
| markdown_phpextra | 16 | 0 | 0 | 16 | 100.0 |
| markua | 16 | 0 | 0 | 16 | 100.0 |
| odt | 16 | 0 | 0 | 16 | 100.0 |
| opml | 16 | 0 | 0 | 16 | 100.0 |
| pptx | 16 | 0 | 0 | 16 | 100.0 |
| rtf | 16 | 0 | 0 | 16 | 100.0 |
| s5 | 16 | 0 | 0 | 16 | 100.0 |
| slideous | 16 | 0 | 0 | 16 | 100.0 |
| slidy | 16 | 0 | 0 | 16 | 100.0 |
| t2t | 16 | 0 | 0 | 16 | 100.0 |
| tei | 16 | 0 | 0 | 16 | 100.0 |
| vimdoc | 16 | 0 | 0 | 16 | 100.0 |
| xml | 16 | 0 | 0 | 16 | 100.0 |
