//! The document model as a Word file (WordprocessingML, through `docx-rs`).
//! Headings use Word's heading styles, so the navigation pane works. Fonts are
//! referred to by name: Word substitutes them where Inter or JetBrains Mono is
//! not installed.

use docx_rs::*;

use super::model as m;
use super::table;
use crate::{Error, Result};

const BODY_FONT: &str = "Inter";
const MONO_FONT: &str = "JetBrains Mono";
const TEXT: &str = "37352F";
const MUTED: &str = "787774";
const LINK: &str = "2383E2";
const CODE_BG: &str = "F1F1EF";
const HEAD_BG: &str = "F7F6F3";
const BORDER: &str = "E9E9E7";

/// Sizes are in half-points, as Word writes them.
const BODY_SIZE: usize = 21;
const CODE_SIZE: usize = 18;
const CAPTION_SIZE: usize = 17;

/// A4 in twips, with 2.54 cm margins.
const PAGE_W: u32 = 11906;
const PAGE_H: u32 = 16838;
const MARGIN: i32 = 1440;
const CONTENT_W: usize = (PAGE_W as i32 - 2 * MARGIN) as usize;
/// Word's measure for one pixel at 96 dpi, in EMU; a twip is 635 EMU.
const EMU_PER_PX: u32 = 9525;
const EMU_PER_TWIP: u32 = 635;
const MAX_IMAGE_H_EMU: u32 = 7_772_400;

const BULLETS: [&str; 3] = ["•", "◦", "▪"];
/// Numbering ids. docx-rs writes its own definitions from 1; ours start well above them.
const BULLET_ABSTRACT: usize = 90;
const ORDERED_ABSTRACT: usize = 91;
const BULLET_INSTANCE: usize = 100;
const FIRST_ORDERED_INSTANCE: usize = 101;
/// Space after a paragraph, and after a paragraph inside a list item, in twentieths of a point.
const PARAGRAPH_AFTER: u32 = 160;
const ITEM_AFTER: u32 = 60;
/// Heading sizes by level, in half-points.
const HEADING_SIZES: [usize; 4] = [40, 32, 26, 22];
/// Left indent of one list or quote level, in twips.
const LEVEL: i32 = 720;

#[derive(Clone, Copy)]
struct Base {
    size: usize,
    bold: bool,
    italic: bool,
    color: &'static str,
}

const BODY: Base = Base {
    size: BODY_SIZE,
    bold: false,
    italic: false,
    color: TEXT,
};

fn fonts(name: &str) -> RunFonts {
    RunFonts::new()
        .ascii(name)
        .hi_ansi(name)
        .cs(name)
        .east_asia(name)
}

/// Everything the body is made of, in order; the numbering definitions go in beside it.
#[derive(Default)]
struct Parts {
    children: Vec<Child>,
    numberings: Vec<AbstractNumbering>,
    instances: Vec<Numbering>,
}

/// Boxed, so that the list of children stays small.
enum Child {
    Paragraph(Box<Paragraph>),
    /// A table, and whether its first row repeats as a header on each page.
    Table(Box<Table>, bool),
}

impl Child {
    fn paragraph(paragraph: Paragraph) -> Child {
        Child::Paragraph(Box::new(paragraph))
    }

    fn table(table: Table, header: bool) -> Child {
        Child::Table(Box::new(table), header)
    }
}

