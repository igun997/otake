//! Wikilinks in the editor: the names they can point to, the completion that
//! follows `[[`, and what a click on one means.

use std::collections::{HashMap, HashSet};

use gpui_kit::component::input::{CompletionProvider, Rope, RopeExt};
use gpui_kit::{App, Entity, Task, Window};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    TextEdit,
};

use crate::api::{Entry, Kind};
use crate::paths;
use crate::workspace::Workspace;

/// The name each note and file is linked by: the shortest tail of its path
/// that no other file shares, as the web UI names them. In the order of
/// `entries`.
pub fn link_names(entries: &[Entry]) -> Vec<(String, String)> {
    let keyed: Vec<(&str, Vec<&str>)> = entries
        .iter()
        .filter(|entry| entry.kind != Kind::Folder)
        .map(|entry| {
            (
                entry.path.as_str(),
                paths::strip_md(&entry.path).split('/').collect(),
            )
        })
        .collect();
    let deepest = keyed
        .iter()
        .map(|(_, segments)| segments.len())
        .max()
        .unwrap_or(1);
    let mut names: HashMap<&str, String> = HashMap::new();
    let mut pending: HashSet<&str> = keyed.iter().map(|(path, _)| *path).collect();
    for depth in 1..=deepest {
        if pending.is_empty() {
            break;
        }
        let mut counts: HashMap<String, usize> = HashMap::new();
        for (_, segments) in &keyed {
            *counts
                .entry(tail(segments, depth).to_lowercase())
                .or_default() += 1;
        }
        for (path, segments) in &keyed {
            if !pending.contains(path) {
                continue;
            }
            let name = tail(segments, depth);
            if counts.get(&name.to_lowercase()) == Some(&1) || depth == segments.len() {
                names.insert(path, name);
                pending.remove(path);
            }
        }
    }
    entries
        .iter()
        .filter_map(|entry| {
            names
                .get(entry.path.as_str())
                .map(|name| (entry.path.clone(), name.clone()))
        })
        .collect()
}

/// The last `depth` segments of a path, joined with `/`.
fn tail(segments: &[&str], depth: usize) -> String {
    segments[segments.len().saturating_sub(depth)..].join("/")
}

/// The `[[` the cursor at `cursor` is in: where the name starts, and the
/// name typed so far. `None` outside a link or after a `]`, `|` or `#`.
pub fn open_link_query(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let before = text.get(..cursor)?;
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let line = &before[line_start..];
    let open = line.rfind("[[")?;
    let name = &line[open + 2..];
    if name.contains(['[', ']', '|', '#']) {
        return None;
    }
    Some((line_start + open + 2, name))
}

/// The target of the wikilink under `offset`: what is before its `|`, trimmed.
pub fn wikilink_at(text: &str, offset: usize) -> Option<String> {
    let line_start = text.get(..offset)?.rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[offset..].find('\n').map_or(text.len(), |i| offset + i);
    let line = &text[line_start..line_end];
    let at = offset - line_start;
    let mut from = 0;
    while let Some(found) = line[from..].find("[[") {
        let open = from + found;
        let inner_start = open + 2;
        let Some(close) = line[inner_start..].find("]]") else {
            break;
        };
        let inner = &line[inner_start..inner_start + close];
        let end = inner_start + close + 2;
        if inner.contains(['[', ']']) {
            from = open + 1;
            continue;
        }
        if (open..=end).contains(&at) {
            let target = inner.split('|').next().unwrap_or_default().trim();
            return (!target.is_empty()).then(|| target.to_owned());
        }
        from = end;
    }
    None
}

/// Offers the notes and files of the workspace after `[[`.
pub struct LinkCompletion {
    pub workspace: Entity<Workspace>,
}

impl CompletionProvider for LinkCompletion {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _trigger: CompletionContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<gpui_kit::Result<CompletionResponse>> {
        let source = text.to_string();
        let Some((start, typed)) = open_link_query(&source, offset) else {
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        };
        let typed = typed.to_lowercase();
        // A link that is already closed gets no second `]]`.
        let closed = source[offset..].starts_with("]]");
        let range = lsp_types::Range {
            start: text.offset_to_position(start),
            end: text.offset_to_position(offset),
        };
        let workspace = self.workspace.read(cx);
        // The menu does not filter: names that contain what was typed, the ones that start with it first.
        let mut names: Vec<(bool, String, String)> = link_names(&workspace.entries)
            .into_iter()
            .map(|(path, name)| (!name.to_lowercase().starts_with(&typed), path, name))
            .filter(|(_, _, name)| name.to_lowercase().contains(&typed))
            .collect();
        names.sort_by_key(|(later, _, _)| *later);
        let items: Vec<CompletionItem> = names
            .into_iter()
            .map(|(_, path, name)| {
                let new_text = if closed {
                    name.clone()
                } else {
                    format!("{name}]]")
                };
                CompletionItem {
                    label: name,
                    detail: Some(path),
                    kind: Some(CompletionItemKind::FILE),
                    text_edit: Some(CompletionTextEdit::Edit(TextEdit { range, new_text })),
                    ..CompletionItem::default()
                }
            })
            .collect();
        Task::ready(Ok(CompletionResponse::Array(items)))
    }

    fn is_completion_trigger(&self, _offset: usize, _new_text: &str, _cx: &mut App) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, kind: Kind) -> Entry {
        Entry {
            path: path.into(),
            name: paths::basename(path).into(),
            kind,
            size: 0,
            mtime: 0,
            tables: 0,
        }
    }

    #[test]
    fn a_name_is_as_short_as_the_workspace_allows() {
        let entries = [
            entry("Work", Kind::Folder),
            entry("Work/Plan.md", Kind::Note),
            entry("Home/Plan.md", Kind::Note),
            entry("Ideas.md", Kind::Note),
            entry("Work/photo.png", Kind::Image),
        ];
        let names = link_names(&entries);
        assert_eq!(
            names,
            vec![
                ("Work/Plan.md".into(), "Work/Plan".into()),
                ("Home/Plan.md".into(), "Home/Plan".into()),
                ("Ideas.md".into(), "Ideas".into()),
                ("Work/photo.png".into(), "photo.png".into()),
            ]
        );
    }

    #[test]
    fn the_query_is_the_name_typed_after_the_open_brackets() {
        let text = "see [[Pla";
        assert_eq!(open_link_query(text, text.len()), Some((6, "Pla")));
        assert_eq!(open_link_query("[[Plan]] and", 12), None);
        assert_eq!(open_link_query("[[Plan|al", 9), None);
        assert_eq!(open_link_query("x [[a\n b", 8), None);
    }

    #[test]
    fn a_click_finds_the_link_it_is_on_and_takes_its_note_part() {
        let text = "a [[Plan|the plan]] b\nnext [[#Goals]]";
        assert_eq!(wikilink_at(text, 3).as_deref(), Some("Plan"));
        assert_eq!(wikilink_at(text, 18).as_deref(), Some("Plan"));
        assert_eq!(wikilink_at(text, 20), None);
        assert_eq!(wikilink_at(text, 30).as_deref(), Some("#Goals"));
    }
}
