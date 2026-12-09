//! A folder's page: its own note, what is in it and what changed in it. The
//! top-level folders of a workspace show the same status and counts.

use serde::Serialize;

use crate::history::Revision;
use crate::index::LinkIndex;
use crate::kind::Kind;
use crate::session::Session;
use crate::workspace::Entry;
use crate::{paths, Error, Result};

/// Longest summary of a folder's note, in characters.
const SUMMARY_MAX: usize = 400;
/// Latest changes shown on a folder's page.
const RECENT_MAX: usize = 8;
/// Changes read from the history to find a folder's latest ones.
const HISTORY_SCAN: usize = 500;

/// What is under a folder, at any depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub notes: usize,
    /// Audio and video files.
    pub recordings: usize,
    /// Notes written as minutes (front matter `type: minutes`).
    pub minutes: usize,
    /// Every file, of any kind.
    pub files: usize,
}

/// A folder's page (`GET /folder`).
#[derive(Debug, Clone, Serialize)]
pub struct FolderPage {
    pub path: String,
    pub name: String,
    /// The folder's own note, when it has one.
    pub note: Option<String>,
    /// The first paragraph of that note as plain text, at most 400 characters.
    pub summary: String,
    /// The `status` property of that note.
    pub status: Option<String>,
    pub counts: Counts,
    /// The latest changes under the folder, newest first.
    pub recent: Vec<Revision>,
}

/// One top-level folder (`GET /folders`): the same status and counts as its page.
#[derive(Debug, Clone, Serialize)]
pub struct FolderSummary {
    pub path: String,
    pub name: String,
    pub status: Option<String>,
    pub counts: Counts,
}

/// The note that stands for a folder: a note directly in it named like the
/// folder, else `index.md` or `README.md` in any case.
fn note_of(index: &LinkIndex, folder: &str) -> Option<String> {
    let name = paths::name(folder);
    let named = paths::join(folder, &format!("{name}.md"));
    if index
        .entry(&named)
        .is_some_and(|entry| entry.kind == Kind::Note)
    {
        return Some(named);
    }
    index
        .entries()
        .iter()
        .filter(|entry| entry.kind == Kind::Note && paths::parent(&entry.path) == folder)
        .find(|entry| {
            let file = paths::name(&entry.path).to_lowercase();
            file == "index.md" || file == "readme.md"
        })
        .map(|entry| entry.path.clone())
}

fn counts_of(index: &LinkIndex, folder: &str) -> Counts {
    let prefix = format!("{folder}/");
    let mut counts = Counts {
        notes: 0,
        recordings: 0,
        minutes: 0,
        files: 0,
    };
    for entry in index
        .entries()
        .iter()
        .filter(|entry| entry.kind != Kind::Folder && entry.path.starts_with(&prefix))
    {
        counts.files += 1;
        match entry.kind {
            Kind::Note => {
                counts.notes += 1;
                let minutes = index
                    .note(&entry.path)
                    .and_then(|note| note.properties.get("type"))
                    .is_some_and(|kind| kind == "minutes");
                if minutes {
                    counts.minutes += 1;
                }
            }
            Kind::Audio | Kind::Video => counts.recordings += 1,
            _ => {}
        }
    }
    counts
}

fn status_of(index: &LinkIndex, note: Option<&str>) -> Option<String> {
    index
        .note(note?)?
        .properties
        .get("status")
        .filter(|status| !status.is_empty())
        .cloned()
}

/// The body of a note as plain text, without front matter and headings: its
/// first paragraph, cut to [`SUMMARY_MAX`] characters.
pub(crate) fn first_paragraph(text: &str) -> String {
    let mut body = text;
    if let Some(rest) = text.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            body = rest[end + 4..].trim_start_matches(['\r', '\n']);
        }
    }
    let mut lines: Vec<&str> = Vec::new();
    for line in body.lines().map(str::trim) {
        if line.is_empty() {
            if !lines.is_empty() {
                break;
            }
            continue;
        }
        if line.starts_with('#') || line.starts_with("```") {
            if lines.is_empty() {
                continue;
            }
            break;
        }
        lines.push(line);
    }
    let plain: String = lines
        .join(" ")
        .chars()
        .filter(|c| !matches!(c, '*' | '`'))
        .collect::<String>()
        .replace("[[", "")
        .replace("]]", "");
    if plain.chars().count() <= SUMMARY_MAX {
        return plain;
    }
    let mut cut: String = plain.chars().take(SUMMARY_MAX).collect();
    cut.push('…');
    cut
}

impl Session {
    /// The page of the folder at `path`. A path that is not a folder is not found.
    pub fn folder(&self, path: &str) -> Result<FolderPage> {
        let path = paths::normalize_entry(path)?;
        let index = self.index();
        let entry = index
            .entry(&path)
            .filter(|entry| entry.kind == Kind::Folder)
            .ok_or_else(|| Error::not_found(format!("no folder {path}")))?;
        let note = note_of(&index, &path);
        let summary = match &note {
            Some(note) => self
                .workspace
                .read_text(note)
                .map(|text| first_paragraph(&text))
                .unwrap_or_default(),
            None => String::new(),
        };
        let prefix = format!("{path}/");
        let recent = self
            .activity(0, HISTORY_SCAN)
            .into_iter()
            .filter(|revision| revision.path.starts_with(&prefix))
            .take(RECENT_MAX)
            .collect();
        Ok(FolderPage {
            name: entry.name.clone(),
            status: status_of(&index, note.as_deref()),
            counts: counts_of(&index, &path),
            summary,
            note,
            recent,
            path,
        })
    }

    /// Every top-level folder, sorted by name, with its status and counts.
    pub fn top_folders(&self) -> Vec<FolderSummary> {
        let index = self.index();
        let mut folders: Vec<&Entry> = index
            .entries()
            .iter()
            .filter(|entry| entry.kind == Kind::Folder && !entry.path.contains('/'))
            .collect();
        folders.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        });
        folders
            .into_iter()
            .map(|entry| {
                let note = note_of(&index, &entry.path);
                FolderSummary {
                    path: entry.path.clone(),
                    name: entry.name.clone(),
                    status: status_of(&index, note.as_deref()),
                    counts: counts_of(&index, &entry.path),
                }
            })
            .collect()
    }

    /// Whether `path` is a folder of the workspace.
    pub fn is_folder(&self, path: &str) -> bool {
        self.index()
            .entry(path)
            .is_some_and(|entry| entry.kind == Kind::Folder)
    }
}

#[cfg(test)]
mod tests {
    use super::first_paragraph;

    #[test]
    fn the_summary_is_the_first_paragraph_as_plain_text() {
        let text = "---\nstatus: active\n---\n# Title\n\nThe **plan** for [[Q3]] `now`.\nSecond line.\n\nLater paragraph.\n";
        assert_eq!(first_paragraph(text), "The plan for Q3 now. Second line.");
        assert_eq!(first_paragraph("# Only a heading\n"), "");
    }

    #[test]
    fn a_long_summary_is_cut_to_400_characters() {
        let text = "a".repeat(500);
        let summary = first_paragraph(&text);
        assert_eq!(summary.chars().count(), 401);
        assert!(summary.ends_with('…'));
    }
}
