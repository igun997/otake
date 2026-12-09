//! What the home screen of a workspace shows: the figures of the day, what
//! waits for a person, and what changed.

use serde::Serialize;

use crate::history::Revision;
use crate::kind::Kind;
use crate::session::Session;
use crate::workspace::Entry;

/// Most files listed as waiting.
const WAITING_MAX: usize = 10;
/// Most changes listed as since yesterday.
const SINCE_MAX: usize = 8;
/// Changes listed when nothing happened in the last day.
const LATEST_MAX: usize = 3;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// One figure of the briefing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Figure {
    pub label: &'static str,
    pub value: u64,
}

/// A file that waits for a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Waiting {
    pub title: String,
    pub path: String,
    pub act: &'static str,
}

/// The home screen's content, without the pinned views (the server adds those).
#[derive(Debug, Clone, Serialize)]
pub struct Briefing {
    /// Exactly: "Action items", "Spellings to check", "Not transcribed".
    pub figures: Vec<Figure>,
    pub waiting: Vec<Waiting>,
    pub since: Vec<Revision>,
    /// True when `since` is the last 24 hours, false when it is the latest changes.
    pub recent: bool,
    /// Notes written as minutes.
    pub minutes: usize,
    /// Audio and video files without a transcript.
    pub untranscribed: usize,
}

/// Rows of the action items table in minutes: the table under the heading
/// that starts with "6." (the minutes' sixth part, whatever its language).
pub(crate) fn action_rows(text: &str) -> usize {
    let mut in_part = false;
    let mut lines = text.lines().map(str::trim);
    while let Some(line) = lines.next() {
        if line.starts_with('#') {
            let title = line.trim_start_matches('#').trim();
            if in_part {
                // The next part begins: no table of the sixth part was found.
                return 0;
            }
            in_part = line.starts_with("##") && title.starts_with("6.");
            continue;
        }
        if !in_part || !line.starts_with('|') {
            continue;
        }
        // A header row, then the delimiter row, then the body rows.
        let delimiter = lines.next().unwrap_or_default();
        if !delimiter.starts_with('|') || !delimiter.contains('-') {
            return 0;
        }
        return lines.take_while(|row| row.starts_with('|')).count();
    }
    0
}

impl Session {
    /// The home screen's figures, waiting files and changes, as of `now` (unix ms).
    pub fn briefing(&self, now: i64) -> Briefing {
        let index = self.index();
        let mut minutes_rows = 0usize;
        let mut minutes = 0usize;
        let mut spellings_total = 0u64;
        let mut untranscribed = 0usize;
        let mut waiting: Vec<(i64, Waiting)> = Vec::new();

        for entry in index
            .entries()
            .iter()
            .filter(|entry| entry.kind != Kind::Folder)
        {
            match entry.kind {
                Kind::Note => {
                    let is_minutes = index
                        .note(&entry.path)
                        .and_then(|note| note.properties.get("type"))
                        .is_some_and(|kind| kind == "minutes");
                    if is_minutes {
                        minutes += 1;
                        if let Ok(text) = self.workspace().read_text(&entry.path) {
                            minutes_rows += action_rows(&text);
                        }
                    }
                }
                Kind::Audio | Kind::Video => {
                    let spellings = self.spellings_of(entry);
                    if spellings > 0 {
                        spellings_total += spellings as u64;
                        waiting.push((
                            entry.mtime,
                            Waiting {
                                title: format!("{spellings} spellings to check"),
                                path: entry.path.clone(),
                                act: "review",
                            },
                        ));
                    } else {
                        let status = self.media_state(entry).map(|state| state.status);
                        if status == Some("done") {
                            continue;
                        }
                        untranscribed += 1;
                        // One that is queued or being worked on is not waiting for anyone.
                        if matches!(status, Some("queued" | "processing")) {
                            continue;
                        }
                        waiting.push((
                            entry.mtime,
                            Waiting {
                                title: "Not transcribed".into(),
                                path: entry.path.clone(),
                                act: "transcribe",
                            },
                        ));
                    }
                }
                _ => {}
            }
        }
        waiting.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));

        let day_ago = now - DAY_MS;
        let mut since = self.activity(day_ago, SINCE_MAX);
        let recent = !since.is_empty();
        if !recent {
            since = self.activity(0, LATEST_MAX);
        }
        Briefing {
            figures: vec![
                Figure {
                    label: "Action items",
                    value: minutes_rows as u64,
                },
                Figure {
                    label: "Spellings to check",
                    value: spellings_total,
                },
                Figure {
                    label: "Not transcribed",
                    value: untranscribed as u64,
                },
            ],
            waiting: waiting
                .into_iter()
                .map(|(_, item)| item)
                .take(WAITING_MAX)
                .collect(),
            since,
            recent,
            minutes,
            untranscribed,
        }
    }

    /// Spellings the chat model was not sure of in a file's transcript.
    fn spellings_of(&self, entry: &Entry) -> usize {
        self.sync
            .cached_hash(entry)
            .and_then(|hash| self.derived.get(&hash))
            .map_or(0, |derived| derived.suggestions.len())
    }
}
