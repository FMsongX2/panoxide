//! Tables.

use super::escape::label;
use super::query::{any_block, Node};
use super::*;
use panoxide_core::ast::{self, *};
use panoxide_core::util::fixed_decimals;
use panoxide_core::CaptionPosition;
use panoxide_layout::{braces, cr, hsep, literal, vcat};
use panoxide_writer::{place_rows, PlacedCell};

type Rows<'a> = Vec<Vec<PlacedCell<'a>>>;

/// Alignment and width of columns.
struct Columns {
    alignments: Vec<Alignment>,
    /// Relative widths; 0 when unspecified.
    widths: Vec<f64>,
    /// Some cell needs a paragraph column although there are no widths.
    equal_widths: bool,
}

impl Columns {
    fn len(&self) -> usize {
        self.alignments.len()
    }

    fn has_widths(&self) -> bool {
        self.equal_widths || self.widths.iter().any(|w| *w > 0.0)
    }

    fn printed_width(&self, column: usize, spanned: bool) -> f64 {
        if self.equal_widths || spanned && self.widths[column] == 0.0 {
            1.0 / self.len() as f64
        } else {
            self.widths[column]
        }
    }

    /// Column type with a given alignment covering `columns` columns.
    fn column_type(&self, alignment: Alignment, first: usize, columns: usize) -> String {
        if !self.has_widths() {
            return letter(alignment).to_string();
        }
        let width: f64 = (first..first + columns).map(|c| self.printed_width(c, columns > 1)).sum();
        let gaps = if columns > 1 { format!(" + {}\\tabcolsep", 2 * (columns - 1)) } else { String::new() };
        format!(
            ">{{{}\\arraybackslash}}p{{(\\linewidth - {}\\tabcolsep) * \\real{{{}}}{gaps}}}",
            alignment_command(alignment),
            2 * self.len().saturating_sub(1),
            fixed_decimals(width, 4),
        )
    }

    fn spec(&self) -> String {
        let types: Vec<String> = (0..self.len()).map(|i| self.column_type(self.alignments[i], i, 1)).collect();
        if self.has_widths() {
            format!("@{{}}\n  {}@{{}}", types.join("\n  "))
        } else if types.is_empty() {
            "@{}l@{}".into()
        } else {
            format!("@{{}}{}@{{}}", types.concat())
        }
    }
}

fn letter(a: Alignment) -> &'static str {
    match a {
        Alignment::AlignLeft | Alignment::AlignDefault => "l",
        Alignment::AlignRight => "r",
        Alignment::AlignCenter => "c",
    }
}

fn alignment_command(a: Alignment) -> &'static str {
    match a {
        Alignment::AlignLeft | Alignment::AlignDefault => "\\raggedright",
        Alignment::AlignRight => "\\raggedleft",
        Alignment::AlignCenter => "\\centering",
    }
}