pub fn render(doc: &m::Document) -> Result<Vec<u8>> {
    let mut parts = Parts::default();
    parts.numberings.push(bullet_definition());
    parts.numberings.push(ordered_definition());
    parts
        .instances
        .push(Numbering::new(BULLET_INSTANCE, BULLET_ABSTRACT));
    let mut lists = Lists {
        next_instance: FIRST_ORDERED_INSTANCE,
    };
    for block in &doc.blocks {
        block_to(&mut parts, &mut lists, block, 0, 0);
    }

    let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let mut docx = Docx::new()
        .created_at(&now)
        .updated_at(&now)
        .default_fonts(fonts(BODY_FONT))
        .default_size(BODY_SIZE)
        .page_size(PAGE_W, PAGE_H)
        .page_margin(
            PageMargin::new()
                .top(MARGIN)
                .bottom(MARGIN)
                .left(MARGIN)
                .right(MARGIN)
                .header(720)
                .footer(720),
        )
        .footer(
            Footer::new().add_paragraph(
                Paragraph::new()
                    .align(AlignmentType::Center)
                    .add_run(Run::new().size(16).color(MUTED).fonts(fonts(BODY_FONT)))
                    .add_page_num(PageNum::new()),
            ),
        );
    for (level, (before, after)) in [(360, 120), (280, 100), (220, 80), (200, 60)]
        .into_iter()
        .enumerate()
    {
        docx = docx.add_style(
            Style::new(format!("Heading{}", level + 1), StyleType::Paragraph)
                .name(format!("heading {}", level + 1))
                .based_on("Normal")
                .outline_lvl(level)
                .size(HEADING_SIZES[level])
                .bold()
                .color(TEXT)
                .fonts(fonts(BODY_FONT))
                .line_spacing(LineSpacing::new().before(before).after(after)),
        );
    }
    for numbering in parts.numberings {
        docx = docx.add_abstract_numbering(numbering);
    }
    for instance in parts.instances {
        docx = docx.add_numbering(instance);
    }
    // Tables are counted in the order they are written, so that their header rows can be marked.
    let mut tables = 0;
    let mut header_tables = Vec::new();
    for child in parts.children {
        docx = match child {
            Child::Paragraph(paragraph) => docx.add_paragraph(*paragraph),
            Child::Table(table, header) => {
                if header {
                    header_tables.push(tables);
                }
                tables += 1;
                docx.add_table(*table)
            }
        };
    }

    let mut built = docx.build();
    built.document = repeat_header_rows(built.document, &header_tables)?;
    let mut cursor = std::io::Cursor::new(Vec::new());
    built
        .pack(&mut cursor)
        .map_err(|e| Error::internal(format!("the Word document could not be written: {e}")))?;
    with_title(cursor.into_inner(), &doc.title)
}

/// Sets the document's title property, which docx-rs has no setter for.
fn with_title(docx: Vec<u8>, title: &str) -> Result<Vec<u8>> {
    use std::io::{Read, Write};

    let failed = |e: &dyn std::fmt::Display| {
        Error::internal(format!("the Word document could not be written: {e}"))
    };
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&docx)).map_err(|e| failed(&e))?;
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|e| failed(&e))?;
        let name = file.name().to_string();
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(file.unix_mode().unwrap_or(0o644));
        let mut data = Vec::with_capacity(file.size() as usize);
        file.read_to_end(&mut data).map_err(|e| failed(&e))?;
        if name == "docProps/core.xml" {
            let xml = String::from_utf8_lossy(&data);
            let titled = xml.replacen(
                "</cp:coreProperties>",
                &format!(
                    "<dc:title>{}</dc:title></cp:coreProperties>",
                    xml_text(title)
                ),
                1,
            );
            data = titled.into_bytes();
        }
        out.start_file(name, options).map_err(|e| failed(&e))?;
        out.write_all(&data).map_err(|e| failed(&e))?;
    }
    let cursor = out.finish().map_err(|e| failed(&e))?;
    Ok(cursor.into_inner())
}

fn xml_text(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            other => other.to_string(),
        })
        .collect()
}

struct Lists {
    /// Numbering instances: one per ordered list, so that each starts at its own number.
    next_instance: usize,
}

fn bullet_definition() -> AbstractNumbering {
    (0..6).fold(
        AbstractNumbering::new(BULLET_ABSTRACT),
        |abstract_num, level| {
            abstract_num.add_level(
                Level::new(
                    level,
                    Start::new(1),
                    NumberFormat::new("bullet"),
                    LevelText::new(BULLETS[level % BULLETS.len()]),
                    LevelJc::new("left"),
                )
                .indent(
                    Some(LEVEL * (level as i32 + 1)),
                    Some(SpecialIndentType::Hanging(360)),
                    None,
                    None,
                ),
            )
        },
    )
}

fn ordered_definition() -> AbstractNumbering {
    const FORMATS: [&str; 3] = ["decimal", "lowerLetter", "lowerRoman"];
    (0..6).fold(
        AbstractNumbering::new(ORDERED_ABSTRACT),
        |abstract_num, level| {
            abstract_num.add_level(
                Level::new(
                    level,
                    Start::new(1),
                    NumberFormat::new(FORMATS[level % FORMATS.len()]),
                    LevelText::new(format!("%{}.", level + 1)),
                    LevelJc::new("left"),
                )
                .indent(
                    Some(LEVEL * (level as i32 + 1)),
                    Some(SpecialIndentType::Hanging(360)),
                    None,
                    None,
                ),
            )
        },
    )
}

