//! Workbooks: the spec an agent or the UI sends (sheets of cells, a cell being a
//! number, a boolean, a date, text, or a formula string starting with `=`), and
//! the tables of a note, one sheet each.

use chrono::NaiveDate;
use serde_json::{Map, Value};

use super::model::{Block, Document, Inlines, Table};
use crate::{Error, Result};

/// Excel's limit for a sheet name.
const SHEET_NAME_MAX: usize = 31;
const FORMULA_MAX: usize = 8192;

#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    Empty,
    Number(f64),
    Bool(bool),
    Text(String),
    Date(NaiveDate),
    /// The formula without its leading `=`.
    Formula(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub value: CellValue,
    /// An Excel number format for this cell, overriding the sheet's.
    pub format: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub name: String,
    /// Column widths in characters; the columns not listed keep Excel's default.
    pub columns: Vec<f64>,
    pub rows: Vec<Vec<Cell>>,
    /// The first row is a header: bold, with a rule under it.
    pub bold_header: bool,
    /// The first row stays in view when the sheet scrolls.
    pub freeze_header: bool,
    /// Number format of numbers and formulas that have none of their own.
    pub number_format: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Workbook {
    pub sheets: Vec<Sheet>,
}

impl Cell {
    fn of(value: CellValue) -> Cell {
        Cell {
            value,
            format: None,
        }
    }
}

impl Workbook {
    /// A workbook from the `sheets` array of a spec.
    pub fn from_sheets(value: &Value) -> Result<Workbook> {
        let sheets = value
            .as_array()
            .ok_or_else(|| Error::invalid("sheets must be an array of sheets"))?;
        if sheets.is_empty() {
            return Err(Error::invalid("a workbook needs at least one sheet"));
        }
        let mut seen: Vec<String> = Vec::new();
        let mut out = Vec::with_capacity(sheets.len());
        for (index, sheet) in sheets.iter().enumerate() {
            let sheet =
                sheet_of(sheet).map_err(|e| Error::invalid(format!("sheet {}: {e}", index + 1)))?;
            let key = sheet.name.to_lowercase();
            if seen.contains(&key) {
                return Err(Error::invalid(format!(
                    "two sheets are named {}: sheet names must be unique",
                    sheet.name
                )));
            }
            seen.push(key);
            out.push(sheet);
        }
        Ok(Workbook { sheets: out })
    }
}

fn sheet_of(value: &Value) -> Result<Sheet> {
    let object = value
        .as_object()
        .ok_or_else(|| Error::invalid("a sheet is an object"))?;
    check_keys(
        object,
        &[
            "name",
            "columns",
            "rows",
            "bold_header",
            "freeze_header",
            "number_format",
        ],
    )?;
    let name = checked_sheet_name(
        object
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::invalid("name is required, as text"))?,
    )?;
    let columns = match object.get("columns") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(widths)) => widths
            .iter()
            .map(|width| {
                width
                    .as_f64()
                    .filter(|w| w.is_finite() && *w > 0.0 && *w <= 255.0)
                    .ok_or_else(|| Error::invalid("column widths are numbers from 0 to 255"))
            })
            .collect::<Result<_>>()?,
        Some(_) => return Err(Error::invalid("columns is an array of widths")),
    };
    let rows = match object.get("rows") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(rows)) => rows
            .iter()
            .map(|row| {
                row.as_array()
                    .ok_or_else(|| Error::invalid("each row is an array of cells"))?
                    .iter()
                    .map(cell_of)
                    .collect::<Result<Vec<Cell>>>()
            })
            .collect::<Result<_>>()?,
        Some(_) => return Err(Error::invalid("rows is an array of rows")),
    };
    let flag = |key: &str, default: bool| -> Result<bool> {
        match object.get(key) {
            None | Some(Value::Null) => Ok(default),
            Some(Value::Bool(flag)) => Ok(*flag),
            Some(_) => Err(Error::invalid(format!("{key} must be true or false"))),
        }
    };
    let number_format = match object.get("number_format") {
        None | Some(Value::Null) => None,
        Some(Value::String(code)) => Some(checked_format(code)?),
        Some(_) => return Err(Error::invalid("number_format is text")),
    };
    Ok(Sheet {
        name,
        columns,
        rows,
        bold_header: flag("bold_header", true)?,
        freeze_header: flag("freeze_header", true)?,
        number_format,
    })
}

