//! Text out of Word (`.docx`) and PowerPoint (`.pptx`) files, as Markdown.
//!
//! Both are ZIP archives of XML parts. Only the parts that hold text are read,
//! each into memory and never onto disk, and the reading is capped in size and
//! in number, so an archive built to exhaust memory is refused. Headings come
//! from paragraph styles, list items from list numbering, tables become
//! Markdown tables, and each slide is a `## Slide N` heading with its text and
//! its speaker notes.

use std::collections::HashMap;
use std::io::{Read, Seek};

use quick_xml::events::{BytesRef, BytesStart, Event};

use crate::{Error, Result};

/// How much an archive may give out.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Uncompressed bytes read from one part.
    pub part: u64,
    /// Uncompressed bytes read from all parts of one file.
    pub total: u64,
    /// Entries an archive may hold.
    pub entries: usize,
}

/// The limits of the server: 32 MiB a part, 128 MiB a file, 10 000 entries.
pub const LIMITS: Limits = Limits {
    part: 32 << 20,
    total: 128 << 20,
    entries: 10_000,
};

/// How deeply XML elements may nest.
const MAX_DEPTH: usize = 128;
/// The deepest list level shown; deeper items are shown at this one.
const MAX_LIST_DEPTH: usize = 8;

/// The text of a Word file, as Markdown.
pub fn docx<R: Read + Seek>(source: R, limits: Limits) -> Result<String> {
    let mut archive = Archive::open(source, limits)?;
    let document = archive.xml("word/document.xml")?.ok_or_else(|| {
        Error::invalid("the file is not a Word document: word/document.xml is missing")
    })?;
    let numbering = match archive.xml("word/numbering.xml")? {
        Some(root) => Numbering::read(&root),
        None => Numbering::default(),
    };
    let mut blocks = Vec::new();
    if let Some(body) = document.child("body") {
        docx_body(body, &numbering, &mut blocks);
    }
    Ok(render(&blocks))
}

/// The text of a PowerPoint file, as Markdown: its slides in presentation
/// order, each with its speaker notes.
pub fn pptx<R: Read + Seek>(source: R, limits: Limits) -> Result<String> {
    let mut archive = Archive::open(source, limits)?;
    let presentation = archive.xml("ppt/presentation.xml")?.ok_or_else(|| {
        Error::invalid("the file is not a PowerPoint presentation: ppt/presentation.xml is missing")
    })?;
    let (rels_path, base) = rels_of("ppt/presentation.xml");
    let rels = archive.relationships(&rels_path, &base)?;
    let slides: Vec<String> = presentation
        .child("sldIdLst")
        .into_iter()
        .flat_map(|list| list.elements())
        .filter(|entry| entry.name == "sldId")
        .filter_map(|entry| entry.attr("r:id"))
        .filter_map(|id| rels.get(id))
        .map(|rel| rel.target.clone())
        .collect();

    let mut blocks = Vec::new();
    for (index, part) in slides.iter().enumerate() {
        let Some(slide) = archive.xml(part)? else {
            continue;
        };
        let (rels_path, base) = rels_of(part);
        let slide_rels = archive.relationships(&rels_path, &base)?;
        let notes = match slide_rels
            .values()
            .find(|rel| rel.kind.ends_with("/notesSlide"))
        {
            Some(rel) => archive.xml(&rel.target)?,
            None => None,
        };
        slide_blocks(&slide, notes.as_ref(), index + 1, &mut blocks);
    }
    Ok(render(&blocks))
}

/// The rows of one sheet that are written out, and the bytes of cell text of one file. A
/// table is read to be found and looked at, not to be a copy of the file: every row costs
/// the knowledge engine work, and row 501 of a ledger is found by nobody.
const MAX_SHEET_ROWS: usize = 500;
const MAX_SHEET_COLUMNS: usize = 60;
const MAX_TABLE_BYTES: usize = 200_000;
/// How much of a text or CSV file is read.
pub const MAX_PLAIN_BYTES: u64 = 8 << 20;

/// The cells of an Excel file, as Markdown: each sheet a heading with its name and a
/// table. Numbers are written as they are stored, dates as dates, formulas as their
/// last results.
pub fn xlsx<R: Read + Seek>(source: R, limits: Limits) -> Result<String> {
    let mut archive = Archive::open(source, limits)?;
    let workbook = archive.xml("xl/workbook.xml")?.ok_or_else(|| {
        Error::invalid("the file is not an Excel workbook: xl/workbook.xml is missing")
    })?;
    let (rels_path, base) = rels_of("xl/workbook.xml");
    let rels = archive.relationships(&rels_path, &base)?;
    let strings: Vec<String> = match archive.xml("xl/sharedStrings.xml")? {
        Some(root) => root
            .elements()
            .filter(|item| item.name == "si")
            .map(string_item)
            .collect(),
        None => Vec::new(),
    };
    let dates = match archive.xml("xl/styles.xml")? {
        Some(root) => date_styles(&root),
        None => Vec::new(),
    };

    let mut blocks = Vec::new();
    let mut budget = MAX_TABLE_BYTES;
    let mut sheets_left = 0;
    let sheets = workbook
        .child("sheets")
        .into_iter()
        .flat_map(|sheets| sheets.elements())
        .filter(|sheet| sheet.name == "sheet");
    for sheet in sheets {
        let Some(rel) = sheet.attr("r:id").and_then(|id| rels.get(id)) else {
            continue;
        };
        // A sheet that is a chart has no cells.
        let Some(root) = archive.xml(&rel.target)? else {
            continue;
        };
        let (rows, left) = sheet_rows(&root, &strings, &dates, &mut budget);
        if rows.is_empty() {
            sheets_left += usize::from(left > 0);
            continue;
        }
        let name = sheet.attr("name").unwrap_or("Sheet");
        blocks.push(Block::Heading(2, name.to_owned()));
        blocks.push(Block::Table(rows));
        if left > 0 {
            blocks.push(Block::Paragraph(left_out(left, "row")));
        }
    }
    if sheets_left > 0 {
        blocks.push(Block::Paragraph(left_out(sheets_left, "sheet")));
    }
    Ok(render(&blocks))
}

/// The line that says how much of a table is not shown.
fn left_out(count: usize, what: &str) -> String {
    match count {
        1 => format!("1 more {what} is left out."),
        n => format!("{n} more {what}s are left out."),
    }
}