/// `indent` is the left edge of the block in twips; `list` the nesting of lists around it.
fn block_to(parts: &mut Parts, lists: &mut Lists, block: &m::Block, indent: i32, list: usize) {
    match block {
        m::Block::Heading { level, content } => {
            let level = (*level).clamp(1, 4);
            let paragraph = inline_paragraph(
                Paragraph::new()
                    .style(&format!("Heading{level}"))
                    .keep_next(true),
                content,
                Base {
                    size: HEADING_SIZES[usize::from(level) - 1],
                    bold: true,
                    ..BODY
                },
            );
            parts
                .children
                .push(Child::paragraph(indented(paragraph, indent)));
        }
        m::Block::Paragraph(content) => {
            let paragraph =
                inline_paragraph(spaced(Paragraph::new(), PARAGRAPH_AFTER), content, BODY);
            parts
                .children
                .push(Child::paragraph(indented(paragraph, indent)));
        }
        m::Block::List {
            ordered,
            start,
            items,
        } => {
            let instance = if *ordered {
                let id = lists.next_instance;
                lists.next_instance += 1;
                parts.instances.push(
                    Numbering::new(id, ORDERED_ABSTRACT)
                        .add_override(LevelOverride::new(0).start(*start as usize)),
                );
                id
            } else {
                BULLET_INSTANCE
            };
            for item in items {
                item_to(parts, lists, item, instance, indent, list);
            }
        }
        m::Block::Quote(inner) => {
            for block in inner {
                block_to(parts, lists, block, indent + LEVEL / 2, list);
            }
        }
        m::Block::Code { text, caption } => {
            let mut paragraph =
                Paragraph::new().line_spacing(LineSpacing::new().before(0).after(0));
            let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
            for (index, line) in lines.iter().enumerate() {
                let mut run = Run::new()
                    .fonts(fonts(MONO_FONT))
                    .size(CODE_SIZE)
                    .color(TEXT)
                    .add_text(line.replace('\t', "    "));
                if index + 1 < lines.len() {
                    run = run.add_break(BreakType::TextWrapping);
                }
                paragraph = paragraph.add_run(run);
            }
            let cell = TableCell::new()
                .shading(Shading::new().shd_type(ShdType::Clear).fill(CODE_BG))
                .add_paragraph(paragraph)
                .width(width_of(indent), WidthType::Dxa);
            let table = docx_rs::Table::new(vec![TableRow::new(vec![cell])])
                .set_grid(vec![width_of(indent)])
                .width(width_of(indent), WidthType::Dxa)
                .indent(indent)
                .set_borders(TableBorders::with_empty());
            parts.children.push(Child::table(table, false));
            if let Some(caption) = caption {
                let paragraph = Paragraph::new().add_run(
                    Run::new()
                        .size(CAPTION_SIZE)
                        .italic()
                        .color(MUTED)
                        .fonts(fonts(BODY_FONT))
                        .add_text(caption.as_str()),
                );
                parts
                    .children
                    .push(Child::paragraph(indented(paragraph, indent)));
            }
        }
        m::Block::Table(table) => {
            parts.children.push(Child::table(
                table_to(table, indent),
                !table.header.is_empty(),
            ));
            // Word needs a paragraph between two tables; its height is the gap below the table.
            parts.children.push(Child::paragraph(spacer()));
        }
        m::Block::Rule => {
            // A table row with only a bottom border: Word has no paragraph border in this writer.
            let cell = TableCell::new()
                .add_paragraph(Paragraph::new().line_spacing(LineSpacing::new().before(0).after(0)))
                .width(width_of(indent), WidthType::Dxa);
            let borders = TableBorders::with_empty().set(
                TableBorder::new(TableBorderPosition::Bottom)
                    .size(6)
                    .color(BORDER),
            );
            let table = docx_rs::Table::new(vec![TableRow::new(vec![cell])])
                .set_grid(vec![width_of(indent)])
                .width(width_of(indent), WidthType::Dxa)
                .indent(indent)
                .set_borders(borders);
            parts.children.push(Child::table(table, false));
        }
        m::Block::Image(image) => image_to(parts, image, indent),
        m::Block::Properties(pairs) => {
            parts
                .children
                .push(Child::table(properties_to(pairs, indent), false));
            parts.children.push(Child::paragraph(spacer()));
        }
    }
}