impl Writer<'_> {
    pub(super) fn table(&mut self, t: &Table) -> Doc {
        let Attr(id, classes, kvs) = t.attr;
        let has = |c: &str| classes.iter().any(|x| x == c);
        self.features.table = true;
        let float = has("float");
        let n = t.colspecs.len();
        // Rows without cells do not make a head or foot if there are no columns.
        let (head, foot): (&[Row], &[Row]) = if n == 0 { (&[], &[]) } else { (&t.head.1, &t.foot.1) };
        let head = place_rows(head, n, 0);
        let bodies: Vec<[Rows; 2]> = t
            .bodies
            .iter()
            .map(|TableBody(_, head_columns, head, rows)| {
                [place_rows(head, n, 0), place_rows(rows, n, (*head_columns).max(0) as usize)]
            })
            .collect();
        let foot = place_rows(foot, n, 0);
        let stacked = self.cell == CellMode::Simple;
        let columns = columns(t.colspecs, stacked, [&head, &foot].into_iter().chain(bodies.iter().flatten()));
        let external = std::mem::replace(&mut self.external_notes, true);
        let cell = self.cell;

        let (text, short) = self.caption(t.caption);
        let has_caption = !text.is_empty() || !id.is_empty() && (!has("unnumbered") || !short.is_empty());
        let caption = has_caption.then(|| {
            let anchor = if id.is_empty() { Doc::Empty } else { literal(&format!("\\label{{{}}}", label(id))) };
            literal("\\caption") + short + braces(text) + anchor
        });
        let printed_head = self.rows(&head, &columns, true);
        // Printed on every page after the first, where footnotes would be repeated.
        let repeated_head = if caption.is_some() && !float && self.opts.table_caption_position == CaptionPosition::Above
        {
            with!(self.skip_notes = true, self.rows(&head, &columns, true))
        } else {
            Doc::Empty
        };
        let body = vcat(bodies.iter().flatten().map(|rows| self.rows(rows, &columns, false)).collect::<Vec<_>>());
        let foot = self.rows(&foot, &columns, false);
        self.cell = cell;
        self.external_notes = external;

        let rule = |name: &str| literal(&format!("\\{name}rule\\noalign{{}}"));
        let with_rule = |d: Doc| if d.is_empty() { d } else { vcat([d, rule("mid")]) };
        let foot = if foot.is_empty() { foot } else { vcat([rule("mid"), foot]) };
        let head = with_rule(printed_head);
        let repeated_head = with_rule(repeated_head);
        let spec = columns.spec();
        let below = self.opts.table_caption_position == CaptionPosition::Below;
        let numbered = has_caption && !has("unnumbered");

        let table = if float {
            let placement = kvs.iter().find(|(k, _)| k == "latex-placement").map_or("", |(_, v)| v);
            let caption = caption.map_or(Doc::Empty, |c| c + literal("\\tabularnewline"));
            let (above, below) = if below { (Doc::Empty, caption) } else { (caption, Doc::Empty) };
            vcat([
                literal(&format!("\\begin{{table}}[{placement}]")),
                literal("\\centering"),
                above,
                literal(&format!("\\begin{{tabular}}{{{spec}}}")),
                rule("top"),
                head,
                body,
                foot,
                rule("bottom"),
                literal("\\end{tabular}"),
                below,
                literal("\\end{table}"),
            ])
        } else {
            let mut lines = vec![literal(&format!("\\begin{{longtable}}[]{{{spec}}}"))];
            let mut caption_below = Doc::Empty;
            match caption {
                Some(c) if below => caption_below = literal("\\tabularnewline") + cr() + c,
                Some(c) => {
                    lines.push(c + literal("\\tabularnewline"));
                    lines.push(rule("top"));
                    lines.push(head.clone());
                    lines.push(literal("\\endfirsthead"));
                }
                None => {}
            }
            if repeated_head.is_empty() {
                if lines.len() == 1 {
                    lines.push(rule("top"));
                    lines.push(head);
                }
            } else {
                lines.push(rule("top"));
                lines.push(repeated_head);
            }
            lines.push(literal("\\endhead"));
            let foot = vcat([foot, rule("bottom"), caption_below]);
            if self.beamer {
                // Beamer frames do not support \endlastfoot.
                lines.extend([body, foot]);
            } else {
                lines.extend([foot, literal("\\endlastfoot"), body]);
            }
            lines.push(literal("\\end{longtable}"));
            vcat(lines)
        };
        let table = if numbered {
            table
        } else {
            vcat([literal("{\\def\\LTcaptype{none} % do not increment counter"), table, literal("}")])
        };
        self.flush_notes(table)
    }

    fn rows(&mut self, rows: &Rows, columns: &Columns, head: bool) -> Doc {
        vcat(rows.iter().map(|r| self.row(r, columns, head)).collect::<Vec<_>>())
    }

    fn row(&mut self, cells: &[PlacedCell], columns: &Columns, head: bool) -> Doc {
        let mut parts = Vec::with_capacity(2 * cells.len());
        let mut next = 0;
        for cell in cells {
            // Columns covered from above are left empty.
            parts.extend((next..cell.column).map(|_| literal("&")));
            if next > 0 {
                parts.push(literal("&"));
            }
            parts.push(self.table_cell(cell, columns, head));
            next = cell.column + cell.col_span;
        }
        hsep(parts) + literal(" \\\\")
    }

    fn table_cell(&mut self, cell: &PlacedCell, columns: &Columns, head: bool) -> Doc {
        let PlacedCell { column: first, row_span: rows, col_span: n, .. } = *cell;
        let (alignment, blocks) = cell.cell.map_or((Alignment::AlignDefault, &[][..]), |c| (c.1, &c.4[..]));
        let column_alignment = columns.alignments[first];
        let alignment = if alignment == Alignment::AlignDefault { column_alignment } else { alignment };
        let width = columns.widths[first];
        let mut doc = self.cell_contents(blocks, alignment, width, head);
        if rows > 1 {
            self.features.multirow = true;
            let has_width = columns.widths[first..first + n].iter().any(|w| *w > 0.0);
            let width = if has_width { "=" } else { "*" };
            let prefix = match column_alignment {
                Alignment::AlignRight => "\\raggedright\\arraybackslash ",
                Alignment::AlignCenter => "\\centering\\arraybackslash ",
                _ => "",
            };
            doc = literal(&format!("\\multirow{{{rows}}}{{{width}}}{{{prefix}")) + doc + literal("}");
        }
        if n > 1 {
            let left = if first == 0 { "@{}" } else { "" };
            let right = if first + n == columns.len() { "@{}" } else { "" };
            let spec = columns.column_type(alignment, first, n);
            doc = literal(&format!("\\multicolumn{{{n}}}{{{left}{spec}{right}}}{{%")) + cr() + doc + literal("}");
        }
        doc
    }

    fn cell_contents(&mut self, blocks: &[Block], alignment: Alignment, width: f64, head: bool) -> Doc {
        let stacked = self.cell == CellMode::Simple;
        let has_break = !stacked && any_block(blocks, &mut |n| matches!(n, Node::Inline(Inline::LineBreak)));
        let paragraphs = blocks.iter().all(|b| matches!(b, Block::Plain(_) | Block::Para(_)));
        if width == 0.0 {
            return with!(self.cell = CellMode::Simple, self.blocks(blocks));
        }
        if !head && paragraphs && !has_break {
            let mode = if stacked { CellMode::Simple } else { CellMode::Wide };
            return with!(self.cell = mode, self.blocks(blocks));
        }
        let mode = if stacked { CellMode::Simple } else { CellMode::Minipage };
        let mut lines = with!(self.cell = mode, self.blocks(blocks));
        let position = if head { "b" } else { "t" };
        if has_break {
            lines += "\\strut";
        }
        vcat([
            literal(&format!("\\begin{{minipage}}[{position}]{{\\linewidth}}{}", alignment_command(alignment))),
            lines,
            literal("\\end{minipage}"),
        ])
    }
}

/// `stacked` tells that line breaks do not need columns with widths.
fn columns<'a>(specs: &[ColSpec], stacked: bool, sections: impl Iterator<Item = &'a Rows<'a>>) -> Columns {
    let widths: Vec<f64> = specs.iter().map(|c| if let ColWidth::ColWidth(w) = c.1 { w } else { 0.0 }).collect();
    let is_simple = |c: &ast::Cell| {
        matches!(c.4.as_slice(), [] | [Block::Plain(_) | Block::Para(_)])
            && (stacked || !any_block(&c.4, &mut |n| matches!(n, Node::Inline(Inline::LineBreak))))
    };
    let mut cells = sections.flatten().flatten().filter_map(|c| c.cell);
    let equal_widths = widths.iter().all(|w| *w == 0.0) && cells.any(|c| !is_simple(c));
    Columns { alignments: specs.iter().map(|c| c.0).collect(), widths, equal_widths }
}