/// What a row costs of the bytes a file may give: its text, and the marks around each cell.
fn row_cost(cells: &[String]) -> usize {
    cells.iter().map(|cell| cell.len() + 3).sum()
}

/// A CSV file as a Markdown table. The separator is the one its first line uses most:
/// a comma, a semicolon or a tab.
pub fn csv(text: &str) -> String {
    let first = text.lines().next().unwrap_or_default();
    let separator = [',', ';', '\t']
        .into_iter()
        .max_by_key(|separator| first.matches(*separator).count())
        .unwrap_or(',');
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut left = 0;
    let mut budget = MAX_TABLE_BYTES;
    let mut keep = |mut row: Vec<String>, rows: &mut Vec<Vec<String>>| {
        if !row.iter().any(|cell| !cell.trim().is_empty()) {
            return;
        }
        row.truncate(MAX_SHEET_COLUMNS);
        let cost = row_cost(&row);
        if rows.len() >= MAX_SHEET_ROWS || cost > budget {
            budget = 0;
            left += 1;
            return;
        }
        budget -= cost;
        rows.push(row);
    };
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ch if ch == separator && !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                keep(std::mem::take(&mut row), &mut rows);
            }
            ch => cell.push(ch),
        }
    }
    row.push(cell);
    keep(row, &mut rows);
    if rows.is_empty() {
        return String::new();
    }
    let mut blocks = vec![Block::Table(rows)];
    if left > 0 {
        blocks.push(Block::Paragraph(left_out(left, "row")));
    }
    render(&blocks)
}

/// A plain text file as Markdown that reads as the file does: its lines stay lines, and
/// what would be Markdown punctuation stays text.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 16);
    for paragraph in text.replace("\r\n", "\n").split("\n\n") {
        let lines: Vec<String> = paragraph
            .lines()
            .map(str::trim_end)
            .filter(|line| !line.trim().is_empty())
            .map(|line| block_start(&escape(line)))
            .collect();
        if lines.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        // Two spaces before the end of a line keep the line break.
        out.push_str(&lines.join("  \n"));
    }
    out
}

/// The text of one shared string or inline string: its runs, without the phonetic hints.
fn string_item(item: &Element) -> String {
    let mut out = String::new();
    for child in item.elements() {
        match child.name.as_str() {
            "t" => out.push_str(&own_text(child)),
            "r" => {
                for text in child.elements().filter(|part| part.name == "t") {
                    out.push_str(&own_text(text));
                }
            }
            _ => {}
        }
    }
    out
}

/// The text directly inside an element.
fn own_text(element: &Element) -> String {
    element
        .children
        .iter()
        .filter_map(|node| match node {
            Node::Text(text) => Some(text.as_str()),
            Node::Element(_) => None,
        })
        .collect()
}

/// For each cell style of a workbook, whether it shows a number as a date or a time.
fn date_styles(styles: &Element) -> Vec<bool> {
    let custom: HashMap<&str, bool> = styles
        .child("numFmts")
        .into_iter()
        .flat_map(|formats| formats.elements())
        .filter_map(|format| {
            Some((
                format.attr("numFmtId")?,
                is_date_format(format.attr("formatCode")?),
            ))
        })
        .collect();
    styles
        .child("cellXfs")
        .into_iter()
        .flat_map(|styles| styles.elements())
        .filter(|style| style.name == "xf")
        .map(|style| {
            let id = style.attr("numFmtId").unwrap_or("0");
            match custom.get(id) {
                Some(date) => *date,
                // The formats Excel has built in for dates and times.
                None => matches!(
                    id.parse::<u32>().unwrap_or(0),
                    14..=22 | 27..=36 | 45..=47 | 50..=58
                ),
            }
        })
        .collect()
}