/// One item: the first block carries the marker, the rest are indented under it.
fn item_to(
    parts: &mut Parts,
    lists: &mut Lists,
    item: &m::Item,
    instance: usize,
    indent: i32,
    list: usize,
) {
    let level = list.min(5);
    let content_indent = indent + LEVEL * (level as i32 + 1);
    for (index, block) in item.blocks.iter().enumerate() {
        match (index, block, item.checked) {
            (0, m::Block::Paragraph(content), Some(checked)) => {
                let mark = if checked { "☑ " } else { "☐ " };
                let mut paragraph = spaced(Paragraph::new(), ITEM_AFTER).add_run(
                    Run::new()
                        .fonts(fonts(BODY_FONT))
                        .size(BODY_SIZE)
                        .color(if checked { MUTED } else { TEXT })
                        .add_text(mark),
                );
                paragraph = inline_paragraph(
                    paragraph,
                    content,
                    Base {
                        color: if checked { MUTED } else { TEXT },
                        ..BODY
                    },
                );
                parts.children.push(Child::paragraph(indented(
                    paragraph,
                    content_indent - LEVEL,
                )));
            }
            (0, m::Block::Paragraph(content), None) => {
                let paragraph = inline_paragraph(
                    spaced(
                        Paragraph::new()
                            .numbering(NumberingId::new(instance), IndentLevel::new(level)),
                        ITEM_AFTER,
                    ),
                    content,
                    BODY,
                );
                parts.children.push(Child::paragraph(paragraph));
            }
            _ => block_to(parts, lists, block, content_indent, list + 1),
        }
    }
    if item.blocks.is_empty() {
        let paragraph = spaced(
            Paragraph::new().numbering(NumberingId::new(instance), IndentLevel::new(level)),
            ITEM_AFTER,
        );
        parts.children.push(Child::paragraph(paragraph));
    }
}

/// Paragraph spacing after, in twentieths of a point.
fn spaced(paragraph: Paragraph, after: u32) -> Paragraph {
    paragraph.line_spacing(LineSpacing::new().after(after))
}

fn indented(paragraph: Paragraph, indent: i32) -> Paragraph {
    if indent == 0 {
        paragraph
    } else {
        paragraph.indent(Some(indent), None, None, None)
    }
}

/// Text in a paragraph: runs, and hyperlinks where a span has a link target.
fn inline_paragraph(mut paragraph: Paragraph, content: &m::Inlines, base: Base) -> Paragraph {
    for span in content {
        for (index, part) in span.text.split('\n').enumerate() {
            if index > 0 {
                paragraph = paragraph.add_run(Run::new().add_break(BreakType::TextWrapping));
            }
            if part.is_empty() {
                continue;
            }
            let run = run_of(part, &span.style, base);
            paragraph = match &span.style.link {
                Some(url) => paragraph
                    .add_hyperlink(Hyperlink::new(url, HyperlinkType::External).add_run(run)),
                None => paragraph.add_run(run),
            };
        }
    }
    paragraph
}

fn run_of(text: &str, style: &m::Style, base: Base) -> Run {
    let mut run = Run::new()
        .add_text(text)
        .size(if style.code {
            CODE_SIZE
        } else {
            base.size.max(1)
        })
        .color(if style.link.is_some() {
            LINK
        } else {
            base.color
        })
        .fonts(fonts(if style.code { MONO_FONT } else { BODY_FONT }));
    if style.bold || base.bold {
        run = run.bold();
    }
    if style.italic || base.italic {
        run = run.italic();
    }
    if style.strike {
        run = run.strike();
    }
    if style.link.is_some() {
        run = run.underline("single");
    }
    if style.code {
        run = run.shading(Shading::new().shd_type(ShdType::Clear).fill(CODE_BG));
    }
    run
}

fn width_of(indent: i32) -> usize {
    (CONTENT_W as i32 - indent).max(1) as usize
}

/// Space above and below the text in a table cell, in twentieths of a point: 4 pt, as in the PDF.
const CELL_SPACE: u32 = 80;
/// Space at each side of the text in a table cell, in twips: 6 pt, as in the PDF.
const CELL_SIDE: usize = 120;

