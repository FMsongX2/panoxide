//! Tables and figures.

use crate::body::{starts_with_text, Part, Writer};
use crate::image::scale_images;
use crate::props::plain_text;
use crate::styles::Kind;
use crate::xml::{escape, val};
use panoxide_core::ast::*;
use panoxide_core::translations::Term;
use panoxide_core::{builder, ext, CaptionPosition, Result};
use std::fmt::Write;

/// Width of the text area that is divided among columns, in twips.
const TABLE_WIDTH: f64 = 7920.0;

/// Remaining rows and width of a cell that extends into the following rows.
type Pending = Vec<(i64, i64)>;

impl Writer<'_> {
    pub(crate) fn table(&mut self, t: &Table, out: &mut Vec<Part>) -> Result<()> {
        let mut caption = Vec::new();
        if !t.caption.1.is_empty() {
            let label = self.opts.has(ext::NATIVE_NUMBERING).then(|| {
                self.tables += 1;
                let id = if t.attr.0.is_empty() { format!("table{}", self.tables) } else { t.attr.0.clone() };
                self.caption_label(Term::Table, self.tables, &id)
            });
            caption = self.scoped(|c| c.list_level = None, |w| w.caption("Table Caption", &t.caption.1, label))?;
        }
        let above = self.opts.table_caption_position == CaptionPosition::Above;
        if above {
            out.append(&mut caption);
        }
        let xml = self.table_xml(t)?;
        out.push(Part::Table(xml));
        out.append(&mut caption);
        self.first_para = true;
        Ok(())
    }

    fn table_xml(&mut self, t: &Table) -> Result<String> {
        let Block::Table(attr, caption, specs, head, bodies, foot) = builder::table(
            t.attr.clone(),
            t.caption.clone(),
            t.colspecs.to_vec(),
            t.head.clone(),
            t.bodies.to_vec(),
            t.foot.clone(),
        ) else {
            return Ok(String::new());
        };
        let widths: Vec<f64> = specs.iter().map(|c| if let ColWidth::ColWidth(w) = c.1 { w } else { 0.0 }).collect();
        let relative = widths.iter().all(|w| *w > 0.0);
        let has_head = !head.1.is_empty();
        let style = attr.2.iter().find(|(k, _)| k == "custom-style").map_or("Table", |(_, v)| v);
        let flag = |b: bool| if b { "1" } else { "0" };

        let mut s = format!("<w:tbl><w:tblPr>{}", val("tblStyle", &self.styles.id(Kind::Table, style)));
        if relative {
            let _ = write!(
                s,
                "<w:tblW w:type=\"pct\" w:w=\"{}\" />",
                (widths.iter().sum::<f64>() * 5000.0).round_ties_even() as i64
            );
        } else {
            s += "<w:tblW w:type=\"auto\" w:w=\"0\" />";
        }
        if let Some(level) = self.ctx.list_level {
            let _ = write!(s, "<w:jc w:val=\"left\" /><w:tblInd w:w=\"{}\" w:type=\"dxa\" />", 720 * (level + 1));
        }
        if specs.iter().any(|c| c.1 != ColWidth::ColWidthDefault) {
            s += "<w:tblLayout w:type=\"fixed\" />";
        }
        let _ = write!(
            s,
            "<w:tblLook w:firstRow=\"{}\" w:lastRow=\"{}\" w:firstColumn=\"0\" w:lastColumn=\"0\" w:noHBand=\"0\" w:noVBand=\"0\" w:val=\"{}\" />",
            flag(has_head),
            flag(!foot.1.is_empty()),
            if has_head { "0020" } else { "0000" }
        );
        let title = plain_text(&caption.1);
        if !title.is_empty() {
            s += &val("tblCaption", &title);
        }
        if widths.is_empty() {
            return Ok(s + "</w:tblPr><w:tblGrid /></w:tbl>");
        }
        s += "</w:tblPr><w:tblGrid>";
        for w in &widths {
            let w = if relative { TABLE_WIDTH * w } else { TABLE_WIDTH / widths.len() as f64 };
            let _ = write!(s, "<w:gridCol w:w=\"{}\" />", w as i64);
        }
        s += "</w:tblGrid>";

        let aligns: Vec<Alignment> = specs.iter().map(|c| c.0).collect();
        self.in_table = true;
        self.scoped(
            |c| c.list_level = None,
            |w| {
                w.rows(&head.1, &aligns, true, &mut s)?;
                for TableBody(_, _, head, body) in &bodies {
                    w.rows(head, &aligns, false, &mut s)?;
                    w.rows(body, &aligns, false, &mut s)?;
                }
                w.rows(&foot.1, &aligns, false, &mut s)
            },
        )?;
        self.in_table = false;
        Ok(s + "</w:tbl>")
    }

    /// Rows of one section of a table whose cells fill the grid.
    fn rows(&mut self, rows: &[Row], aligns: &[Alignment], header: bool, s: &mut String) -> Result<()> {
        let mut pending: Pending = vec![(0, 0); aligns.len()];
        for Row(_, cells) in rows {
            *s += "<w:tr>";
            if header {
                *s += "<w:trPr><w:tblHeader w:val=\"on\" /></w:trPr>";
            }
            let mut cells = cells.iter();
            let mut col = 0;
            while col < aligns.len() {
                let (rows_left, width) = pending[col];
                if rows_left > 0 {
                    pending[col].0 -= 1;
                    let _ = write!(
                        s,
                        "<w:tc><w:tcPr><w:gridSpan w:val=\"{width}\" /><w:vMerge w:val=\"continue\" /></w:tcPr><w:p><w:pPr /></w:p></w:tc>"
                    );
                    col += width.max(1) as usize;
                    continue;
                }
                let Some(Cell(_, align, row_span, col_span, blocks)) = cells.next() else { break };
                pending[col] = (row_span - 1, *col_span);
                let mut props = String::new();
                if *col_span > 1 {
                    props += &val("gridSpan", &col_span.to_string());
                }
                if *row_span > 1 {
                    props += &val("vMerge", "restart");
                }
                let align = if *align == Alignment::AlignDefault { aligns[col] } else { *align };
                let align = match align {
                    Alignment::AlignLeft => Some("left"),
                    Alignment::AlignRight => Some("right"),
                    Alignment::AlignCenter => Some("center"),
                    Alignment::AlignDefault => None,
                };
                self.cell(&props, align, blocks, s)?;
                col += (*col_span).max(1) as usize;
            }
            *s += "</w:tr>";
        }
        Ok(())
    }

    fn cell(&mut self, props: &str, align: Option<&'static str>, blocks: &[Block], s: &mut String) -> Result<()> {
        self.first_para = true;
        *s += "<w:tc>";
        *s += &if props.is_empty() { "<w:tcPr />".into() } else { format!("<w:tcPr>{props}</w:tcPr>") };
        let content = self.scoped(
            |c| c.align.extend(align),
            |w| {
                let mut out = Vec::new();
                if blocks.is_empty() {
                    let style = w.styles.id(Kind::Paragraph, "Compact");
                    out.push(Part::Paragraph(format!("<w:p><w:pPr>{}</w:pPr></w:p>", val("pStyle", &style))));
                }
                w.blocks(blocks, &mut out).map(|()| out)
            },
        )?;
        content.iter().for_each(|p| *s += p.xml());
        // The last element of a cell must be a paragraph.
        let last = content.iter().rfind(|p| !matches!(p, Part::BookmarkEnd(_) | Part::Raw(_)));
        if !matches!(last, Some(Part::Paragraph(_))) {
            *s += "<w:p />";
        }
        *s += "</w:tc>";
        Ok(())
    }

    pub(crate) fn figure(
        &mut self,
        attr: &Attr,
        caption: &Caption,
        blocks: &[Block],
        out: &mut Vec<Part>,
    ) -> Result<()> {
        let captioned = !caption.1.is_empty();
        let number = (captioned && self.opts.has(ext::NATIVE_NUMBERING)).then(|| {
            self.figures += 1;
            self.figures
        });
        let content = match blocks {
            [Block::Plain(v) | Block::Para(v)] if matches!(v[..], [Inline::Image(..)]) => {
                let style = if captioned { "Captioned Figure" } else { "Figure" };
                let props = self.para_props(&self.styles.id(Kind::Paragraph, style), false);
                let mut runs = String::new();
                self.inlines(v, &mut runs)?;
                Part::Paragraph(format!("<w:p>{props}{runs}</w:p>"))
            }
            _ => Part::Table(self.figure_table(blocks)?),
        };
        let mut lines = Vec::new();
        if captioned {
            // Unlike tables, figures get no label if the caption starts with something else than text.
            let label = number.filter(|_| starts_with_text(&caption.1)).map(|n| {
                let id = if attr.0.is_empty() { format!("ref_fig{n}") } else { format!("ref_{}", attr.0) };
                self.caption_label(Term::Figure, n, &id)
            });
            let mut text = caption.1.clone();
            if let Some(Block::Plain(v)) = text.first_mut() {
                text[0] = Block::Para(std::mem::take(v));
            }
            lines = self.caption("Image Caption", &text, label)?;
        }
        if self.opts.figure_caption_position == CaptionPosition::Above {
            out.append(&mut lines);
        }
        out.push(content);
        out.append(&mut lines);
        self.first_para = true;
        Ok(())
    }

    /// Several blocks side by side.
    fn figure_table(&mut self, blocks: &[Block]) -> Result<String> {
        let style = self.styles.id(Kind::Table, "Figure Table");
        let mut s = format!(
            "<w:tbl><w:tblPr><w:tblStyle w:val=\"{}\" /><w:tblW w:type=\"auto\" w:w=\"0\" /><w:jc w:val=\"center\" /><w:tblLook w:firstRow=\"0\" w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" /></w:tblPr>",
            escape(&style)
        );
        self.marker_pending = false;
        if blocks.is_empty() {
            self.in_table = false;
            return Ok(s + "<w:tblGrid /></w:tbl>");
        }
        let n = blocks.len();
        s += "<w:tblGrid>";
        for _ in blocks {
            let _ = write!(s, "<w:gridCol w:w=\"{}\" />", TABLE_WIDTH as usize / n);
        }
        s += "</w:tblGrid><w:tr>";
        let mut blocks = blocks.to_vec();
        scale_images(&mut blocks, n);
        self.in_table = true;
        blocks.iter().try_for_each(|b| self.cell("", Some("center"), std::slice::from_ref(b), &mut s))?;
        self.in_table = false;
        Ok(s + "</w:tr></w:tbl>")
    }
}
