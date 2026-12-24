//! Expected results were produced by pandoc 3.12.1.

use super::*;
use panoxide_core::ext::parse_format_spec;

fn json(format: &str, text: &str) -> String {
    let spec = parse_format_spec(format, true).unwrap();
    let opts = ReaderOptions { extensions: spec.extensions, ..Default::default() };
    let doc = read(&Input::Text(text.into()), &opts, &mut Env::default()).unwrap();
    let json = doc.to_json();
    json[json.find("\"meta\"").unwrap()..].to_string()
}

#[test]
fn links_straddled_by_code() {
    assert_eq!(
        json("commonmark", "[a](b`)`c [x] [*y*][x]\n\n[x]: <u v> 'T'\n"),
        r##""meta":{},"blocks":[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["b`",""]]},{"t":"Str","c":"`c"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"x"}],["u v","T"]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Emph","c":[{"t":"Str","c":"y"}]}],["u v","T"]]}]}]}"##
    );
}

#[test]
fn quotes_after_links() {
    assert_eq!(
        json("commonmark+smart", "[a]'s 'b' \"c\"--d...\n\n[a]: /u\n"),
        r##""meta":{},"blocks":[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["/u",""]]},{"t":"Str","c":"’s"},{"t":"Space"},{"t":"Quoted","c":[{"t":"SingleQuote"},[{"t":"Str","c":"b"}]]},{"t":"Space"},{"t":"Quoted","c":[{"t":"DoubleQuote"},[{"t":"Str","c":"c"}]]},{"t":"Str","c":"–d…"}]}]}"##
    );
}

#[test]
fn emphasis_rule_of_three() {
    assert_eq!(
        json("commonmark", "***a** b* *c**d*e\n"),
        r##""meta":{},"blocks":[{"t":"Para","c":[{"t":"Emph","c":[{"t":"Strong","c":[{"t":"Str","c":"a"}]},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Space"},{"t":"Emph","c":[{"t":"Str","c":"c**d"}]},{"t":"Str","c":"e"}]}]}"##
    );
}

#[test]
fn list_spacing_and_lazy_lines() {
    assert_eq!(
        json("commonmark", "- a\n\n  b\nlazy\n- c\n\n\n7) d\n"),
        r##""meta":{},"blocks":[{"t":"BulletList","c":[[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"Para","c":[{"t":"Str","c":"b"},{"t":"SoftBreak"},{"t":"Str","c":"lazy"}]}],[{"t":"Para","c":[{"t":"Str","c":"c"}]}]]},{"t":"OrderedList","c":[[7,{"t":"Decimal"},{"t":"OneParen"}],[[{"t":"Plain","c":[{"t":"Str","c":"d"}]}]]]}]}"##
    );
}

#[test]
fn nested_divs() {
    assert_eq!(
        json("commonmark_x", "::: {#i .a k=\"v\"}\n:::: b\n- x\n::::\n:::\n"),
        r##""meta":{},"blocks":[{"t":"Div","c":[["i",["a"],[["k","v"]]],[{"t":"Div","c":[["",["b"],[]],[{"t":"BulletList","c":[[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]}]]}]]}]}"##
    );
}

#[test]
fn tables() {
    assert_eq!(
        json("gfm", "| a | b |\n|:--|--:|\n| `x\\|y` |\n\nno\n|\n"),
        r##""meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignLeft"},{"t":"ColWidthDefault"}],[{"t":"AlignRight"},{"t":"ColWidthDefault"}]],[["",[],[]],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"a"}]}]],[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"b"}]}]]]]]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Code","c":[["",[],[]],"x|y"]}]}]],[["",[],[]],{"t":"AlignDefault"},1,1,[]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"no"},{"t":"SoftBreak"},{"t":"Str","c":"|"}]}]}"##
    );
}

#[test]
fn footnotes_do_not_nest() {
    assert_eq!(
        json("gfm", "a[^1] [^2]\n\n[^1]: x[^2] [^1]\n\n[^2]: y\n"),
        r##""meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Note","c":[{"t":"Para","c":[{"t":"Str","c":"x"},{"t":"Str","c":""},{"t":"Space"},{"t":"Str","c":"[^1]"}]}]},{"t":"Space"},{"t":"Note","c":[{"t":"Para","c":[{"t":"Str","c":"y"}]}]}]}]}"##
    );
}

