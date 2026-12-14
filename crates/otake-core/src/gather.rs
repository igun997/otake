//! One kind of row gathered from many minutes into a single table: the decisions, the action
//! items, the risks or the requirements of every meeting in a folder, each row beside the
//! minutes it comes from.
//!
//! The rows are copied as they stand. A list of four hundred rows is whole and the same every
//! time, which a model asked to copy them does not promise.

use std::collections::BTreeMap;

use crate::kind::Kind;
use crate::session::Session;
use crate::{paths, Result};

/// What is gathered. Otake's minutes number the rows of these parts (D-01, A-01, R-01, RQ-01),
/// and the number tells the part in any language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Decisions,
    ActionItems,
    Risks,
    Requirements,
}

impl Part {
    /// The names a caller gives, in the order they are offered.
    pub const NAMES: [&'static str; 4] = ["decisions", "action_items", "risks", "requirements"];

    pub fn named(name: &str) -> Option<Part> {
        Some(match name {
            "decisions" => Part::Decisions,
            "action_items" => Part::ActionItems,
            "risks" => Part::Risks,
            "requirements" => Part::Requirements,
            _ => return None,
        })
    }

    /// The part in a sentence.
    pub fn words(self) -> &'static str {
        match self {
            Part::Decisions => "decisions",
            Part::ActionItems => "action items",
            Part::Risks => "risks",
            Part::Requirements => "requirements",
        }
    }

    /// What the number of a row of this part begins with.
    fn mark(self) -> &'static str {
        match self {
            Part::Decisions => "D-",
            Part::ActionItems => "A-",
            Part::Risks => "R-",
            Part::Requirements => "RQ-",
        }
    }

    fn numbers(self, cell: &str) -> bool {
        cell.strip_prefix(self.mark())
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
    }
}

/// What a gathering found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gathered {
    /// The note: a title, the table, and the minutes the rows come from.
    pub markdown: String,
    pub rows: usize,
    /// Minutes that gave rows.
    pub minutes: usize,
    /// Minutes in the folder that have no table of this part.
    pub without: Vec<String>,
}

/// The cells of one table row, as written.
fn cells(row: &str) -> Vec<&str> {
    let row = row.trim();
    let row = row.strip_prefix('|').unwrap_or(row);
    let row = row.strip_suffix('|').unwrap_or(row);
    let mut cells = Vec::new();
    let (mut start, mut escaped) = (0, false);
    for (at, c) in row.char_indices() {
        match c {
            '|' if !escaped => {
                cells.push(row[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
        escaped = c == '\\' && !escaped;
    }
    cells.push(row[start..].trim());
    cells
}

/// The table of `part` in the text of one minutes: its header row and its body rows.
fn table_of(text: &str, part: Part) -> Option<(&str, Vec<&str>)> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut at = 0;
    while at < lines.len() {
        if !lines[at].starts_with('|') {
            at += 1;
            continue;
        }
        let end = lines[at..]
            .iter()
            .position(|line| !line.starts_with('|'))
            .map_or(lines.len(), |length| at + length);
        // A header row, then the delimiter row, then the body rows.
        if end - at > 2 {
            let body = &lines[at + 2..end];
            if body
                .iter()
                .any(|row| cells(row).first().is_some_and(|cell| part.numbers(cell)))
            {
                return Some((lines[at], body.to_vec()));
            }
        }
        at = end;
    }
    None
}

/// What a set of minutes is called in the table: its file name without the ending Otake gives.
fn called(path: &str) -> &str {
    let stem = paths::stem(paths::name(path));
    stem.strip_suffix(" - Minutes").unwrap_or(stem)
}

impl Session {
    /// The rows of `part` from every minutes under `folder` (the whole workspace when it is
    /// empty), oldest meeting first, as a note titled `title`.
    pub fn gather(&self, part: Part, folder: &str, title: &str) -> Result<Gathered> {
        let index = self.index();
        let under = format!("{folder}/");
        let mut minutes: Vec<(&str, &str)> = index
            .entries()
            .iter()
            .filter(|entry| entry.kind == Kind::Note)
            .filter(|entry| folder.is_empty() || entry.path.starts_with(&under))
            .filter_map(|entry| {
                let note = index.note(&entry.path)?;
                (note.properties.get("type").map(String::as_str) == Some("minutes")).then(|| {
                    let date = note.properties.get("date").map_or("", String::as_str);
                    (date, entry.path.as_str())
                })
            })
            .collect();
        minutes.sort_unstable();

        // One table for each width: minutes written by a company's own example may have
        // other columns than Otake's.
        let mut tables: BTreeMap<usize, (Vec<String>, Vec<String>)> = BTreeMap::new();
        let (mut from, mut without, mut rows) = (Vec::new(), Vec::new(), 0);
        for (_, path) in minutes {
            let text = self.workspace().read_text(path)?;
            let Some((header, body)) = table_of(&text, part) else {
                without.push(path.to_owned());
                continue;
            };
            let header = cells(header);
            let (_, lines) = tables.entry(header.len()).or_insert_with(|| {
                let head = header.iter().map(|cell| (*cell).to_owned()).collect();
                (head, Vec::new())
            });
            for row in &body {
                lines.push(format!("| {} | {} |", called(path), cells(row).join(" | ")));
            }
            rows += body.len();
            from.push(path);
        }

        let mut markdown = format!("# {title}\n");
        for (header, lines) in tables.values() {
            markdown.push_str(&format!(
                "\n| Minutes | {} |\n|{}\n{}\n",
                header.join(" | "),
                " --- |".repeat(header.len() + 1),
                lines.join("\n")
            ));
        }
        if !from.is_empty() {
            markdown.push_str("\n## Minutes\n\n");
            for path in &from {
                markdown.push_str(&format!("- [[{path}|{}]]\n", called(path)));
            }
        }
        Ok(Gathered {
            markdown,
            rows,
            minutes: from.len(),
            without,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTES: &str = "# Notulen\n\n## 5. Keputusan\n\n\
| No | Keputusan | Oleh |\n|---|---|---|\n| D-01 | PO wajib disetujui | Purchasing |\n| D-02 | Harga \\| kurs dicatat | Finance |\n\n\
## 7. Risiko\n\n| No | Risiko |\n|---|---|\n| R-01 | Data belum bersih |\n\n\
## 9. Kebutuhan\n\n| No | Kebutuhan | Jawaban |\n|---|---|---|\n| RQ-01 | Cetak PO | Perlu custom |\n";

    #[test]
    fn the_number_of_a_row_tells_the_table_it_belongs_to() {
        let (header, body) = table_of(MINUTES, Part::Requirements).unwrap();
        assert_eq!(cells(header), ["No", "Kebutuhan", "Jawaban"]);
        assert_eq!(body, ["| RQ-01 | Cetak PO | Perlu custom |"]);
        // R-01 is a risk, not a requirement, and a part the minutes lack gives nothing.
        let (_, risks) = table_of(MINUTES, Part::Risks).unwrap();
        assert_eq!(risks, ["| R-01 | Data belum bersih |"]);
        assert_eq!(table_of(MINUTES, Part::ActionItems), None);
        // A bar written as text stays inside its cell.
        let (_, decisions) = table_of(MINUTES, Part::Decisions).unwrap();
        assert_eq!(
            cells(decisions[1]),
            ["D-02", "Harga \\| kurs dicatat", "Finance"]
        );
    }
}
