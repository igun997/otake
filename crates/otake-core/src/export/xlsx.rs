//! An `.xlsx` workbook written as its SpreadsheetML parts, zipped. Formulas are
//! stored as formulas, with no cached result: the workbook asks Excel and
//! LibreOffice to calculate everything when it is opened (`fullCalcOnLoad`).

use std::collections::HashMap;
use std::io::{Cursor, Write};

use chrono::NaiveDate;
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

use super::sheet::{Cell, CellValue, Sheet, Workbook};
use crate::{Error, Result};

const FONT: &str = "Calibri";
const HEADER_FILL: &str = "FFF7F6F3";
const DATE_FORMAT: &str = "yyyy-mm-dd";
/// Number formats below this id are built into Excel.
const FIRST_CUSTOM_FORMAT: u32 = 164;

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const NS_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

pub fn write(workbook: &Workbook) -> Result<Vec<u8>> {
    let mut strings = Strings::default();
    let mut styles = Styles::default();
    let mut sheet_parts = Vec::with_capacity(workbook.sheets.len());
    for sheet in &workbook.sheets {
        sheet_parts.push(sheet_xml(sheet, &mut strings, &mut styles));
    }

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o644);
    let mut add = |name: &str, content: String| -> Result<()> {
        zip.start_file(name, options)
            .and_then(|()| zip.write_all(content.as_bytes()).map_err(Into::into))
            .map_err(|e| Error::internal(format!("the workbook could not be written: {e}")))
    };

    add("[Content_Types].xml", content_types(workbook.sheets.len()))?;
    add("_rels/.rels", root_rels())?;
    add("xl/workbook.xml", workbook_xml(&workbook.sheets))?;
    add(
        "xl/_rels/workbook.xml.rels",
        workbook_rels(workbook.sheets.len()),
    )?;
    for (index, part) in sheet_parts.iter().enumerate() {
        add(
            &format!("xl/worksheets/sheet{}.xml", index + 1),
            part.clone(),
        )?;
    }
    add("xl/styles.xml", styles.xml())?;
    add("xl/sharedStrings.xml", strings.xml())?;

    let cursor = zip
        .finish()
        .map_err(|e| Error::internal(format!("the workbook could not be written: {e}")))?;
    Ok(cursor.into_inner())
}

#[derive(Default)]
struct Strings {
    list: Vec<String>,
    index: HashMap<String, usize>,
    /// How many cells use a string: the `count` of the table.
    uses: usize,
}

impl Strings {
    fn id(&mut self, text: &str) -> usize {
        self.uses += 1;
        if let Some(id) = self.index.get(text) {
            return *id;
        }
        let id = self.list.len();
        self.list.push(text.to_string());
        self.index.insert(text.to_string(), id);
        id
    }

    fn xml(&self) -> String {
        let mut out = String::with_capacity(64 + self.list.len() * 24);
        out.push_str(&format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<sst xmlns=\"{NS}\" count=\"{}\" uniqueCount=\"{}\">",
            self.uses,
            self.list.len()
        ));
        for text in &self.list {
            // `xml:space` keeps the spaces and line breaks of a cell as written.
            out.push_str(&format!(
                "<si><t xml:space=\"preserve\">{}</t></si>",
                escape(&clean(text))
            ));
        }
        out.push_str("</sst>");
        out
    }
}

/// Cell styles: each distinct combination of font, fill, border and number format
/// gets one `cellXfs` entry.
struct Styles {
    /// Custom number formats, in the order of their ids from `FIRST_CUSTOM_FORMAT`.
    formats: Vec<String>,
    xfs: Vec<Xf>,
    xf_index: HashMap<Xf, usize>,
}