fn table_to(table: &m::Table, indent: i32) -> Table {
    let columns = table
        .header
        .len()
        .max(table.rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);
    let total = width_of(indent);
    let widths = grid_widths(&table.header, &table.rows, columns, total);
    let mut rows = Vec::new();
    if !table.header.is_empty() {
        rows.push(row_of(&table.header, &table.align, &widths, true));
    }
    for row in &table.rows {
        rows.push(row_of(row, &table.align, &widths, false));
    }
    Table::new(rows)
        .set_grid(widths)
        .width(total, WidthType::Dxa)
        .layout(TableLayoutType::Fixed)
        .margins(TableCellMargins::new().margin(0, CELL_SIDE, 0, CELL_SIDE))
        .indent(indent)
        .set_borders(grid_borders())
}

fn row_of(cells: &[m::Inlines], align: &[m::Align], widths: &[usize], header: bool) -> TableRow {
    let mut out = Vec::with_capacity(widths.len());
    for (index, width) in widths.iter().enumerate() {
        let content = cells.get(index).cloned().unwrap_or_default();
        let alignment = match align.get(index).copied().unwrap_or(m::Align::None) {
            m::Align::Right => AlignmentType::Right,
            m::Align::Center => AlignmentType::Center,
            m::Align::Left | m::Align::None => AlignmentType::Left,
        };
        let base = Base {
            bold: header,
            size: BODY_SIZE,
            ..BODY
        };
        let mut cell = TableCell::new()
            .add_paragraph(cell_paragraph(&content, alignment, base))
            .width(*width, WidthType::Dxa)
            .vertical_align(VAlignType::Top);
        if header {
            cell = cell.shading(Shading::new().shd_type(ShdType::Clear).fill(HEAD_BG));
        }
        out.push(cell);
    }
    // A row is never split across pages, so a long cell moves whole to the next page.
    TableRow::new(out).cant_split()
}

/// A paragraph in a table cell. Its spacing above and below matches the cell padding of the PDF.
fn cell_paragraph(content: &m::Inlines, alignment: AlignmentType, base: Base) -> Paragraph {
    inline_paragraph(
        Paragraph::new()
            .align(alignment)
            .line_spacing(LineSpacing::new().before(CELL_SPACE).after(CELL_SPACE)),
        content,
        base,
    )
}

/// The paragraph that follows a table. Word needs one between two tables, and its height is the
/// gap below the table, the same as the gap after a paragraph.
fn spacer() -> Paragraph {
    Paragraph::new().line_spacing(
        LineSpacing::new()
            .before(0)
            .after(0)
            .line(PARAGRAPH_AFTER as i32)
            .line_rule(LineSpacingType::Exact),
    )
}

fn grid_borders() -> TableBorders {
    [
        TableBorderPosition::Top,
        TableBorderPosition::Bottom,
        TableBorderPosition::Left,
        TableBorderPosition::Right,
        TableBorderPosition::InsideH,
        TableBorderPosition::InsideV,
    ]
    .into_iter()
    .fold(TableBorders::with_empty(), |borders, position| {
        borders.set(TableBorder::new(position).size(4).color(BORDER))
    })
}

/// Column widths in twips, from the text in each column (see `table::column_widths`).
fn grid_widths(
    header: &[m::Inlines],
    rows: &[Vec<m::Inlines>],
    columns: usize,
    total: usize,
) -> Vec<usize> {
    let cells = std::iter::once(header).chain(rows.iter().map(Vec::as_slice));
    // Ten twips per half-point: the font size in the unit of `total`.
    let shares = table::column_widths(cells, columns, total as f32, BODY_SIZE as f32 * 10.0);
    let mut widths: Vec<usize> = shares.iter().map(|share| share.round() as usize).collect();
    // Rounding leaves a few twips over or under; the last column takes them.
    if let Some((last, others)) = widths.split_last_mut() {
        *last = total.saturating_sub(others.iter().sum());
    }
    widths
}