fn check_keys(object: &Map<String, Value>, allowed: &[&str]) -> Result<()> {
    match object.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) => Err(Error::invalid(format!("unknown key `{key}`"))),
        None => Ok(()),
    }
}

/// One cell of a spec: a plain JSON value, or an object with `date`, `formula`,
/// `number` or `text`, and optionally a `format`.
fn cell_of(value: &Value) -> Result<Cell> {
    Ok(match value {
        Value::Null => Cell::of(CellValue::Empty),
        Value::Bool(flag) => Cell::of(CellValue::Bool(*flag)),
        Value::Number(_) => Cell::of(CellValue::Number(number_of(value)?)),
        Value::String(text) if text.is_empty() => Cell::of(CellValue::Empty),
        Value::String(text) if text.starts_with('=') => {
            Cell::of(CellValue::Formula(checked_formula(text)?))
        }
        Value::String(text) => Cell::of(CellValue::Text(text.clone())),
        Value::Object(object) => {
            check_keys(object, &["date", "formula", "number", "text", "format"])?;
            let format = match object.get("format") {
                None | Some(Value::Null) => None,
                Some(Value::String(code)) => Some(checked_format(code)?),
                Some(_) => return Err(Error::invalid("format is text")),
            };
            let value =
                if let Some(date) = object.get("date") {
                    let text = date
                        .as_str()
                        .ok_or_else(|| Error::invalid("date is text as YYYY-MM-DD"))?;
                    CellValue::Date(NaiveDate::parse_from_str(text, "%Y-%m-%d").map_err(|_| {
                        Error::invalid(format!("{text} is not a date as YYYY-MM-DD"))
                    })?)
                } else if let Some(formula) = object.get("formula") {
                    let text = formula
                        .as_str()
                        .filter(|text| text.starts_with('='))
                        .ok_or_else(|| Error::invalid("formula is text starting with `=`"))?;
                    CellValue::Formula(checked_formula(text)?)
                } else if let Some(number) = object.get("number") {
                    CellValue::Number(number_of(number)?)
                } else if let Some(text) = object.get("text") {
                    CellValue::Text(
                        text.as_str()
                            .ok_or_else(|| Error::invalid("text is text"))?
                            .to_string(),
                    )
                } else {
                    return Err(Error::invalid(
                        "a cell object needs one of date, formula, number or text",
                    ));
                };
            Cell { value, format }
        }
        Value::Array(_) => return Err(Error::invalid("a cell is a value, not an array")),
    })
}

fn number_of(value: &Value) -> Result<f64> {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| Error::invalid("a number must be finite"))
}

/// The formula body of `text` (without `=`), when its brackets and quotes balance.
fn checked_formula(text: &str) -> Result<String> {
    let body = &text[1..];
    if body.trim().is_empty() {
        return Err(Error::invalid("a formula needs an expression after `=`"));
    }
    if body.chars().count() > FORMULA_MAX {
        return Err(Error::invalid("a formula is longer than 8192 characters"));
    }
    let mut depth: i64 = 0;
    let mut quoted = false;
    for ch in body.chars() {
        match ch {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => {
                depth -= 1;
                if depth < 0 {
                    break;
                }
            }
            _ => {}
        }
    }
    if depth != 0 || quoted {
        return Err(Error::invalid(format!(
            "the formula {text} has unbalanced brackets or quotes"
        )));
    }
    Ok(body.to_string())
}

fn checked_format(code: &str) -> Result<String> {
    if code.trim().is_empty() || code.chars().any(char::is_control) {
        return Err(Error::invalid("a number format is a non-empty text"));
    }
    Ok(code.to_string())
}

fn checked_sheet_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::invalid("a sheet name cannot be empty"));
    }
    if name.chars().count() > SHEET_NAME_MAX {
        return Err(Error::invalid(format!(
            "the sheet name {name} is longer than {SHEET_NAME_MAX} characters"
        )));
    }
    if name.contains(['[', ']', ':', '*', '?', '/', '\\'])
        || name.starts_with('\'')
        || name.ends_with('\'')
    {
        return Err(Error::invalid(format!(
            "the sheet name {name} has a character Excel does not allow: []:*?/\\ or a quote at its edge"
        )));
    }
    Ok(name.to_string())
}