impl Default for Styles {
    fn default() -> Self {
        Styles {
            formats: vec![DATE_FORMAT.to_string()],
            xfs: Vec::new(),
            xf_index: HashMap::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Xf {
    bold: bool,
    header: bool,
    /// A built-in format id, or a custom one from `FIRST_CUSTOM_FORMAT`.
    format: u32,
}

impl Styles {
    fn xf(&mut self, bold: bool, header: bool, format: &str) -> usize {
        let format = self.format_id(format);
        let key = Xf {
            bold,
            header,
            format,
        };
        if let Some(index) = self.xf_index.get(&key) {
            return *index;
        }
        let index = self.xfs.len() + 1;
        self.xfs.push(key);
        self.xf_index.insert(key, index);
        index
    }

    fn format_id(&mut self, code: &str) -> u32 {
        match code {
            "General" => 0,
            "0" => 1,
            "0.00" => 2,
            "#,##0" => 3,
            "#,##0.00" => 4,
            "0%" => 9,
            "0.00%" => 10,
            custom => {
                let position = match self.formats.iter().position(|c| c == custom) {
                    Some(position) => position,
                    None => {
                        self.formats.push(custom.to_string());
                        self.formats.len() - 1
                    }
                };
                FIRST_CUSTOM_FORMAT + position as u32
            }
        }
    }

    fn xml(&self) -> String {
        let mut out =
            String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
        out.push_str(&format!("<styleSheet xmlns=\"{NS}\">"));
        out.push_str(&format!("<numFmts count=\"{}\">", self.formats.len()));
        for (position, code) in self.formats.iter().enumerate() {
            out.push_str(&format!(
                "<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>",
                FIRST_CUSTOM_FORMAT + position as u32,
                escape(code)
            ));
        }
        out.push_str("</numFmts>");
        out.push_str(&format!(
            "<fonts count=\"2\"><font><sz val=\"11\"/><name val=\"{FONT}\"/><family val=\"2\"/></font>\
<font><b/><sz val=\"11\"/><name val=\"{FONT}\"/><family val=\"2\"/></font></fonts>"
        ));
        out.push_str(&format!(
            "<fills count=\"3\"><fill><patternFill patternType=\"none\"/></fill>\
<fill><patternFill patternType=\"gray125\"/></fill>\
<fill><patternFill patternType=\"solid\"><fgColor rgb=\"{HEADER_FILL}\"/><bgColor indexed=\"64\"/></patternFill></fill></fills>"
        ));
        out.push_str(
            "<borders count=\"2\"><border><left/><right/><top/><bottom/><diagonal/></border>\
<border><left/><right/><top/><bottom style=\"thin\"><color rgb=\"FFE9E9E7\"/></bottom><diagonal/></border></borders>",
        );
        out.push_str("<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>");
        out.push_str(&format!("<cellXfs count=\"{}\">", self.xfs.len() + 1));
        out.push_str("<xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>");
        for xf in &self.xfs {
            let (font, fill, border) = if xf.header {
                (if xf.bold { 1 } else { 0 }, 2, 1)
            } else {
                (if xf.bold { 1 } else { 0 }, 0, 0)
            };
            out.push_str(&format!(
                "<xf numFmtId=\"{}\" fontId=\"{font}\" fillId=\"{fill}\" borderId=\"{border}\" xfId=\"0\" applyNumberFormat=\"1\" applyFont=\"1\" applyFill=\"1\" applyBorder=\"1\"/>",
                xf.format
            ));
        }
        out.push_str("</cellXfs>");
        out.push_str("<cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles>");
        out.push_str("<dxfs count=\"0\"/><tableStyles count=\"0\" defaultTableStyle=\"TableStyleMedium2\" defaultPivotStyle=\"PivotStyleLight16\"/>");
        out.push_str("</styleSheet>");
        out
    }
}

/// The SpreadsheetML of one sheet.
fn sheet_xml(sheet: &Sheet, strings: &mut Strings, styles: &mut Styles) -> String {
    let columns = sheet.rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let rows = sheet.rows.len().max(1);
    let mut out = String::with_capacity(256 + sheet.rows.len() * 64);
    out.push_str(&format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"{NS}\" xmlns:r=\"{NS_REL}\">"
    ));
    out.push_str(&format!(
        "<dimension ref=\"A1:{}\"/>",
        cell_ref(columns - 1, rows - 1)
    ));
    out.push_str("<sheetViews><sheetView workbookViewId=\"0\"");
    if sheet.freeze_header && !sheet.rows.is_empty() {
        out.push_str(
            "><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/>",
        );
        out.push_str("<selection pane=\"bottomLeft\" activeCell=\"A2\" sqref=\"A2\"/></sheetView></sheetViews>");
    } else {
        out.push_str("/></sheetViews>");
    }
    out.push_str("<sheetFormatPr defaultRowHeight=\"15\"/>");
    if !sheet.columns.is_empty() {
        out.push_str("<cols>");
        for (index, width) in sheet.columns.iter().enumerate() {
            let column = index + 1;
            out.push_str(&format!(
                "<col min=\"{column}\" max=\"{column}\" width=\"{width}\" customWidth=\"1\"/>"
            ));
        }
        out.push_str("</cols>");
    }
    out.push_str("<sheetData>");
    for (row_index, row) in sheet.rows.iter().enumerate() {
        let header = sheet.bold_header && row_index == 0;
        out.push_str(&format!("<row r=\"{}\">", row_index + 1));
        for (column, cell) in row.iter().enumerate() {
            let reference = cell_ref(column, row_index);
            let style = cell_style(cell, sheet, header, styles);
            let style_attr = if style == 0 {
                String::new()
            } else {
                format!(" s=\"{style}\"")
            };
            match &cell.value {
                CellValue::Empty => {
                    if style != 0 {
                        out.push_str(&format!("<c r=\"{reference}\"{style_attr}/>"));
                    }
                }
                CellValue::Number(number) => out.push_str(&format!(
                    "<c r=\"{reference}\"{style_attr}><v>{}</v></c>",
                    number_text(*number)
                )),
                CellValue::Bool(flag) => out.push_str(&format!(
                    "<c r=\"{reference}\"{style_attr} t=\"b\"><v>{}</v></c>",
                    u8::from(*flag)
                )),
                CellValue::Date(date) => out.push_str(&format!(
                    "<c r=\"{reference}\"{style_attr}><v>{}</v></c>",
                    serial_of(*date)
                )),
                CellValue::Text(text) => {
                    let id = strings.id(text);
                    out.push_str(&format!(
                        "<c r=\"{reference}\"{style_attr} t=\"s\"><v>{id}</v></c>"
                    ));
                }
                CellValue::Formula(body) => out.push_str(&format!(
                    "<c r=\"{reference}\"{style_attr}><f>{}</f></c>",
                    escape(body)
                )),
            }
        }
        out.push_str("</row>");
    }
    out.push_str("</sheetData>");
    out.push_str("<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/>");
    out.push_str("</worksheet>");
    out
}

fn cell_style(cell: &Cell, sheet: &Sheet, header: bool, styles: &mut Styles) -> usize {
    let date = matches!(cell.value, CellValue::Date(_));
    let numeric = matches!(cell.value, CellValue::Number(_) | CellValue::Formula(_));
    let format = match (&cell.format, numeric, date) {
        (Some(format), _, _) => format.as_str(),
        (None, _, true) => DATE_FORMAT,
        (None, true, false) => sheet.number_format.as_deref().unwrap_or("General"),
        (None, false, false) => "General",
    };
    let bold = header && sheet.bold_header;
    if !header && format == "General" {
        return 0;
    }
    styles.xf(bold, header, format)
}

fn workbook_xml(sheets: &[Sheet]) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    out.push_str(&format!("<workbook xmlns=\"{NS}\" xmlns:r=\"{NS_REL}\">"));
    out.push_str("<bookViews><workbookView xWindow=\"0\" yWindow=\"0\" windowWidth=\"20000\" windowHeight=\"12000\"/></bookViews><sheets>");
    for (index, sheet) in sheets.iter().enumerate() {
        out.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{}\" r:id=\"rId{}\"/>",
            escape(&sheet.name),
            index + 1,
            index + 1
        ));
    }
    out.push_str("</sheets><calcPr calcId=\"191029\" fullCalcOnLoad=\"1\"/></workbook>");
    out
}

