//! Conversion of small documents, checked against pandoc's output.

use panoxide_core::ast::{Attr, Block, Inline, Target};
use panoxide_core::builder::text;
use panoxide_core::{Env, Input, ReaderOptions};
use std::io::Write;

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn read(body: &str) -> Vec<Block> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let parts = [
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
                <Relationship Id="r1" Type="{OFFICE}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        ("word/document.xml", format!("<w:document {NS}><w:body>{body}</w:body></w:document>")),
        (
            "word/styles.xml",
            format!(
                r#"<w:styles {NS}><w:style w:type="paragraph" w:styleId="H"><w:name w:val="heading 1"/></w:style></w:styles>"#
            ),
        ),
    ];
    for (name, content) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    let input = Input::Bytes(zip.finish().unwrap().into_inner());
    panoxide_docx_reader::read_docx(&input, &ReaderOptions::default(), &mut Env::default()).unwrap().blocks
}

fn run(props: &str, text: &str) -> String {
    format!(r#"<w:r><w:rPr>{props}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn field_char(kind: &str) -> String {
    format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#)
}

fn link(content: &str, url: &str) -> Inline {
    Inline::Link(Attr::empty(), text(content), Target(url.into(), String::new()))
}

#[test]
fn runs_merge_under_shared_formatting() {
    let body = format!("<w:p>{}{}{}</w:p>", run("<w:b/>", "a "), run("<w:b/><w:i/>", "b"), run("", " c"));
    let bold = Inline::Strong(vec![Inline::Str("a".into()), Inline::Space, Inline::Emph(text("b"))]);
    assert_eq!(read(&body), [Block::Para(vec![bold, Inline::Space, Inline::Str("c".into())])]);
}

#[test]
fn fields_span_paragraphs() {
    let body = format!(
        r#"<w:p>{}<w:r><w:instrText>HYPERLINK "u"</w:instrText></w:r>{}{}</w:p><w:p>{}{}{}</w:p>"#,
        field_char("begin"),
        field_char("separate"),
        run("", "a"),
        run("", "b"),
        field_char("end"),
        run("", "c"),
    );
    let last = Block::Para(vec![link("b", "u"), Inline::Str("c".into())]);
    assert_eq!(read(&body), [Block::Para(vec![link("a", "u")]), last]);
}

#[test]
fn bookmarks_in_headings_refer_to_the_heading() {
    let body = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="H"/></w:pPr><w:bookmarkStart w:id="1" w:name="_Toc1"/>{}</w:p>
        <w:p><w:hyperlink w:anchor="_Toc1">{}</w:hyperlink></w:p>"#,
        run("", "One two"),
        run("", "see"),
    );
    let id = Attr("one-two".into(), vec![], vec![]);
    assert_eq!(read(&body), [Block::Header(1, id, text("One two")), Block::Para(vec![link("see", "#one-two")])]);
}

#[test]
fn merged_cells_extend_the_cell_above() {
    let cell = |props: &str, t: &str| format!("<w:tc><w:tcPr>{props}</w:tcPr><w:p>{}</w:p></w:tc>", run("", t));
    let body = format!(
        "<w:tbl><w:tblGrid><w:gridCol w:w=\"1\"/><w:gridCol w:w=\"1\"/></w:tblGrid><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>",
        cell(r#"<w:vMerge w:val="restart"/>"#, "a"),
        cell("", "b"),
        cell("<w:vMerge/>", "hidden"),
        cell("", "c"),
    );
    let blocks = read(&body);
    let [Block::Table(_, _, _, _, bodies, _)] = &blocks[..] else { panic!("{blocks:?}") };
    let spans: Vec<Vec<i64>> = bodies[0].3.iter().map(|r| r.1.iter().map(|c| c.2).collect()).collect();
    assert_eq!(spans, [vec![2, 1], vec![1]]);
}