/// The tables of a note as a workbook, one sheet each, named after the nearest heading
/// above them. `None` when the note has no table.
pub fn tables_of(doc: &Document) -> Option<Workbook> {
    let mut found = Tables::default();
    found.blocks(&doc.blocks);
    if found.sheets.is_empty() {
        None
    } else {
        Some(Workbook {
            sheets: found.sheets,
        })
    }
}

#[derive(Default)]
struct Tables {
    heading: Option<String>,
    count: usize,
    sheets: Vec<Sheet>,
}

impl Tables {
    fn blocks(&mut self, blocks: &[Block]) {
        for block in blocks {
            match block {
                Block::Heading { content, .. } => {
                    let text = super::model::plain_text(content);
                    if !text.trim().is_empty() {
                        self.heading = Some(text);
                    }
                }
                Block::List { items, .. } => {
                    for item in items {
                        self.blocks(&item.blocks);
                    }
                }
                Block::Quote(inner) => self.blocks(inner),
                Block::Table(table) => self.table(table),
                _ => {}
            }
        }
    }

    fn table(&mut self, table: &Table) {
        self.count += 1;
        let name = unique_name(
            &self.sheets,
            self.heading.as_deref().unwrap_or("Table"),
            self.count,
        );
        let mut rows = Vec::with_capacity(table.rows.len() + 1);
        if !table.header.is_empty() {
            rows.push(
                table
                    .header
                    .iter()
                    .map(|cell| Cell::of(CellValue::Text(super::model::plain_text(cell))))
                    .collect(),
            );
        }
        for row in &table.rows {
            rows.push(row.iter().map(cell_from_text).collect());
        }
        let columns = column_widths(&rows);
        self.sheets.push(Sheet {
            name,
            columns,
            rows,
            bold_header: true,
            freeze_header: true,
            number_format: None,
        });
    }
}

/// A cell of a note's table. A formula is kept as a formula, a number as a number;
/// everything else, text, and a formula that does not parse, stays text.
fn cell_from_text(cell: &Inlines) -> Cell {
    let text = super::model::plain_text(cell);
    let trimmed = text.trim();
    let value = if trimmed.is_empty() {
        CellValue::Empty
    } else if trimmed.starts_with('=') {
        match checked_formula(trimmed) {
            Ok(body) => CellValue::Formula(body),
            Err(_) => CellValue::Text(text.clone()),
        }
    } else if let Some(number) = number_text(trimmed) {
        CellValue::Number(number)
    } else {
        CellValue::Text(text.clone())
    };
    Cell::of(value)
}

/// `12`, `-3.5`, `1,234.50`: numbers as people write them. Leading zeros keep a
/// value as text (a code, not a quantity).
fn number_text(text: &str) -> Option<f64> {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = match unsigned.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (unsigned, None),
    };
    if whole.is_empty()
        || fraction.is_some_and(|f| f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let grouped = whole.contains(',');
    if grouped {
        let mut groups = whole.split(',');
        let first = groups.next()?;
        if first.is_empty() || first.len() > 3 || !first.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        if !groups.all(|g| g.len() == 3 && g.bytes().all(|b| b.is_ascii_digit())) {
            return None;
        }
    } else if !whole.bytes().all(|b| b.is_ascii_digit())
        || (whole.len() > 1 && whole.starts_with('0'))
    {
        return None;
    }
    let plain: String = whole.chars().filter(|c| *c != ',').collect();
    let number: f64 = match fraction {
        Some(fraction) => format!("{plain}.{fraction}").parse().ok()?,
        None => plain.parse().ok()?,
    };
    Some(if text.starts_with('-') {
        -number
    } else {
        number
    })
}

fn column_widths(rows: &[Vec<Cell>]) -> Vec<f64> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    (0..columns)
        .map(|column| {
            let longest = rows
                .iter()
                .filter_map(|row| row.get(column))
                .map(|cell| match &cell.value {
                    CellValue::Text(text) => text.chars().count(),
                    CellValue::Number(_) | CellValue::Formula(_) => 12,
                    _ => 4,
                })
                .max()
                .unwrap_or(4);
            (longest as f64 + 2.0).clamp(8.0, 50.0)
        })
        .collect()
}