fn workbook_rels(sheets: usize) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    for index in 0..sheets {
        out.push_str(&format!(
            "<Relationship Id=\"rId{}\" Type=\"{NS_REL}/worksheet\" Target=\"worksheets/sheet{}.xml\"/>",
            index + 1,
            index + 1
        ));
    }
    out.push_str(&format!(
        "<Relationship Id=\"rId{}\" Type=\"{NS_REL}/styles\" Target=\"styles.xml\"/>",
        sheets + 1
    ));
    out.push_str(&format!(
        "<Relationship Id=\"rId{}\" Type=\"{NS_REL}/sharedStrings\" Target=\"sharedStrings.xml\"/>",
        sheets + 2
    ));
    out.push_str("</Relationships>");
    out
}

fn root_rels() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{NS_REL}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
    )
}

fn content_types(sheets: usize) -> String {
    const SHEET: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>\
<Override PartName=\"/xl/sharedStrings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml\"/>",
    );
    for index in 0..sheets {
        out.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{}.xml\" ContentType=\"{SHEET}\"/>",
            index + 1
        ));
    }
    out.push_str("</Types>");
    out
}

/// `A1`, `AB12`: the reference of a zero-based column and row.
fn cell_ref(column: usize, row: usize) -> String {
    let mut letters = Vec::new();
    let mut n = column + 1;
    while n > 0 {
        let rest = (n - 1) % 26;
        letters.push(b'A' + rest as u8);
        n = (n - 1) / 26;
    }
    letters.reverse();
    format!("{}{}", String::from_utf8_lossy(&letters), row + 1)
}

/// Excel's serial day number of a date (1900 system).
fn serial_of(date: NaiveDate) -> i64 {
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 30).expect("a valid date");
    (date - epoch).num_days()
}

fn number_text(number: f64) -> String {
    // Whole numbers without a trailing `.0`, everything else at full precision.
    if number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

/// Characters XML cannot carry are dropped.
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| {
            matches!(c, '\t' | '\n' | '\r') || (*c >= ' ' && *c != '\u{FFFE}' && *c != '\u{FFFF}')
        })
        .collect()
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_references_run_past_z() {
        assert_eq!(cell_ref(0, 0), "A1");
        assert_eq!(cell_ref(25, 9), "Z10");
        assert_eq!(cell_ref(26, 0), "AA1");
        assert_eq!(cell_ref(701, 0), "ZZ1");
        assert_eq!(cell_ref(702, 0), "AAA1");
    }

    #[test]
    fn dates_are_serial_days_and_whole_numbers_have_no_decimals() {
        assert_eq!(serial_of(NaiveDate::from_ymd_opt(1900, 1, 1).unwrap()), 2);
        // 2026-01-01 is serial 46023; December 6 is the 340th day of the year.
        assert_eq!(
            serial_of(NaiveDate::from_ymd_opt(2026, 12, 6).unwrap()),
            46362
        );
        assert_eq!(number_text(1200.0), "1200");
        assert_eq!(number_text(-0.5), "-0.5");
    }

    #[test]
    fn escaping_covers_formulas_and_names() {
        assert_eq!(escape("\"a\" & <b>"), "&quot;a&quot; &amp; &lt;b&gt;");
        assert_eq!(clean("a\u{1}b\tc"), "ab\tc");
    }
}