/// Marks the first row of each table in `header_tables` (by its place among the tables in the
/// document) as a header that Word repeats on every page. docx-rs has no setter for it, so the
/// marker goes into the XML: every row has `cantSplit`, so the row's properties end with
/// `</w:trPr>`, and the marker goes just before that.
fn repeat_header_rows(document: Vec<u8>, header_tables: &[usize]) -> Result<Vec<u8>> {
    let failed =
        || Error::internal("the Word document could not be written: a table has no header row");
    let xml = String::from_utf8(document).map_err(|_| failed())?;
    let starts: Vec<usize> = xml.match_indices("<w:tbl>").map(|(at, _)| at).collect();
    let mut out = String::with_capacity(xml.len() + header_tables.len() * 24);
    let mut copied = 0;
    for &table in header_tables {
        let start = *starts.get(table).ok_or_else(failed)?;
        let row = start + xml[start..].find("<w:tr>").ok_or_else(failed)?;
        let end = row + xml[row..].find("</w:trPr>").ok_or_else(failed)?;
        out.push_str(&xml[copied..end]);
        out.push_str("<w:tblHeader />");
        copied = end;
    }
    out.push_str(&xml[copied..]);
    Ok(out.into_bytes())
}

fn properties_to(pairs: &[(String, String)], indent: i32) -> Table {
    let total = width_of(indent);
    let rows: Vec<Vec<m::Inlines>> = pairs
        .iter()
        .map(|(key, value)| {
            vec![
                vec![m::Span::plain(key.as_str())],
                vec![m::Span::plain(value.as_str())],
            ]
        })
        .collect();
    let widths = grid_widths(&[], &rows, 2, total);
    let rows = rows
        .iter()
        .map(|cells| {
            let key_cell = TableCell::new()
                .shading(Shading::new().shd_type(ShdType::Clear).fill(HEAD_BG))
                .add_paragraph(cell_paragraph(
                    &cells[0],
                    AlignmentType::Left,
                    Base {
                        bold: true,
                        size: BODY_SIZE,
                        ..BODY
                    },
                ))
                .width(widths[0], WidthType::Dxa);
            let value_cell = TableCell::new()
                .add_paragraph(cell_paragraph(&cells[1], AlignmentType::Left, BODY))
                .width(widths[1], WidthType::Dxa);
            TableRow::new(vec![key_cell, value_cell]).cant_split()
        })
        .collect::<Vec<_>>();
    Table::new(rows)
        .set_grid(widths.clone())
        .width(total, WidthType::Dxa)
        .layout(TableLayoutType::Fixed)
        .margins(TableCellMargins::new().margin(0, CELL_SIDE, 0, CELL_SIDE))
        .indent(indent)
        .set_borders(grid_borders())
}

fn image_to(parts: &mut Parts, image: &m::Image, indent: i32) {
    let Some(picture) = &image.picture else {
        let caption = format!("[Image: {}]", image.alt);
        let paragraph = Paragraph::new().add_run(
            Run::new()
                .italic()
                .color(MUTED)
                .size(BODY_SIZE)
                .fonts(fonts(BODY_FONT))
                .add_text(caption),
        );
        parts
            .children
            .push(Child::paragraph(indented(paragraph, indent)));
        return;
    };
    // A diagram takes half a page at most, as in the PDF.
    let max_height = if image.centered {
        MAX_IMAGE_H_EMU / 2
    } else {
        MAX_IMAGE_H_EMU
    };
    let (width, height) = picture_size(picture, width_of(indent) as u32, max_height);
    let pic = Pic::new_with_dimensions(picture.bytes.clone(), picture.width, picture.height)
        .size(width, height);
    let mut paragraph = Paragraph::new().add_run(Run::new().add_image(pic));
    if image.centered {
        paragraph = paragraph.align(AlignmentType::Center);
    }
    parts
        .children
        .push(Child::paragraph(indented(paragraph, indent)));
}

/// The size of a picture in EMU: its own size at 96 dpi, shrunk to the text width and to `max_height_emu`.
fn picture_size(picture: &m::Picture, max_width_twips: u32, max_height_emu: u32) -> (u32, u32) {
    let max_w = f64::from(max_width_twips * EMU_PER_TWIP);
    let (px_w, px_h) = picture.size_px();
    let natural_w = f64::from(px_w) * f64::from(EMU_PER_PX);
    let natural_h = f64::from(px_h) * f64::from(EMU_PER_PX);
    let mut scale = 1.0f64;
    if natural_w > max_w {
        scale = max_w / natural_w;
    }
    if natural_h * scale > f64::from(max_height_emu) {
        scale = f64::from(max_height_emu) / natural_h;
    }
    (
        (natural_w * scale).round() as u32,
        (natural_h * scale).round() as u32,
    )
}
