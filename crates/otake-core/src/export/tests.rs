//! Each format written from a rich sample note, and read back: the ZIP parts of
//! Word and Excel files, the text and page count of a PDF.

use std::io::{Cursor, Read};

use super::session::{markdown_bytes, note_bytes};
use super::sheet::Workbook;
use super::{xlsx, Format};
use crate::workspace::Workspace;

const NOTE_PATH: &str = "Processes/Order to delivery.md";

const NOTE: &str = "---
title: Order to delivery
tags: [process, sales]
owner: Operations
---
Intro paragraph with **bold**, *italic*, ~~old~~, `code`, and a [link](https://example.com/flow).
Ketersediaan barang dicek ulang: café, résumé, naïve, Nº 5.

## Steps

1. Customer orders by [[Order form|phone or chat]].
2. Warehouse picks the items.
   - Check stock for each item.
   - Pack with care.
3. Courier delivers; proof is kept.

- [x] Order recorded
- [ ] Invoice sent

> Quote: every order is confirmed within one working day.

| Step | Owner | Days |
|:-----|:------|-----:|
| Order | Sales | 1 |
| Pick | Warehouse | 2 |
| Deliver | Courier | 3 |
| Total | | =SUM(C2:C4) |

![Flow](pic.png)

![[pic.png]]

![Diagram](charts/none.svg)

```mermaid
flowchart LR
  A[Order] --> B[Deliver]
```

```rust
fn main() { println!(\"hello\"); }
```

---

The last paragraph closes the note.
";

fn png(width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([200, 30, 30]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("a PNG");
    bytes
}

/// A workspace with the sample note and the picture it shows, beside it.
fn workspace() -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().expect("a folder");
    let workspace = Workspace::open(dir.path()).expect("a workspace");
    workspace.write_text(NOTE_PATH, NOTE).expect("the note");
    workspace
        .write_bytes("Processes/pic.png", &png(320, 160))
        .expect("the picture");
    (dir, workspace)
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("a ZIP archive");
    let mut text = String::new();
    archive
        .by_name(name)
        .unwrap_or_else(|_| panic!("the part {name}"))
        .read_to_string(&mut text)
        .expect("text");
    text
}

fn has_part(bytes: &[u8], name: &str) -> bool {
    zip::ZipArchive::new(Cursor::new(bytes))
        .map(|mut archive| archive.by_name(name).is_ok())
        .unwrap_or(false)
}

/// Every `w:t` text of a Word document, joined.
fn word_text(xml: &roxmltree::Document) -> String {
    xml.descendants()
        .filter(|node| node.tag_name().name() == "t")
        .filter_map(|node| node.text())
        .collect::<Vec<_>>()
        .join("")
}

#[test]
fn word_document_has_the_text_structure_and_pictures() {
    let (_dir, workspace) = workspace();
    let bytes = note_bytes(&workspace, NOTE_PATH, NOTE, Format::Docx).expect("a Word file");
    assert!(bytes.starts_with(b"PK"));

    let document = part(&bytes, "word/document.xml");
    let xml = roxmltree::Document::parse(&document).expect("well-formed XML");
    let text = word_text(&xml);
    assert!(text.contains("Order to delivery"), "title: {text}");
    let properties = part(&bytes, "docProps/core.xml");
    assert!(
        properties.contains("<dc:title>Order to delivery</dc:title>"),
        "document title: {properties}"
    );
    assert!(
        text.contains("phone or chat") && !text.contains("[["),
        "wikilink label: {text}"
    );
    assert!(text.contains("Ketersediaan barang dicek ulang: café, résumé, naïve, Nº 5."));
    assert!(
        text.contains("[Image: Diagram]"),
        "missing picture keeps its alt text"
    );
    assert!(
        !text.contains("Mermaid diagram (source code)"),
        "the diagram is a picture"
    );
    assert!(text.contains("fn main() { println!(\"hello\"); }"));

    let runs = |name: &str| {
        xml.descendants()
            .filter(|node| node.tag_name().name() == "r")
            .filter(|run| run.descendants().any(|n| n.tag_name().name() == name))
            .count()
    };
    assert!(runs("b") >= 2, "bold runs");
    assert!(runs("i") >= 2, "italic runs");
    assert!(runs("strike") >= 1, "strikethrough runs");
    assert!(runs("u") >= 1, "underlined links");
    assert!(
        xml.descendants().any(|n| n.tag_name().name() == "numPr"),
        "numbered and bulleted lists"
    );
    assert!(
        xml.descendants()
            .any(|n| n.tag_name().name() == "hyperlink"),
        "a link"
    );
    assert_eq!(
        xml.descendants()
            .filter(|n| n.tag_name().name() == "drawing")
            .count(),
        3,
        "the two pictures and the Mermaid diagram"
    );
    let tables = xml
        .descendants()
        .filter(|n| n.tag_name().name() == "tbl")
        .count();
    assert!(
        tables >= 3,
        "properties, note table and code blocks: {tables}"
    );
    let cell_text = |cell: roxmltree::Node| -> String {
        cell.descendants()
            .filter(|node| node.tag_name().name() == "t")
            .filter_map(|node| node.text())
            .collect()
    };
    let cells: Vec<String> = xml
        .descendants()
        .filter(|n| n.tag_name().name() == "tc")
        .map(cell_text)
        .collect();
    assert!(
        cells.iter().any(|cell| cell == "Warehouse"),
        "table cells: {cells:?}"
    );
    assert!(
        cells.iter().any(|cell| cell == "=SUM(C2:C4)"),
        "the formula text of a Word table"
    );
    assert!(
        document.contains("w:val=\"Heading1\""),
        "headings use the heading style"
    );

    let size = document
        .find("<w:pgSz")
        .map(|at| &document[at..at + 80])
        .unwrap_or_default();
    assert!(
        size.contains("w:w=\"11906\"") && size.contains("w:h=\"16838\""),
        "A4: {size}"
    );

    let footers: Vec<String> = zip::ZipArchive::new(Cursor::new(&bytes))
        .expect("archive")
        .file_names()
        .filter(|name| name.starts_with("word/footer"))
        .map(str::to_string)
        .collect();
    assert!(!footers.is_empty(), "a footer part");
    let footer = part(&bytes, &footers[0]);
    assert!(footer.contains("PAGE"), "a page number field");
}

#[test]
fn pdf_has_the_text_pages_and_the_fonts() {
    let (_dir, workspace) = workspace();
    let bytes = note_bytes(&workspace, NOTE_PATH, NOTE, Format::Pdf).expect("a PDF");
    assert!(bytes.starts_with(b"%PDF"));

    let document = lopdf::Document::load_mem(&bytes).expect("a readable PDF");
    assert!(
        document.get_pages().len() >= 2,
        "the rich sample runs past one page"
    );
    let text = pdf_extract::extract_text_from_mem(&bytes).expect("extractable text");
    assert!(
        text.contains("The last paragraph closes the note."),
        "the whole note is drawn"
    );
    assert!(text.contains("Order to delivery"), "title in the text");
    assert!(text.contains("Ketersediaan"), "Indonesian text: {text}");
    assert!(
        text.contains("café") && text.contains("résumé") && text.contains("Nº"),
        "accents: {text}"
    );
    assert!(text.contains("Courier"), "table cells");
    let raw = String::from_utf8_lossy(&bytes);
    assert!(raw.contains("/BaseFont/Inter-Regular") || raw.contains("/BaseFont /Inter-Regular"));
    assert!(
        raw.contains("JetBrainsMono-Regular"),
        "the mono face for code"
    );
    assert!(raw.contains("FontFile2"), "embedded TrueType");
}

#[test]
fn pdf_paginates_long_notes_and_numbers_the_pages() {
    let (_dir, workspace) = workspace();
    let long = NOTE.repeat(5);
    workspace.write_text(NOTE_PATH, &long).expect("the note");
    let bytes = note_bytes(&workspace, NOTE_PATH, &long, Format::Pdf).expect("a PDF");
    let document = lopdf::Document::load_mem(&bytes).expect("a readable PDF");
    let pages = document.get_pages().len();
    assert!(
        pages >= 3,
        "five copies of the note need several pages, got {pages}"
    );
    let text = pdf_extract::extract_text_from_mem(&bytes).expect("text");
    assert!(text.contains(&format!("{pages}")), "page numbers are drawn");
}

#[test]
fn workbook_of_the_note_tables_has_typed_cells_and_the_formula() {
    let (_dir, workspace) = workspace();
    let bytes = note_bytes(&workspace, NOTE_PATH, NOTE, Format::Xlsx).expect("a workbook");
    assert!(has_part(&bytes, "xl/worksheets/sheet1.xml"));
    assert!(
        !has_part(&bytes, "xl/worksheets/sheet2.xml"),
        "one table, one sheet"
    );

    let workbook = part(&bytes, "xl/workbook.xml");
    assert!(
        workbook.contains("name=\"Steps\""),
        "sheet named after the heading: {workbook}"
    );
    assert!(workbook.contains("fullCalcOnLoad=\"1\""));

    let sheet_xml = part(&bytes, "xl/worksheets/sheet1.xml");
    let sheet = roxmltree::Document::parse(&sheet_xml).expect("XML");
    let cell = |reference: &str| {
        sheet
            .descendants()
            .find(|n| n.tag_name().name() == "c" && n.attribute("r") == Some(reference))
            .unwrap_or_else(|| panic!("cell {reference}"))
    };
    let formula = cell("C5")
        .descendants()
        .find(|n| n.tag_name().name() == "f")
        .and_then(|n| n.text())
        .expect("a formula");
    assert_eq!(formula, "SUM(C2:C4)");
    let number = cell("C3")
        .descendants()
        .find(|n| n.tag_name().name() == "v")
        .and_then(|n| n.text());
    assert_eq!(number, Some("2"), "a number cell holds a number");
    assert_eq!(cell("C3").attribute("t"), None, "not text");
    assert_eq!(
        cell("A1").attribute("t"),
        Some("s"),
        "header text is a shared string"
    );
    assert!(cell("A1").attribute("s").is_some(), "the header is styled");
    assert!(sheet
        .descendants()
        .any(|n| n.tag_name().name() == "pane" && n.attribute("state") == Some("frozen")));
}

#[test]
fn workbook_spec_writes_formulas_styles_and_widths() {
    let workbook = Workbook::from_sheets(&serde_json::json!([
        {
            "name": "Budget",
            "columns": [24, 14],
            "number_format": "#,##0.00",
            "rows": [
                ["Item", "Amount"],
                ["Rent", 1200.5],
                ["Coffee", 310],
                ["Total", "=SUM(B2:B3)"],
                ["Paid on", {"date": "2026-12-06"}],
                ["Check", "=IF(B4>1000,\"over\",\"ok\")"]
            ]
        },
        {"name": "Notes", "bold_header": false, "freeze_header": false, "rows": [["Text & <markup>"]]}
    ]))
    .expect("a workbook");
    let bytes = xlsx::write(&workbook).expect("bytes");
    let sheet_xml = part(&bytes, "xl/worksheets/sheet1.xml");
    let sheet = roxmltree::Document::parse(&sheet_xml).expect("XML");
    let formula = |reference: &str| {
        sheet
            .descendants()
            .find(|n| n.tag_name().name() == "c" && n.attribute("r") == Some(reference))
            .and_then(|c| c.descendants().find(|n| n.tag_name().name() == "f"))
            .and_then(|f| f.text().map(str::to_string))
    };
    assert_eq!(formula("B4").as_deref(), Some("SUM(B2:B3)"));
    assert_eq!(
        formula("B6").as_deref(),
        Some("IF(B4>1000,\"over\",\"ok\")")
    );
    assert!(sheet
        .descendants()
        .any(|n| n.tag_name().name() == "col" && n.attribute("width") == Some("24")));
    let styles = part(&bytes, "xl/styles.xml");
    // `#,##0.00` is one of Excel's built-in formats (id 4); the date format is custom.
    assert!(
        styles.contains("numFmtId=\"4\""),
        "the sheet's number format"
    );
    assert!(styles.contains("yyyy-mm-dd"), "the date format");

    let second = part(&bytes, "xl/worksheets/sheet2.xml");
    assert!(
        !second.contains("pane"),
        "no frozen header when asked not to"
    );
    let strings = part(&bytes, "xl/sharedStrings.xml");
    assert!(
        strings.contains("Text &amp; &lt;markup&gt;"),
        "text is escaped: {strings}"
    );
}

#[test]
fn markdown_documents_are_written_from_the_text_given() {
    let (_dir, workspace) = workspace();
    let bytes = markdown_bytes(
        &workspace,
        "Processes/Draft.docx",
        "# Draft\n\nA **new** paragraph with ![chart](pic.png).\n",
        Format::Docx,
    )
    .expect("a Word file");
    let document = part(&bytes, "word/document.xml");
    let xml = roxmltree::Document::parse(&document).expect("XML");
    assert!(word_text(&xml).contains("A new paragraph"));
    assert_eq!(
        xml.descendants()
            .filter(|n| n.tag_name().name() == "drawing")
            .count(),
        1
    );
    // The title is the first heading; a note that starts with it does not repeat it.
    assert_eq!(word_text(&xml).matches("Draft").count(), 1);

    let pdf = markdown_bytes(
        &workspace,
        "Processes/Draft.pdf",
        "Plain text only.",
        Format::Pdf,
    )
    .expect("a PDF");
    let text = pdf_extract::extract_text_from_mem(&pdf).expect("text");
    assert!(text.contains("Plain text only."));
    assert!(text.contains("Draft"), "the file name is the title");
}

#[test]
fn a_note_without_tables_has_no_workbook() {
    let (_dir, workspace) = workspace();
    let error =
        note_bytes(&workspace, "a.md", "# Only text\n", Format::Xlsx).expect_err("no table");
    assert!(error.to_string().contains("no table"));
    assert!(markdown_bytes(&workspace, "a.xlsx", "x", Format::Xlsx).is_err());
}

const MERMAID_NOTE: &str = r#"---
title: Approval flow
related: ["[[Returns policy]]", "[[Order form|Order]]"]
---
Steps of the approval:

```mermaid
flowchart TD
  A[Request] --> B{Within 30 days?}
  B -->|"yes"| C[Approve]
```
"#;

/// The ZIP parts of a Word file that are pictures.
fn media_parts(bytes: &[u8]) -> Vec<String> {
    zip::ZipArchive::new(Cursor::new(bytes))
        .expect("archive")
        .file_names()
        .filter(|name| name.starts_with("word/media/") && !name.ends_with('/'))
        .map(str::to_string)
        .collect()
}

#[test]
fn mermaid_diagrams_are_pictures_in_word() {
    let (_dir, workspace) = workspace();
    let bytes = note_bytes(&workspace, NOTE_PATH, MERMAID_NOTE, Format::Docx).expect("a Word file");
    let media = media_parts(&bytes);
    assert_eq!(media.len(), 1, "the diagram is one picture: {media:?}");
    let mut picture = Vec::new();
    zip::ZipArchive::new(Cursor::new(&bytes))
        .expect("archive")
        .by_name(&media[0])
        .expect("the picture part")
        .read_to_end(&mut picture)
        .expect("picture bytes");
    assert!(picture.starts_with(b"\x89PNG"), "a PNG picture");
    assert!(
        image::load_from_memory(&picture).is_ok(),
        "a decodable picture"
    );

    let document = part(&bytes, "word/document.xml");
    let xml = roxmltree::Document::parse(&document).expect("well-formed XML");
    let text = word_text(&xml);
    assert!(!text.contains("Mermaid diagram (source code)"), "{text}");
    assert!(
        !text.contains("flowchart TD"),
        "the source is not written: {text}"
    );
}

#[test]
fn mermaid_diagrams_are_image_objects_in_pdf() {
    let (_dir, workspace) = workspace();
    let bytes = note_bytes(&workspace, NOTE_PATH, MERMAID_NOTE, Format::Pdf).expect("a PDF");
    let document = lopdf::Document::load_mem(&bytes).expect("a readable PDF");
    let images = document
        .objects
        .values()
        .filter(|object| {
            object
                .as_stream()
                .ok()
                .and_then(|stream| stream.dict.get(b"Subtype").ok())
                .and_then(|name| name.as_name().ok())
                == Some(&b"Image"[..])
        })
        .count();
    assert_eq!(images, 1, "the diagram is an image object");
    let text = pdf_extract::extract_text_from_mem(&bytes).expect("extractable text");
    assert!(!text.contains("Mermaid diagram (source code)"), "{text}");
    assert!(
        !text.contains("flowchart TD"),
        "the source is not drawn: {text}"
    );
}

#[test]
fn a_mermaid_diagram_that_cannot_be_drawn_keeps_its_source() {
    let (_dir, workspace) = workspace();
    let note = "```mermaid\nnot a diagram at all\n```\n";
    let bytes = note_bytes(&workspace, NOTE_PATH, note, Format::Docx).expect("a Word file");
    assert!(media_parts(&bytes).is_empty(), "no picture for it");
    let document = part(&bytes, "word/document.xml");
    let xml = roxmltree::Document::parse(&document).expect("well-formed XML");
    let text = word_text(&xml);
    assert!(text.contains("Mermaid diagram (source code)"), "{text}");
    assert!(
        text.contains("not a diagram at all"),
        "the source is kept: {text}"
    );
}

#[test]
fn wikilinks_in_properties_show_their_labels() {
    let (_dir, workspace) = workspace();
    let source = r#"---
title: Refunds
related: ["[[Returns policy]]", "[[Order form|Order]]"]
owner: "[[Ana]]"
---
Body.
"#;
    let (pairs, _) = super::parse::split_front_matter(source);
    assert_eq!(
        pairs,
        vec![
            ("title".to_string(), "Refunds".to_string()),
            ("related".to_string(), "Returns policy, Order".to_string()),
            ("owner".to_string(), "Ana".to_string()),
        ]
    );
    let bytes = note_bytes(&workspace, NOTE_PATH, source, Format::Docx).expect("a Word file");
    let document = part(&bytes, "word/document.xml");
    let xml = roxmltree::Document::parse(&document).expect("well-formed XML");
    let text = word_text(&xml);
    assert!(text.contains("Returns policy, Order"), "{text}");
    assert!(text.contains("Ana") && !text.contains("[["), "{text}");
}

/// A table that runs over pages: the Word header row repeats, and no row is split.
#[test]
fn word_tables_repeat_their_header_row_and_keep_rows_whole() {
    let (_dir, workspace) = workspace();
    let mut note = String::from("| No | Tindakan |\n| --- | --- |\n");
    for index in 0..80 {
        note.push_str(&format!("| D-{index:02} | Tindakan nomor {index} |\n"));
    }
    let bytes = note_bytes(&workspace, NOTE_PATH, &note, Format::Docx).expect("a Word file");
    let document = part(&bytes, "word/document.xml");
    let xml = roxmltree::Document::parse(&document).expect("well-formed XML");
    let table = xml
        .descendants()
        .find(|node| node.tag_name().name() == "tbl")
        .expect("a table");
    let rows: Vec<_> = table
        .children()
        .filter(|node| node.tag_name().name() == "tr")
        .collect();
    assert_eq!(rows.len(), 81);
    let marked = |row: &roxmltree::Node| {
        row.descendants()
            .any(|node| node.tag_name().name() == "tblHeader")
    };
    assert!(marked(&rows[0]), "the header row repeats");
    assert!(!marked(&rows[1]), "body rows do not repeat");
    for row in &rows {
        assert!(
            row.descendants()
                .any(|node| node.tag_name().name() == "cantSplit"),
            "a row may split across pages"
        );
    }
}
