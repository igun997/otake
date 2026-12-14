//! What the agent hands back, as data: text, figures, bars, a table and the
//! files an answer rests on. The model's output is checked here before it is
//! kept, against the limits the clients draw by.

use otake_core::kind::Kind;
use otake_core::paths;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Blocks one answer may hold.
pub const MAX_BLOCKS: usize = 12;
pub const TEXT_MAX: usize = 4000;
const TITLE_MAX: usize = 160;
const LABEL_MAX: usize = 80;
const VALUE_MAX: usize = 60;
const NOTE_MAX: usize = 160;
const CELL_MAX: usize = 300;
const STATS_MAX: usize = 4;
const BARS_MAX: usize = 8;
const COLUMNS_MAX: usize = 6;
const ROWS_MAX: usize = 30;
const SOURCES_MAX: usize = 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Figure {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bar {
    pub label: String,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub title: String,
    pub path: String,
}

/// One part of an answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Block {
    /// A paragraph of plain text.
    Text { text: String },
    /// One to four figures.
    Stats { items: Vec<Figure> },
    /// A title and at most eight rows of values.
    Bars { title: String, rows: Vec<Bar> },
    /// A title and a table of at most six columns and thirty rows.
    Table {
        title: String,
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    /// The files the answer rests on.
    Sources { items: Vec<Source> },
    /// A video, a picture or a sound of the workspace, played where it stands.
    Media { path: String },
}

/// Cut `text` to `max` characters, marking the cut.
pub fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn count(what: &str, found: usize, min: usize, max: usize) -> Result<(), String> {
    if found < min || found > max {
        return Err(format!("{what} needs {min} to {max} items, got {found}"));
    }
    Ok(())
}

/// Check what the model sent as `show`: the block list as the schema says it,
/// with each string cut to its limit and each path normalised.
pub fn parse(blocks: &Value) -> Result<Vec<Block>, String> {
    let list = blocks
        .as_array()
        .ok_or("`blocks` must be an array of blocks")?;
    count("the answer", list.len(), 1, MAX_BLOCKS)?;
    list.iter()
        .enumerate()
        .map(|(index, value)| {
            let block: Block = serde_json::from_value(value.clone())
                .map_err(|e| format!("block {}: {e}", index + 1))?;
            check(block).map_err(|e| format!("block {}: {e}", index + 1))
        })
        .collect()
}

fn check(block: Block) -> Result<Block, String> {
    Ok(match block {
        Block::Text { text } => {
            if text.trim().is_empty() {
                return Err("a text block is empty".into());
            }
            Block::Text {
                text: cut(text.trim(), TEXT_MAX),
            }
        }
        Block::Stats { items } => {
            count("stats", items.len(), 1, STATS_MAX)?;
            Block::Stats {
                items: items
                    .into_iter()
                    .map(|item| Figure {
                        label: cut(&item.label, LABEL_MAX),
                        value: cut(&item.value, VALUE_MAX),
                        note: item.note.map(|note| cut(&note, NOTE_MAX)),
                    })
                    .collect(),
            }
        }
        Block::Bars { title, rows } => {
            count("bars", rows.len(), 1, BARS_MAX)?;
            if let Some(bad) = rows
                .iter()
                .find(|row| !row.value.is_finite() || row.value < 0.0)
            {
                return Err(format!(
                    "the value of \"{}\" must be a number of zero or more",
                    cut(&bad.label, LABEL_MAX)
                ));
            }
            Block::Bars {
                title: cut(&title, TITLE_MAX),
                rows: rows
                    .into_iter()
                    .map(|row| Bar {
                        label: cut(&row.label, LABEL_MAX),
                        value: row.value,
                    })
                    .collect(),
            }
        }
        Block::Table {
            title,
            columns,
            rows,
        } => {
            count("a table", columns.len(), 1, COLUMNS_MAX)?;
            count("a table", rows.len(), 0, ROWS_MAX)?;
            if let Some(row) = rows.iter().find(|row| row.len() != columns.len()) {
                return Err(format!(
                    "a row has {} cells for {} columns",
                    row.len(),
                    columns.len()
                ));
            }
            Block::Table {
                title: cut(&title, TITLE_MAX),
                columns: columns.iter().map(|c| cut(c, LABEL_MAX)).collect(),
                rows: rows
                    .iter()
                    .map(|row| row.iter().map(|cell| cut(cell, CELL_MAX)).collect())
                    .collect(),
            }
        }
        Block::Sources { items } => {
            count("sources", items.len(), 0, SOURCES_MAX)?;
            Block::Sources {
                items: items
                    .into_iter()
                    .map(|item| {
                        let path = paths::normalize_entry(&item.path)
                            .map_err(|e| format!("a source path: {e}"))?;
                        Ok(Source {
                            title: cut(&item.title, TITLE_MAX),
                            path,
                        })
                    })
                    .collect::<Result<_, String>>()?,
            }
        }
        Block::Media { path } => {
            let path = paths::normalize_entry(&path).map_err(|e| format!("a media path: {e}"))?;
            if !matches!(Kind::of(&path), Kind::Video | Kind::Image | Kind::Audio) {
                return Err(format!(
                    "{path} is not a video, a picture or a sound: name it in a sources block"
                ));
            }
            Block::Media { path }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_valid_answer_is_kept_with_its_strings_cut() {
        let long = "x".repeat(TEXT_MAX + 500);
        let blocks = parse(&json!([
            {"type": "text", "text": long},
            {"type": "stats", "items": [{"label": "Notes", "value": "12"}]},
            {"type": "bars", "title": "Busy", "rows": [{"label": "Ops", "value": 3}]},
            {"type": "table", "title": "T", "columns": ["A", "B"], "rows": [["1", "2"]]},
            {"type": "sources", "items": [{"title": "Plan", "path": "Projects/Plan.md"}]},
        ]))
        .unwrap();
        assert_eq!(blocks.len(), 5);
        match &blocks[0] {
            Block::Text { text } => assert_eq!(text.chars().count(), TEXT_MAX),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_limits_refuse_what_the_clients_cannot_draw() {
        let figures: Vec<Value> = (0..5)
            .map(|_| json!({"label": "a", "value": "1"}))
            .collect();
        assert!(parse(&json!([{"type": "stats", "items": figures}])).is_err());
        let rows: Vec<Value> = (0..9)
            .map(|i| json!({"label": i.to_string(), "value": 1}))
            .collect();
        assert!(parse(&json!([{"type": "bars", "title": "x", "rows": rows}])).is_err());
        let columns: Vec<&str> = vec!["c"; 7];
        assert!(
            parse(&json!([{"type": "table", "title": "x", "columns": columns, "rows": []}]))
                .is_err()
        );
        let thirty_one: Vec<Value> = (0..31).map(|_| json!(["1"])).collect();
        assert!(parse(
            &json!([{"type": "table", "title": "x", "columns": ["c"], "rows": thirty_one}])
        )
        .is_err());
        let thirteen: Vec<Value> = (0..13)
            .map(|_| json!({"type": "text", "text": "t"}))
            .collect();
        assert!(parse(&Value::Array(thirteen)).is_err());
        assert!(parse(&json!([])).is_err());
    }

    #[test]
    fn malformed_blocks_say_which_one_is_wrong() {
        let error = parse(&json!([{"type": "text", "text": "ok"}, {"type": "chart"}])).unwrap_err();
        assert!(error.starts_with("block 2:"), "{error}");
        assert!(parse(
            &json!([{"type": "bars", "title": "t", "rows": [{"label": "a", "value": -1}]}])
        )
        .is_err());
        assert!(parse(
            &json!([{"type": "table", "title": "t", "columns": ["a", "b"], "rows": [["only one"]]}])
        )
        .is_err());
        assert!(
            parse(&json!([{"type": "sources", "items": [{"title": "x", "path": "../etc"}]}]))
                .is_err()
        );
        assert!(parse(&json!([{"type": "text", "text": "  "}])).is_err());
    }
}