/// A sheet name from a heading: Excel's forbidden characters become spaces, the name
/// is cut to the limit, and a repeat gets a number.
fn unique_name(existing: &[Sheet], heading: &str, count: usize) -> String {
    let cleaned: String = heading
        .chars()
        .map(|c| if "[]:*?/\\".contains(c) { ' ' } else { c })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned = cleaned.trim_matches('\'').trim();
    let base = if cleaned.is_empty() {
        format!("Table {count}")
    } else {
        cleaned.to_string()
    };
    let taken = |name: &str| {
        existing
            .iter()
            .any(|sheet| sheet.name.eq_ignore_ascii_case(name))
    };
    let fit = |text: &str| text.chars().take(SHEET_NAME_MAX).collect::<String>();
    let first = fit(&base);
    if !taken(&first) {
        return first;
    }
    (2..)
        .map(|n| {
            let suffix = format!(" {n}");
            let stem: String = base
                .chars()
                .take(SHEET_NAME_MAX - suffix.chars().count())
                .collect();
            format!("{stem}{suffix}")
        })
        .find(|candidate| !taken(candidate))
        .unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn spec_cells_are_typed() {
        let workbook = Workbook::from_sheets(&json!([{
            "name": "Budget",
            "columns": [24, 12],
            "number_format": "#,##0",
            "rows": [
                ["Item", "Amount"],
                ["Rent", 1200],
                ["Paid", true],
                [{"date": "2026-12-06"}, {"formula": "=SUM(B2:B2)", "format": "0.00"}],
                ["=B2", null],
            ]
        }]))
        .expect("a valid workbook");
        let sheet = &workbook.sheets[0];
        assert_eq!(sheet.columns, [24.0, 12.0]);
        assert!(sheet.bold_header && sheet.freeze_header);
        assert_eq!(sheet.rows[1][1].value, CellValue::Number(1200.0));
        assert_eq!(sheet.rows[2][1].value, CellValue::Bool(true));
        assert_eq!(
            sheet.rows[3][0].value,
            CellValue::Date(NaiveDate::from_ymd_opt(2026, 12, 6).unwrap())
        );
        assert_eq!(
            sheet.rows[3][1].value,
            CellValue::Formula("SUM(B2:B2)".into())
        );
        assert_eq!(sheet.rows[3][1].format.as_deref(), Some("0.00"));
        assert_eq!(sheet.rows[4][0].value, CellValue::Formula("B2".into()));
        assert_eq!(sheet.rows[4][1].value, CellValue::Empty);
    }

    #[test]
    fn invalid_specs_say_what_is_wrong() {
        let bad = [
            json!([]),
            json!("Budget"),
            json!([{"rows": []}]),
            json!([{"name": "a/b", "rows": []}]),
            json!([{"name": "Same", "rows": []}, {"name": "same", "rows": []}]),
            json!([{"name": "A", "rows": [["=SUM(B1"]]}]),
            json!([{"name": "A", "rows": [["="]]}]),
            json!([{"name": "A", "rows": [[{"date": "06/12/2026"}]]}]),
            json!([{"name": "A", "rows": [[{"formula": "SUM(1)"}]]}]),
            json!([{"name": "A", "rows": [[{"unknown": 1}]]}]),
            json!([{"name": "A", "rows": [], "extra": true}]),
        ];
        for spec in bad {
            assert!(Workbook::from_sheets(&spec).is_err(), "{spec}");
        }
    }

    #[test]
    fn numbers_in_note_tables_are_recognised_and_codes_are_not() {
        assert_eq!(number_text("1,234.50"), Some(1234.5));
        assert_eq!(number_text("-3"), Some(-3.0));
        assert_eq!(number_text("0"), Some(0.0));
        assert_eq!(number_text("007"), None);
        assert_eq!(number_text("1,23"), None);
        assert_eq!(number_text("2026-12-06"), None);
        assert_eq!(number_text("12%"), None);
        assert_eq!(number_text("."), None);
    }

    #[test]
    fn sheet_names_from_headings_are_valid_and_unique() {
        let long = "x".repeat(40);
        let first = unique_name(&[], &format!("Q1: sales/costs {long}"), 1);
        assert_eq!(first.chars().count(), SHEET_NAME_MAX);
        assert!(!first.contains(':') && !first.contains('/'));
        let sheet = Sheet {
            name: "Items".into(),
            columns: vec![],
            rows: vec![],
            bold_header: true,
            freeze_header: true,
            number_format: None,
        };
        assert_eq!(
            unique_name(std::slice::from_ref(&sheet), "items", 2),
            "items 2"
        );
        assert_eq!(unique_name(&[], "", 3), "Table 3");
    }
}