#[test]
fn fancy_and_task_lists() {
    assert_eq!(
        json("commonmark_x", "(i) a\n(ii) b\n\n- [ ] c\n- [x] d\n- e\n"),
        r##""meta":{},"blocks":[{"t":"OrderedList","c":[[1,{"t":"LowerRoman"},{"t":"TwoParens"}],[[{"t":"Plain","c":[{"t":"Str","c":"a"}]}],[{"t":"Plain","c":[{"t":"Str","c":"b"}]}]]]},{"t":"BulletList","c":[[{"t":"Plain","c":[{"t":"Str","c":"☐"},{"t":"Space"},{"t":"Str","c":"c"}]}],[{"t":"Plain","c":[{"t":"Str","c":"☒"},{"t":"Space"},{"t":"Str","c":"d"}]}]]},{"t":"BulletList","c":[[{"t":"Plain","c":[{"t":"Str","c":"e"}]}]]}]}"##
    );
}

#[test]
fn definition_lists() {
    assert_eq!(
        json("commonmark_x", "a\n: b\n: c\n\nd\n\n: e\n"),
        r##""meta":{},"blocks":[{"t":"DefinitionList","c":[[[{"t":"Str","c":"a"}],[[{"t":"Plain","c":[{"t":"Str","c":"b"}]}],[{"t":"Plain","c":[{"t":"Str","c":"c"}]}]]],[[{"t":"Str","c":"d"}],[[{"t":"Para","c":[{"t":"Str","c":"e"}]}]]]]}]}"##
    );
}

#[test]
fn identifiers_and_heading_references() {
    assert_eq!(
        json("commonmark_x", "# A 😄 b\n\n# A 😄 b\n\n# C {#x}\n\n[c] ![A 😄 b]\n"),
        r##""meta":{},"blocks":[{"t":"Header","c":[1,["a-smile-b",[],[]],[{"t":"Str","c":"A"},{"t":"Space"},{"t":"Str","c":"😄"},{"t":"Space"},{"t":"Str","c":"b"}]]},{"t":"Header","c":[1,["a-smile-b-1",[],[]],[{"t":"Str","c":"A"},{"t":"Space"},{"t":"Str","c":"😄"},{"t":"Space"},{"t":"Str","c":"b"}]]},{"t":"Header","c":[1,["x",[],[]],[{"t":"Str","c":"C"}]]},{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"c"}],["#x",""]]},{"t":"Space"},{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"A"},{"t":"Space"},{"t":"Str","c":"😄"},{"t":"Space"},{"t":"Str","c":"b"}],["#a-smile-b",""]]}]}]}"##
    );
}

#[test]
fn raw_attributes() {
    assert_eq!(
        json("commonmark_x", "`a`{=tex}\n\n``` {=html}\nb\n```\n"),
        r##""meta":{},"blocks":[{"t":"Para","c":[{"t":"RawInline","c":["tex","a"]}]},{"t":"RawBlock","c":["html","b\n"]}]}"##
    );
}

#[test]
fn bare_urls() {
    assert_eq!(
        json("gfm", "www.a.b/(c)). http://x.y/z&amp; a.b@c.d a_b@c\n"),
        r##""meta":{},"blocks":[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"www.a.b/(c)"}],["http://www.a.b/(c)",""]]},{"t":"Str","c":")."},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"http://x.y/z"}],["http://x.y/z",""]]},{"t":"Str","c":"&"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a.b@c.d"}],["mailto:a.b@c.d",""]]},{"t":"Space"},{"t":"Str","c":"a_b@c"}]}]}"##
    );
}

#[test]
fn gfm_math() {
    assert_eq!(
        json("gfm", "$`a\\\\{b\\\\}`$ $5 and $6\n\n```math\nx\n```\n"),
        r##""meta":{},"blocks":[{"t":"Para","c":[{"t":"Math","c":[{"t":"InlineMath"},"a\\{b\\}"]},{"t":"Space"},{"t":"Str","c":"$5"},{"t":"Space"},{"t":"Str","c":"and"},{"t":"Space"},{"t":"Str","c":"$6"}]},{"t":"Para","c":[{"t":"Math","c":[{"t":"DisplayMath"},"x"]}]}]}"##
    );
}

#[test]
fn alerts() {
    assert_eq!(
        json("gfm", "> [!TIP]\n> a\n"),
        r##""meta":{},"blocks":[{"t":"Div","c":[["",["tip"],[]],[{"t":"Div","c":[["",["title"],[]],[{"t":"Para","c":[{"t":"Str","c":"Tip"}]}]]},{"t":"Para","c":[{"t":"Str","c":"a"}]}]]}]}"##
    );
}