/// Whether a number format writes a date or a time: it names a day, month, year, hour
/// or second outside its quoted text and its bracketed conditions.
fn is_date_format(code: &str) -> bool {
    let (mut quoted, mut bracketed) = (false, false);
    for ch in code.chars() {
        match ch {
            '"' => quoted = !quoted,
            '[' if !quoted => bracketed = true,
            ']' if !quoted => bracketed = false,
            'd' | 'm' | 'y' | 'h' | 's' | 'D' | 'M' | 'Y' | 'H' | 'S' if !quoted && !bracketed => {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// The rows of a sheet that hold anything, each as its cells from column A on, and how
/// many more there are than are kept: a sheet gives its first rows, and a file no more
/// than `budget` bytes of them.
fn sheet_rows(
    sheet: &Element,
    strings: &[String],
    dates: &[bool],
    budget: &mut usize,
) -> (Vec<Vec<String>>, usize) {
    let mut rows = Vec::new();
    let mut left = 0;
    let Some(data) = sheet.child("sheetData") else {
        return (rows, left);
    };
    for row in data.elements().filter(|row| row.name == "row") {
        // Past the limit a row is counted, and its cells are not read.
        if rows.len() >= MAX_SHEET_ROWS || *budget == 0 {
            left += usize::from(row.elements().any(|cell| cell.child("v").is_some()));
            continue;
        }
        let mut cells: Vec<String> = Vec::new();
        for (index, cell) in row.elements().filter(|cell| cell.name == "c").enumerate() {
            let column = cell.attr("r").and_then(column_of).unwrap_or(index);
            if column >= MAX_SHEET_COLUMNS {
                continue;
            }
            let text = cell_text(cell, strings, dates);
            if text.trim().is_empty() {
                continue;
            }
            if cells.len() <= column {
                cells.resize(column + 1, String::new());
            }
            cells[column] = text;
        }
        if cells.is_empty() {
            continue;
        }
        let cost = row_cost(&cells);
        if cost > *budget {
            *budget = 0;
            left += 1;
            continue;
        }
        *budget -= cost;
        rows.push(cells);
    }
    (rows, left)
}

/// The column a cell reference names, counted from 0: `A1` is 0, `AB7` is 27.
fn column_of(reference: &str) -> Option<usize> {
    let mut column = 0usize;
    for letter in reference.bytes().take_while(u8::is_ascii_alphabetic) {
        column = column
            .checked_mul(26)?
            .checked_add(usize::from(letter.to_ascii_uppercase() - b'A') + 1)?;
    }
    column.checked_sub(1)
}

fn cell_text(cell: &Element, strings: &[String], dates: &[bool]) -> String {
    let value = cell.child("v").map(own_text).unwrap_or_default();
    // A formula nobody calculated yet (the file was written, not saved by a spreadsheet
    // program) is shown as it was written.
    if value.trim().is_empty() {
        if let Some(formula) = cell.child("f").map(own_text).filter(|f| !f.is_empty()) {
            return format!("={formula}");
        }
    }
    match cell.attr("t") {
        Some("s") => value
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|index| strings.get(index))
            .cloned()
            .unwrap_or_default(),
        Some("inlineStr") => cell.child("is").map(string_item).unwrap_or_default(),
        Some("b") => if value.trim() == "1" { "TRUE" } else { "FALSE" }.to_owned(),
        Some("str" | "e") => value,
        _ => {
            let dated = cell
                .attr("s")
                .and_then(|style| style.parse::<usize>().ok())
                .and_then(|style| dates.get(style))
                .copied()
                .unwrap_or(false);
            let number = value.trim().parse::<f64>().ok();
            match number {
                Some(serial) if dated => date_text(serial).unwrap_or(value),
                Some(number) => number_text(number),
                None => value,
            }
        }
    }
}

/// A stored number as a person writes it: without the noise of binary fractions.
fn number_text(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        return format!("{number:.0}");
    }
    let rounded = (number * 1e10).round() / 1e10;
    format!("{rounded}")
}

/// The date or time a serial number of Excel stands for: days since the end of 1899,
/// with the time of day as the fraction.
fn date_text(serial: f64) -> Option<String> {
    if !(0.0..2_958_466.0).contains(&serial) {
        return None;
    }
    let days = serial.floor();
    let seconds = ((serial - days) * 86_400.0).round() as i64;
    let start = chrono::NaiveDate::from_ymd_opt(1899, 12, 30)?.and_hms_opt(0, 0, 0)?;
    let moment = start + chrono::Duration::days(days as i64) + chrono::Duration::seconds(seconds);
    Some(if days == 0.0 {
        moment.format("%H:%M").to_string()
    } else if seconds == 0 {
        moment.format("%Y-%m-%d").to_string()
    } else {
        moment.format("%Y-%m-%d %H:%M").to_string()
    })
}

// ----- the archive -------------------------------------------------------------

/// The parts of an archive, read within the limits.
struct Archive<R> {
    zip: zip::ZipArchive<R>,
    limits: Limits,
    read: u64,
}

impl<R: Read + Seek> Archive<R> {
    fn open(source: R, limits: Limits) -> Result<Self> {
        let zip = zip::ZipArchive::new(source).map_err(|_| {
            Error::invalid("the file is not a valid Office file: its ZIP archive could not be read")
        })?;
        if zip.len() > limits.entries {
            return Err(Error::invalid(format!(
                "the file holds {} entries, more than the {} Otake reads",
                zip.len(),
                limits.entries
            )));
        }
        Ok(Archive {
            zip,
            limits,
            read: 0,
        })
    }

    /// The bytes of one part, or `None` when the archive does not have it.
    fn part(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        let limit = self.limits.part;
        let mut bytes = Vec::new();
        {
            let file = match self.zip.by_name(name) {
                Ok(file) => file,
                Err(zip::result::ZipError::FileNotFound) => return Ok(None),
                Err(e) => {
                    return Err(Error::invalid(format!("{name} could not be read: {e}")));
                }
            };
            if file.size() > limit {
                return Err(too_large(name, limit));
            }
            // The declared size is not trusted: the read stops one byte past the limit.
            file.take(limit + 1).read_to_end(&mut bytes)?;
        }
        if bytes.len() as u64 > limit {
            return Err(too_large(name, limit));
        }
        self.read += bytes.len() as u64;
        if self.read > self.limits.total {
            return Err(Error::invalid(format!(
                "the file is too large to read: more than {} bytes of its text parts",
                self.limits.total
            )));
        }
        Ok(Some(bytes))
    }

    fn xml(&mut self, name: &str) -> Result<Option<Element>> {
        match self.part(name)? {
            Some(bytes) => parse(&bytes).map(Some),
            None => Ok(None),
        }
    }

    /// The relationships in a `.rels` part, with their targets resolved
    /// against `base`, the folder of the part they belong to.
    fn relationships(&mut self, rels_path: &str, base: &str) -> Result<HashMap<String, Rel>> {
        let Some(root) = self.xml(rels_path)? else {
            return Ok(HashMap::new());
        };
        Ok(root
            .elements()
            .filter(|rel| rel.name == "Relationship")
            .filter_map(|rel| {
                Some((
                    rel.attr("Id")?.to_owned(),
                    Rel {
                        kind: rel.attr("Type").unwrap_or_default().to_owned(),
                        target: resolve(base, rel.attr("Target")?),
                    },
                ))
            })
            .collect())
    }
}

fn too_large(name: &str, limit: u64) -> Error {
    Error::invalid(format!(
        "the file is too large to read: {name} is more than {limit} bytes"
    ))
}

/// A relationship: its type, and the part it points to.
struct Rel {
    kind: String,
    target: String,
}

/// The relationships part of `part` and the folder `part` is in.
fn rels_of(part: &str) -> (String, String) {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let base = if dir.is_empty() {
        String::new()
    } else {
        format!("{dir}/")
    };
    (format!("{base}_rels/{file}.rels"), base)
}

/// `target` read from the folder `base`, with `..` and `.` taken out.
fn resolve(base: &str, target: &str) -> String {
    let joined = match target.strip_prefix('/') {
        Some(absolute) => absolute.to_owned(),
        None => format!("{base}{target}"),
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

// ----- XML ---------------------------------------------------------------------

/// An XML element: its name without the prefix, its attributes with their
/// prefixes, and its children in document order.
#[derive(Debug, Default)]
struct Element {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
}

#[derive(Debug)]
enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    /// An attribute by its name, with its prefix (`r:id`) or without it (`val`).
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name || local(key) == name)
            .map(|(_, value)| value.as_str())
    }

    fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|element| element.name == name)
    }
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn xml_error(e: impl std::fmt::Display) -> Error {
    Error::invalid(format!("the file's XML could not be read: {e}"))
}