#[test]
fn wikilinks() {
    assert_eq!(
        json("commonmark+wikilinks_title_after_pipe", "[[a b|c]]\n"),
        r##""meta":{},"blocks":[{"t":"Para","c":[{"t":"Link","c":[["",["wikilink"],[]],[{"t":"Str","c":"c"}],["a b",""]]}]}]}"##
    );
}

#[test]
fn figures() {
    assert_eq!(
        json("commonmark+implicit_figures+attributes", "![a](b){#i .c}\n\n- ![a](b)\n"),
        r##""meta":{},"blocks":[{"t":"Figure","c":[["i",[],[]],[null,[{"t":"Plain","c":[{"t":"Str","c":"a"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",["c"],[]],[{"t":"Str","c":"a"}],["b",""]]}]}]]},{"t":"BulletList","c":[[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"a"}],["b",""]]}]}]]}]}"##
    );
}

#[test]
fn metadata_values() {
    assert_eq!(
        json("gfm+yaml_metadata_block", "---\na: '*x*'\nb: \"y\\n\"\nc: 1.50\nd: [yes, ~]\ne: '# z'\n---\nt\n"),
        r##""meta":{"a":{"t":"MetaInlines","c":[{"t":"Emph","c":[{"t":"Str","c":"x"}]}]},"b":{"t":"MetaBlocks","c":[{"t":"Para","c":[{"t":"Str","c":"y"}]}]},"c":{"t":"MetaInlines","c":[{"t":"Str","c":"1.5"}]},"d":{"t":"MetaList","c":[{"t":"MetaBool","c":true},{"t":"MetaString","c":""}]},"e":{"t":"MetaInlines","c":[{"t":"Str","c":"z"},{"t":"LineBreak"}]}},"blocks":[{"t":"Para","c":[{"t":"Str","c":"t"}]}]}"##
    );
}

#[test]
fn source_positions() {
    assert_eq!(
        json("commonmark+sourcepos", "# a\n\n> b\nc\n"),
        r##""meta":{},"blocks":[{"t":"Header","c":[1,["",[],[["data-pos","1:1-2:1"]]],[{"t":"Span","c":[["",[],[["wrapper","1"],["data-pos","1:3-1:4"]]],[{"t":"Str","c":"a"}]]}]]},{"t":"Div","c":[["",[],[["wrapper","1"],["data-pos","3:1-5:1"]]],[{"t":"BlockQuote","c":[{"t":"Div","c":[["",[],[["wrapper","1"],["data-pos","3:3-5:1"]]],[{"t":"Para","c":[{"t":"Span","c":[["",[],[["wrapper","1"],["data-pos","3:3-3:4"]]],[{"t":"Str","c":"b"}]]},{"t":"Span","c":[["",[],[["wrapper","1"],["data-pos",""]]],[{"t":"SoftBreak"}]]},{"t":"Span","c":[["",[],[["wrapper","1"],["data-pos","4:1-4:2"]]],[{"t":"Str","c":"c"}]]}]}]]}]}]]}]}"##
    );
}

#[test]
fn html_blocks() {
    assert_eq!(
        json("commonmark", "<!-- a -->\nb\n<div>\n*c*\n\n<pre>\nd\n"),
        r##""meta":{},"blocks":[{"t":"RawBlock","c":["html","<!-- a -->\n"]},{"t":"Para","c":[{"t":"Str","c":"b"}]},{"t":"RawBlock","c":["html","<div>\n*c*\n"]},{"t":"RawBlock","c":["html","<pre>\nd\n\n"]}]}"##
    );
}

#[test]
fn malformed_input_does_not_panic() {
    let opts = ReaderOptions {
        extensions: panoxide_core::ext::default_extensions("commonmark_x"),
        ..Default::default()
    };
    let read = |s: &str| read(&Input::Text(s.into()), &opts, &mut Env::default());
    for piece in ["[", "![", "](", "`", "``` {", "$", "{.a", ":::", "[^", "*", "~", "'", "<", "|", "\\", "&#", "- ", "\u{0}"] {
        for n in [1, 2, 3, 40] {
            assert!(read(&piece.repeat(n)).is_ok(), "{piece} {n}");
        }
    }
    assert!(read(&">".repeat(5000)).is_err());
    assert!(read(&"[".repeat(20_000)).is_ok());
    assert_eq!(
        read("{.a}\n b\n").unwrap_err().to_string(),
        "Error at (line 2, column 2):\nunexpected b\n b\n ^"
    );
}