/// The document element of `bytes`, with its text kept.
fn parse(bytes: &[u8]) -> Result<Element> {
    let mut reader = quick_xml::Reader::from_reader(bytes);
    // The first entry holds the document element, which is its only child.
    let mut stack: Vec<Element> = vec![Element::default()];
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_event_into(&mut buf).map_err(xml_error)? {
            Event::Start(start) => {
                if stack.len() > MAX_DEPTH {
                    return Err(xml_error("the elements are nested too deeply"));
                }
                stack.push(element(&start)?);
            }
            Event::Empty(start) => {
                let node = Node::Element(element(&start)?);
                add(&mut stack, node);
            }
            Event::End(_) => {
                if stack.len() > 1 {
                    if let Some(done) = stack.pop() {
                        add(&mut stack, Node::Element(done));
                    }
                }
            }
            Event::Text(text) => {
                let text = text.xml10_content().map_err(xml_error)?;
                add(&mut stack, Node::Text(text.into_owned()));
            }
            Event::CData(data) => {
                let text = data.decode().map_err(xml_error)?;
                add(&mut stack, Node::Text(text.into_owned()));
            }
            Event::GeneralRef(reference) => {
                if let Some(ch) = reference_char(&reference)? {
                    add(&mut stack, Node::Text(ch.to_string()));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if stack.len() != 1 {
        return Err(xml_error("an element is not closed"));
    }
    let holder = stack.pop().unwrap_or_default();
    holder
        .children
        .into_iter()
        .find_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
        .ok_or_else(|| xml_error("the document has no element"))
}

fn add(stack: &mut [Element], node: Node) {
    if let Some(open) = stack.last_mut() {
        open.children.push(node);
    }
}

fn element(start: &BytesStart) -> Result<Element> {
    let name = String::from_utf8_lossy(start.name().local_name().as_ref()).into_owned();
    let mut attrs = Vec::new();
    for attr in start.attributes() {
        let attr = attr.map_err(xml_error)?;
        let key = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
        let raw = String::from_utf8_lossy(&attr.value);
        let value = quick_xml::escape::unescape(&raw)
            .map_err(xml_error)?
            .into_owned();
        attrs.push((key, value));
    }
    Ok(Element {
        name,
        attrs,
        children: Vec::new(),
    })
}

/// The character of an entity or character reference such as `&amp;` or `&#233;`.
fn reference_char(reference: &BytesRef) -> Result<Option<char>> {
    if let Some(ch) = reference.resolve_char_ref().map_err(xml_error)? {
        return Ok(Some(ch));
    }
    let name = reference.decode().map_err(xml_error)?;
    Ok(match name.as_ref() {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => None,
    })
}

// ----- text of a paragraph -----------------------------------------------------

/// The text of a paragraph or other run container: runs in order, tabs as
/// tabs, line breaks as newlines. Deleted text and field codes are left out.
fn runs_text(element: &Element) -> String {
    let mut out = String::new();
    push_runs(element, &mut out);
    out
}

fn push_runs(element: &Element, out: &mut String) {
    for node in &element.children {
        match node {
            Node::Text(text) => {
                if element.name == "t" {
                    out.push_str(text);
                }
            }
            Node::Element(child) => match child.name.as_str() {
                "pPr" | "rPr" | "endParaRPr" | "delText" | "instrText" => {}
                "tab" => out.push('\t'),
                // A page break is not a line of text.
                "br" if child.attr("type") == Some("page") => {}
                "br" | "cr" => out.push('\n'),
                _ => push_runs(child, out),
            },
        }
    }
}

/// The text of every paragraph inside `element`, in order, without the empty ones.
fn paragraph_texts(element: &Element, out: &mut Vec<String>) {
    for child in element.elements() {
        if child.name == "p" {
            let text = runs_text(child);
            if !text.trim().is_empty() {
                out.push(text.trim().to_owned());
            }
        } else {
            paragraph_texts(child, out);
        }
    }
}

// ----- blocks and Markdown -------------------------------------------------------

/// One block of the Markdown, before it is written.
#[derive(Debug, PartialEq)]
enum Block {
    Paragraph(String),
    Heading(usize, String),
    Item {
        depth: usize,
        ordered: bool,
        text: String,
    },
    /// The first row is the header; every row is a list of cell texts.
    Table(Vec<Vec<String>>),
}

/// Blocks in order as Markdown: one blank line between blocks, and none
/// between the items of one list.
fn render(blocks: &[Block]) -> String {
    let mut out = String::new();
    let mut after_item = false;
    for block in blocks {
        let item = matches!(block, Block::Item { .. });
        if !out.is_empty() {
            out.push_str(if item && after_item { "\n" } else { "\n\n" });
        }
        match block {
            Block::Paragraph(text) => out.push_str(&lines(text, "")),
            Block::Heading(level, text) => {
                out.push_str(&"#".repeat(*level));
                out.push(' ');
                out.push_str(&escape(&collapse(text)));
            }
            Block::Item {
                depth,
                ordered,
                text,
            } => {
                let indent = "  ".repeat(*depth);
                let marker = if *ordered { "1. " } else { "- " };
                out.push_str(&indent);
                out.push_str(marker);
                let continued = format!("{indent}{}", " ".repeat(marker.len()));
                out.push_str(&lines(text, &continued));
            }
            Block::Table(rows) => table(rows, &mut out),
        }
        after_item = item;
    }
    out
}

/// The lines of a paragraph, each escaped, joined by hard line breaks that
/// keep `continued` in front of every line after the first.
fn lines(text: &str, continued: &str) -> String {
    text.trim()
        .lines()
        .map(|line| block_start(&escape(line.trim_end())))
        .collect::<Vec<_>>()
        .join(&format!("  \n{continued}"))
}

/// A Markdown table: the first row is its header, short rows are padded.
fn table(rows: &[Vec<String>], out: &mut String) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let row_line = |cells: &[String]| {
        let mut line = String::from("|");
        for column in 0..columns {
            line.push(' ');
            if let Some(cell) = cells.get(column) {
                line.push_str(&escape(&collapse(cell)));
            }
            line.push_str(" |");
        }
        line
    };
    let mut lines = Vec::with_capacity(rows.len() + 1);
    for (index, cells) in rows.iter().enumerate() {
        lines.push(row_line(cells));
        if index == 0 {
            lines.push(format!("|{}", " --- |".repeat(columns)));
        }
    }
    out.push_str(&lines.join("\n"));
}

/// Markdown punctuation in text is escaped, so that the text reads as written.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '|' | '~') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// A line that would start a heading, quote, list, rule or numbered list is
/// escaped at its start, so that it stays a paragraph.
fn block_start(line: &str) -> String {
    match line.chars().next() {
        Some(first @ ('#' | '>' | '-' | '+' | '=')) => format!("\\{first}{}", &line[1..]),
        Some(_) => {
            let digits = line.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 0 && matches!(line.as_bytes().get(digits), Some(b'.' | b')')) {
                format!("{}\\{}", &line[..digits], &line[digits..])
            } else {
                line.to_owned()
            }
        }
        None => String::new(),
    }
}

/// Whitespace runs collapsed to single spaces.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A table as Markdown: its rows of cell texts. Nothing for a table without cells.
fn table_block(table: &Element) -> Option<Block> {
    let rows: Vec<Vec<String>> = table
        .elements()
        .filter(|row| row.name == "tr")
        .map(|row| {
            row.elements()
                .filter(|cell| cell.name == "tc")
                .map(|cell| {
                    let mut paragraphs = Vec::new();
                    paragraph_texts(cell, &mut paragraphs);
                    paragraphs.join(" ")
                })
                .collect()
        })
        .collect();
    rows.iter()
        .any(|row| !row.is_empty())
        .then_some(Block::Table(rows))
}

// ----- Word --------------------------------------------------------------------

/// Which list levels are numbered, from `word/numbering.xml`.
#[derive(Default)]
struct Numbering {
    /// The abstract list each list instance follows, by `numId`.
    abstract_of: HashMap<String, String>,
    /// Whether each level of an abstract list is numbered, by its id.
    numbered: HashMap<String, HashMap<usize, bool>>,
}

impl Numbering {
    fn read(root: &Element) -> Numbering {
        let mut numbering = Numbering::default();
        for abstract_list in root.elements().filter(|e| e.name == "abstractNum") {
            let Some(id) = abstract_list.attr("abstractNumId") else {
                continue;
            };
            let levels = numbering.numbered.entry(id.to_owned()).or_default();
            for level in abstract_list.elements().filter(|e| e.name == "lvl") {
                let Some(depth) = level.attr("ilvl").and_then(|v| v.parse::<usize>().ok()) else {
                    continue;
                };
                let format = level
                    .child("numFmt")
                    .and_then(|f| f.attr("val"))
                    .unwrap_or("bullet");
                levels.insert(depth, !matches!(format, "bullet" | "none"));
            }
        }
        for instance in root.elements().filter(|e| e.name == "num") {
            let id = instance.attr("numId");
            let abstract_id = instance.child("abstractNumId").and_then(|a| a.attr("val"));
            if let (Some(id), Some(abstract_id)) = (id, abstract_id) {
                numbering
                    .abstract_of
                    .insert(id.to_owned(), abstract_id.to_owned());
            }
        }
        numbering
    }

    fn ordered(&self, num_id: &str, depth: usize) -> bool {
        self.abstract_of
            .get(num_id)
            .and_then(|abstract_id| self.numbered.get(abstract_id))
            .and_then(|levels| levels.get(&depth))
            .copied()
            .unwrap_or(false)
    }
}

fn docx_body(container: &Element, numbering: &Numbering, blocks: &mut Vec<Block>) {
    for child in container.elements() {
        match child.name.as_str() {
            "p" => blocks.extend(docx_paragraph(child, numbering)),
            "tbl" => blocks.extend(table_block(child)),
            "sdt" => {
                if let Some(content) = child.child("sdtContent") {
                    docx_body(content, numbering, blocks);
                }
            }
            _ => {}
        }
    }
}

fn docx_paragraph(paragraph: &Element, numbering: &Numbering) -> Option<Block> {
    let text = runs_text(paragraph);
    if text.trim().is_empty() {
        return None;
    }
    let props = paragraph.child("pPr");
    let style = props
        .and_then(|props| props.child("pStyle"))
        .and_then(|style| style.attr("val"));
    if let Some(level) = style.and_then(heading_level) {
        return Some(Block::Heading(level, text));
    }
    if let Some(list) = props.and_then(|props| props.child("numPr")) {
        let num_id = list
            .child("numId")
            .and_then(|id| id.attr("val"))
            .unwrap_or("0");
        // A list id of zero means the paragraph is not in a list.
        if num_id != "0" {
            let depth = list
                .child("ilvl")
                .and_then(|level| level.attr("val"))
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or(0)
                .min(MAX_LIST_DEPTH);
            return Some(Block::Item {
                depth,
                ordered: numbering.ordered(num_id, depth),
                text,
            });
        }
    }
    Some(Block::Paragraph(text))
}

/// The level of a heading style: `Title` is the first level, `Heading1` to
/// `Heading6` are the levels they name.
fn heading_level(style: &str) -> Option<usize> {
    if style == "Title" {
        return Some(1);
    }
    let level = style.strip_prefix("Heading")?.parse::<usize>().ok()?;
    (1..=6).contains(&level).then_some(level)
}

// ----- PowerPoint --------------------------------------------------------------

/// A shape of a slide or of its notes: its placeholder type, the text of its
/// paragraphs, and the blocks they make.
struct Shape {
    placeholder: Option<String>,
    text: String,
    blocks: Vec<Block>,
}

impl Shape {
    fn is_title(&self) -> bool {
        matches!(self.placeholder.as_deref(), Some("title" | "ctrTitle"))
    }
}

fn slide_blocks(slide: &Element, notes: Option<&Element>, number: usize, blocks: &mut Vec<Block>) {
    let mut shapes = Vec::new();
    if let Some(tree) = slide.child("cSld").and_then(|c| c.child("spTree")) {
        collect_shapes(tree, &mut shapes);
    }
    let title_at = shapes.iter().position(Shape::is_title);
    let title = title_at
        .map(|at| collapse(&shapes[at].text))
        .filter(|title| !title.is_empty());
    let heading = match title {
        Some(title) => format!("Slide {number}: {title}"),
        None => format!("Slide {number}"),
    };
    blocks.push(Block::Heading(2, heading));
    for (at, shape) in shapes.into_iter().enumerate() {
        if Some(at) != title_at {
            blocks.extend(shape.blocks);
        }
    }

    let mut speaker_notes = Vec::new();
    if let Some(tree) = notes
        .and_then(|n| n.child("cSld"))
        .and_then(|c| c.child("spTree"))
    {
        let mut note_shapes = Vec::new();
        collect_shapes(tree, &mut note_shapes);
        for shape in note_shapes {
            let furniture = matches!(
                shape.placeholder.as_deref(),
                Some("sldNum" | "hdr" | "ftr" | "dt")
            );
            if !furniture {
                speaker_notes.extend(shape.blocks);
            }
        }
    }
    if !speaker_notes.is_empty() {
        blocks.push(Block::Paragraph("Speaker notes:".to_owned()));
        blocks.extend(speaker_notes);
    }
}

/// The shapes of a tree in order: text boxes and placeholders, the shapes in
/// groups, and tables.
fn collect_shapes(container: &Element, out: &mut Vec<Shape>) {
    for child in container.elements() {
        match child.name.as_str() {
            "sp" => out.push(text_shape(child)),
            "grpSp" => collect_shapes(child, out),
            "graphicFrame" => {
                let table = child
                    .child("graphic")
                    .and_then(|graphic| graphic.child("graphicData"))
                    .and_then(|data| data.child("tbl"));
                if let Some(table) = table {
                    out.push(Shape {
                        placeholder: None,
                        text: String::new(),
                        blocks: table_block(table).into_iter().collect(),
                    });
                }
            }
            _ => {}
        }
    }
}

fn text_shape(shape: &Element) -> Shape {
    let placeholder = shape
        .child("nvSpPr")
        .and_then(|props| props.child("nvPr"))
        .and_then(|props| props.child("ph"))
        .map(|ph| ph.attr("type").unwrap_or("body").to_owned());
    let mut text = Vec::new();
    let mut blocks = Vec::new();
    if let Some(body) = shape.child("txBody") {
        for paragraph in body.elements().filter(|e| e.name == "p") {
            let content = runs_text(paragraph);
            if content.trim().is_empty() {
                continue;
            }
            text.push(content.trim().to_owned());
            blocks.extend(pptx_paragraph(paragraph, content));
        }
    }
    Shape {
        placeholder,
        text: text.join(" "),
        blocks,
    }
}

/// A paragraph of a text box: a list item when it has a bullet or a number,
/// else a paragraph.
fn pptx_paragraph(paragraph: &Element, text: String) -> Option<Block> {
    let props = paragraph.child("pPr");
    let bullet = props.and_then(|props| {
        if props.child("buChar").is_some() {
            Some(false)
        } else if props.child("buAutoNum").is_some() {
            Some(true)
        } else {
            None
        }
    });
    let depth = props
        .and_then(|props| props.attr("lvl"))
        .and_then(|level| level.parse::<usize>().ok())
        .unwrap_or(0)
        .min(MAX_LIST_DEPTH);
    Some(match bullet {
        Some(ordered) => Block::Item {
            depth,
            ordered,
            text,
        },
        None => Block::Paragraph(text),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    const P: &str = "xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"";
    const A: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"";
    const R: &str =
        "xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
    const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";

    /// A ZIP archive with these parts, each a file of the given name and body.
    fn archive(parts: &[(&str, String)]) -> Cursor<Vec<u8>> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in parts {
            zip.start_file(*name, SimpleFileOptions::default())
                .expect("a part");
            zip.write_all(body.as_bytes()).expect("the part is written");
        }
        let bytes = zip.finish().expect("a finished archive").into_inner();
        Cursor::new(bytes)
    }

    fn word_parts(document: String) -> Vec<(&'static str, String)> {
        vec![
            ("word/document.xml", document),
            ("word/numbering.xml", NUMBERING.to_owned()),
        ]
    }

    const NUMBERING: &str = concat!(
        "<w:numbering ",
        "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
        "<w:abstractNum w:abstractNumId=\"0\">",
        "<w:lvl w:ilvl=\"0\"><w:numFmt w:val=\"bullet\"/></w:lvl>",
        "<w:lvl w:ilvl=\"1\"><w:numFmt w:val=\"bullet\"/></w:lvl>",
        "</w:abstractNum>",
        "<w:abstractNum w:abstractNumId=\"1\">",
        "<w:lvl w:ilvl=\"0\"><w:numFmt w:val=\"decimal\"/></w:lvl>",
        "</w:abstractNum>",
        "<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>",
        "<w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>",
        "</w:numbering>"
    );

    fn word_document() -> String {
        format!(
            "<w:document {W}><w:body>\
<w:p><w:pPr><w:pStyle w:val=\"Title\"/></w:pPr><w:r><w:t>Quarterly plan</w:t></w:r></w:p>\
<w:p><w:pPr><w:pStyle w:val=\"Heading2\"/></w:pPr><w:r><w:t>Goals &amp; owners</w:t></w:r></w:p>\
<w:p><w:r><w:t xml:space=\"preserve\">Ship the </w:t></w:r><w:r><w:t>beta</w:t></w:r>\
<w:r><w:br/></w:r><w:r><w:t>today</w:t></w:r></w:p>\
<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr>\
<w:r><w:t>First item</w:t></w:r></w:p>\
<w:p><w:pPr><w:numPr><w:ilvl w:val=\"1\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr>\
<w:r><w:t>Nested step</w:t></w:r></w:p>\
<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"2\"/></w:numPr></w:pPr>\
<w:r><w:t>Numbered</w:t></w:r></w:p>\
<w:tbl>\
<w:tr><w:tc><w:p><w:r><w:t>Task</w:t></w:r></w:p></w:tc>\
<w:tc><w:p><w:r><w:t>Owner</w:t></w:r></w:p></w:tc></w:tr>\
<w:tr><w:tc><w:p><w:r><w:t>Write | test</w:t></w:r></w:p></w:tc>\
<w:tc><w:p><w:r><w:t>Ana</w:t></w:r></w:p></w:tc></w:tr>\
</w:tbl>\
<w:p><w:r><w:delText>gone</w:delText></w:r><w:r><w:t>kept</w:t></w:r></w:p>\
</w:body></w:document>"
        )
    }

    #[test]
    fn word_headings_lists_tables_and_breaks_read_as_markdown() {
        let text =
            docx(archive(&word_parts(word_document())), LIMITS).expect("the text of the document");
        assert_eq!(
            text,
            "# Quarterly plan\n\n\
## Goals & owners\n\n\
Ship the beta  \ntoday\n\n\
- First item\n  - Nested step\n1. Numbered\n\n\
| Task | Owner |\n| --- | --- |\n| Write \\| test | Ana |\n\n\
kept"
        );
    }

    fn slide(title: Option<&str>, body: &str) -> String {
        let title = title.map_or(String::new(), |title| {
            format!(
                "<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Title\"/><p:cNvSpPr/>\
<p:nvPr><p:ph type=\"title\"/></p:nvPr></p:nvSpPr><p:spPr/>\
<p:txBody><a:bodyPr/><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp>"
            )
        });
        format!("<p:sld {P} {A}><p:cSld><p:spTree>{title}{body}</p:spTree></p:cSld></p:sld>")
    }

    fn notes(text: &str) -> String {
        format!(
            "<p:notes {P} {A}><p:cSld><p:spTree>\
<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide Image\"/><p:cNvSpPr/>\
<p:nvPr><p:ph type=\"sldImg\"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp>\
<p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes\"/><p:cNvSpPr/>\
<p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/>\
<p:txBody><a:bodyPr/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
<p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Number\"/><p:cNvSpPr/>\
<p:nvPr><p:ph type=\"sldNum\" idx=\"12\"/></p:nvPr></p:nvSpPr><p:spPr/>\
<p:txBody><a:bodyPr/><a:p><a:fld type=\"slidenum\"><a:t>1</a:t></a:fld></a:p></p:txBody></p:sp>\
</p:spTree></p:cSld></p:notes>"
        )
    }

    fn rels(items: &[(&str, &str, &str)]) -> String {
        let items: String = items
            .iter()
            .map(|(id, kind, target)| {
                format!("<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{target}\"/>")
            })
            .collect();
        format!(
            "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{items}</Relationships>"
        )
    }

    /// A deck whose slides are listed as slide2 then slide1: presentation order, not file order.
    fn deck() -> Cursor<Vec<u8>> {
        let presentation = format!(
            "<p:presentation {P} {R}><p:sldIdLst>\
<p:sldId id=\"256\" r:id=\"rId3\"/><p:sldId id=\"257\" r:id=\"rId2\"/>\
</p:sldIdLst></p:presentation>"
        );
        let presentation_rels = rels(&[
            ("rId2", "slide", "slides/slide1.xml"),
            ("rId3", "slide", "slides/slide2.xml"),
        ]);
        let opening_body = concat!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Points\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr>",
            "<p:spPr/><p:txBody><a:bodyPr/>",
            "<a:p><a:pPr><a:buChar char=\"•\"/></a:pPr><a:r><a:t>Revenue grew</a:t></a:r></a:p>",
            "<a:p><a:r><a:t>Plain line</a:t></a:r></a:p>",
            "</p:txBody></p:sp>",
            "<p:graphicFrame><p:nvGraphicFramePr/><a:graphic><a:graphicData>",
            "<a:tbl>",
            "<a:tr><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>Region</a:t></a:r></a:p></a:txBody></a:tc>",
            "<a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>Sales</a:t></a:r></a:p></a:txBody></a:tc></a:tr>",
            "<a:tr><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>North</a:t></a:r></a:p></a:txBody></a:tc>",
            "<a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>12</a:t></a:r></a:p></a:txBody></a:tc></a:tr>",
            "</a:tbl></a:graphicData></a:graphic></p:graphicFrame>",
        );
        let closing_body =
            "<p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Thanks\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>\
<p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>Thank you</a:t></a:r></a:p></p:txBody></p:sp>";
        let parts = vec![
            ("ppt/presentation.xml", presentation),
            ("ppt/_rels/presentation.xml.rels", presentation_rels),
            ("ppt/slides/slide1.xml", slide(None, closing_body)),
            ("ppt/slides/slide2.xml", slide(Some("Opening"), opening_body)),
            (
                "ppt/slides/_rels/slide2.xml.rels",
                rels(&[(
                    "rId1",
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide",
                    "../notesSlides/notesSlide2.xml",
                )]),
            ),
            ("ppt/notesSlides/notesSlide2.xml", notes("Say hello first")),
        ];
        archive(&parts)
    }

    #[test]
    fn slides_come_in_presentation_order_with_their_notes() {
        let text = pptx(deck(), LIMITS).expect("the text of the deck");
        assert_eq!(
            text,
            "## Slide 1: Opening\n\n\
- Revenue grew\n\nPlain line\n\n\
| Region | Sales |\n| --- | --- |\n| North | 12 |\n\n\
Speaker notes:\n\nSay hello first\n\n\
## Slide 2\n\nThank you"
        );
    }

    #[test]
    fn a_part_over_the_cap_is_refused() {
        let tight = Limits {
            part: 200,
            ..LIMITS
        };
        assert!(docx(archive(&word_parts(word_document())), tight).is_err());
    }

    #[test]
    fn the_total_of_all_parts_is_capped() {
        let tight = Limits {
            total: 1000,
            ..LIMITS
        };
        assert!(docx(archive(&word_parts(word_document())), tight).is_err());
    }

    #[test]
    fn an_archive_with_too_many_entries_is_refused() {
        let mut parts = word_parts(word_document());
        parts.push(("docProps/core.xml", String::from("<cp:coreProperties/>")));
        let few = Limits {
            entries: 2,
            ..LIMITS
        };
        assert!(docx(archive(&parts), few).is_err());
    }

    #[test]
    fn a_file_without_its_main_part_is_not_read() {
        let other = [("docProps/core.xml", String::from("<cp:coreProperties/>"))];
        assert!(docx(archive(&other), LIMITS).is_err());
        assert!(pptx(archive(&other), LIMITS).is_err());
    }

    fn workbook_parts(sheet: &str) -> Vec<(&'static str, String)> {
        vec![
            (
                "xl/workbook.xml",
                format!(
                    "<workbook {R}><sheets>\
                     <sheet name=\"Budget 2026\" sheetId=\"1\" r:id=\"rId1\"/>\
                     <sheet name=\"Empty\" sheetId=\"2\" r:id=\"rId2\"/>\
                     <sheet name=\"Chart\" sheetId=\"3\" r:id=\"rId3\"/>\
                     </sheets></workbook>"
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                String::from(
                    "<Relationships>\
                     <Relationship Id=\"rId1\" Type=\"t/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
                     <Relationship Id=\"rId2\" Type=\"t/worksheet\" Target=\"worksheets/sheet2.xml\"/>\
                     <Relationship Id=\"rId3\" Type=\"t/chartsheet\" Target=\"chartsheets/sheet1.xml\"/>\
                     </Relationships>",
                ),
            ),
            (
                "xl/sharedStrings.xml",
                String::from(
                    "<sst><si><t>Item</t></si><si><t>Cost</t></si>\
                     <si><r><t>Scan</t></r><r><t>ners</t></r><rPh><t>sukyana</t></rPh></si>\
                     <si><t>Due</t></si></sst>",
                ),
            ),
            (
                "xl/styles.xml",
                String::from(
                    "<styleSheet><numFmts>\
                     <numFmt numFmtId=\"164\" formatCode=\"dd/mm/yyyy\"/>\
                     <numFmt numFmtId=\"165\" formatCode=\"#,##0.00 &quot;days&quot;\"/>\
                     </numFmts><cellXfs><xf numFmtId=\"0\"/><xf numFmtId=\"164\"/>\
                     <xf numFmtId=\"165\"/></cellXfs></styleSheet>",
                ),
            ),
            ("xl/worksheets/sheet1.xml", sheet.to_owned()),
            (
                "xl/worksheets/sheet2.xml",
                String::from("<worksheet><sheetData/></worksheet>"),
            ),
        ]
    }

    /// A workbook is read sheet by sheet as tables: texts shared or written in the cell,
    /// numbers as a person writes them, dates as dates, a formula as its last result, and
    /// each cell in its own column although empty cells are not stored.
    #[test]
    fn a_workbook_is_read_as_the_tables_of_its_sheets() {
        let sheet = "<worksheet><sheetData>\
            <row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\" t=\"s\"><v>1</v></c>\
            <c r=\"D1\" t=\"s\"><v>3</v></c></row>\
            <row r=\"2\"><c r=\"A2\" t=\"s\"><v>2</v></c><c r=\"B2\"><v>1250.5000000000002</v></c>\
            <c r=\"D2\" s=\"1\"><v>46371</v></c></row>\
            <row r=\"3\"><c r=\"A3\" t=\"inlineStr\"><is><t>Labels | new</t></is></c>\
            <c r=\"B3\" s=\"2\"><v>3</v></c><c r=\"C3\" t=\"b\"><v>1</v></c>\
            <c r=\"D3\" t=\"str\"><f>A1&amp;\"x\"</f><v>Itemx</v></c></row>\
            <row r=\"4\"/>\
            <row r=\"5\"><c r=\"B5\"><f>SUM(B2:B3)</f></c></row>\
            </sheetData></worksheet>";
        let text = xlsx(archive(&workbook_parts(sheet)), LIMITS).expect("a workbook");
        assert!(text.contains("## Budget 2026"), "{text}");
        assert!(text.contains("| Item | Cost |  | Due |"), "{text}");
        assert!(
            text.contains("| Scanners | 1250.5 |  | 2026-12-15 |"),
            "{text}"
        );
        assert!(
            text.contains("| Labels \\| new | 3 | TRUE | Itemx |"),
            "{text}"
        );
        assert!(text.contains("|  | =SUM(B2:B3) |  |  |"), "{text}");
        // A sheet without cells and a sheet that is a chart are not written.
        assert!(!text.contains("Empty") && !text.contains("Chart"), "{text}");

        let other = [("docProps/core.xml", String::from("<cp:coreProperties/>"))];
        assert!(xlsx(archive(&other), LIMITS).is_err());
    }

    #[test]
    fn a_serial_number_of_excel_is_a_date_a_time_or_both() {
        assert_eq!(date_text(46371.0).as_deref(), Some("2026-12-15"));
        assert_eq!(date_text(46371.75).as_deref(), Some("2026-12-15 18:00"));
        assert_eq!(date_text(0.5).as_deref(), Some("12:00"));
        assert_eq!(date_text(-1.0), None);
        assert!(is_date_format("[$-409]d mmm yy"));
        assert!(!is_date_format("#,##0.00 \"days\""));
        assert!(!is_date_format("General"));
        assert_eq!(column_of("A1"), Some(0));
        assert_eq!(column_of("AB7"), Some(27));
    }

    #[test]
    fn a_csv_file_is_a_table_whatever_separates_its_cells() {
        let text = csv("name;note;count\r\nAna;\"said \"\"hi\"\"; twice\";2\r\n\r\nBudi;;3");
        assert_eq!(
            text,
            "| name | note | count |\n| --- | --- | --- |\n| Ana | said \"hi\"; twice | 2 |\n| Budi |  | 3 |"
        );
        assert_eq!(csv("a,b\n1,2\n"), "| a | b |\n| --- | --- |\n| 1 | 2 |");
        assert_eq!(csv(""), "");
    }

    /// A long table gives its first rows and says how many it left out, and a file gives
    /// no more than its share of bytes however many sheets it has.
    #[test]
    fn a_long_table_is_cut_and_says_so() {
        let lines: String = (0..MAX_SHEET_ROWS + 20)
            .map(|n| format!("r{n},x\n"))
            .collect();
        let text = csv(&format!("name,mark\n{lines}"));
        assert!(
            text.contains(&format!("| r{} | x |", MAX_SHEET_ROWS - 2)),
            "the last row kept"
        );
        assert!(!text.contains(&format!("| r{} | x |", MAX_SHEET_ROWS - 1)));
        assert!(
            text.ends_with("21 more rows are left out."),
            "{}",
            &text[text.len() - 60..]
        );

        let rows: String = (1..=MAX_SHEET_ROWS + 1)
            .map(|n| format!("<row r=\"{n}\"><c r=\"A{n}\"><v>{n}</v></c></row>"))
            .collect();
        let sheet =
            format!("<worksheet><sheetData>{rows}<row r=\"9999\"/></sheetData></worksheet>");
        let text = xlsx(archive(&workbook_parts(&sheet)), LIMITS).expect("a workbook");
        assert!(
            text.contains(&format!("| {MAX_SHEET_ROWS} |")),
            "the last row kept"
        );
        assert!(
            text.ends_with("1 more row is left out."),
            "{}",
            &text[text.len() - 60..]
        );

        // One wide row takes the whole share: the rows after it are counted, not read.
        let wide = "w".repeat(MAX_TABLE_BYTES - 10);
        let text = csv(&format!("{wide}\nsecond\nthird\n"));
        assert!(
            text.ends_with("2 more rows are left out."),
            "{}",
            &text[text.len() - 60..]
        );
    }

    #[test]
    fn a_text_file_reads_as_it_was_written() {
        assert_eq!(
            plain("# Not a heading\r\nsecond *line*\r\n\r\n\r\n- not a list\n"),
            "\\# Not a heading  \nsecond \\*line\\*\n\n\\- not a list"
        );
        assert_eq!(plain("  \n\n"), "");
    }
}
