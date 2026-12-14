//! The runs of a workspace's agent: what it was asked, what it did, what it
//! proposes. They are kept in `.otake/agent/runs.json`, written whole and
//! atomically, and a run that was still going when the server stopped is failed.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use otake_core::history::Actor;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::blocks::Block;
use crate::http::ApiError;

/// Runs kept besides the pinned ones and the one going.
const KEPT: usize = 50;
/// Lines of progress kept per run.
pub const STEPS_MAX: usize = 60;
/// Items one plan may hold.
pub const PLAN_MAX: usize = 50;
const FILE: &str = "runs.json";
/// The folder beside it with the pictures of each run, by run.
const SHOTS: &str = "shots";
/// Pictures kept per run: past this the oldest goes.
pub const SHOTS_MAX: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunState {
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemState {
    Proposed,
    Done,
    Skipped,
    Failed,
}

/// One change the agent proposes; a person decides whether it happens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    /// One word shown in bold: "Move", "Remove", "Write".
    pub verb: String,
    /// The path or thing it acts on.
    pub what: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    pub why: String,
    pub state: ItemState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// There is more to this change than its line: the text of a note, the code a plugin
    /// is sent. The plan's route gives it in full.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

/// What a run may do without a person: agreed to when its schedule was made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grants {
    /// Apply the changes to the workspace it proposes.
    pub changes: bool,
    /// Open web pages and act on them, where the workspace allows the browser.
    pub browser: bool,
    /// The secrets of the vault it may type without asking, by name.
    pub secrets: Vec<String>,
    /// The plugins whose changing tools it may run, by id.
    pub plugins: Vec<String>,
}

impl Grants {
    /// Whether everything in `self` is also in `most`: nothing is granted that the one who
    /// grants does not hold.
    pub fn within(&self, most: &Grants) -> bool {
        (!self.changes || most.changes)
            && (!self.browser || most.browser)
            && self.secrets.iter().all(|name| most.secrets.contains(name))
            && self.plugins.iter().all(|id| most.plugins.contains(id))
    }
}

/// Something a run waits for a person to say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    /// `secret`: may a secret of the vault be typed into a page.
    pub kind: String,
    /// One line that asks it.
    pub text: String,
    /// Unix milliseconds.
    pub since: i64,
}

/// The schedule a run was started by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub schedule: String,
    pub title: String,
}

/// A picture of a page the run's browser showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shot {
    /// The file it is kept as, under the run's own folder.
    pub file: String,
    pub title: String,
    pub url: String,
    /// The agent took it on purpose (`browser_screenshot`): it is not dropped for the ones
    /// Otake takes by itself as the run goes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked: bool,
}

impl Stored {
    /// Keeps a picture with the run. Past what a run keeps, the oldest that Otake took by
    /// itself goes, or the oldest of all when the agent asked for every one. The files of
    /// the ones dropped are returned, to be removed.
    pub fn keep_shot(&mut self, shot: Shot) -> Vec<String> {
        self.run.shots.push(shot);
        let mut dropped = Vec::new();
        while self.run.shots.len() > SHOTS_MAX {
            let oldest = self
                .run
                .shots
                .iter()
                .position(|shot| !shot.asked)
                .unwrap_or(0);
            // A picture a change of the plan is to save stays until the run goes.
            let needed = |file: &str| self.calls.iter().any(|call| call.args["file"] == file);
            if needed(&self.run.shots[oldest].file) {
                break;
            }
            dropped.push(self.run.shots.remove(oldest).file);
        }
        dropped
    }
}

fn yes() -> bool {
    true
}

/// What the API shows of a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    /// What the person wrote.
    pub ask: String,
    /// A folder the run is limited to, "" for the whole workspace.
    pub scope: String,
    /// The agent of a plugin that ran it (`motion:director`); `None` for the workspace's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    pub by: Option<Actor>,
    /// Unix milliseconds.
    pub started: i64,
    pub state: RunState,
    /// What the agent says it is doing, in order.
    #[serde(default)]
    pub steps: Vec<String>,
    /// "" until the run is done.
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub plan: Vec<PlanItem>,
    #[serde(default)]
    pub applying: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    /// Files the person attached: they were put in the workspace before the run began.
    #[serde(default)]
    pub attached: Vec<String>,
    /// The schedule that started it; `None` for a run a person asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    /// What it may do without a person. `None` for a run a person asked for and watches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grants: Option<Grants>,
    /// What it waits for a person to say, while it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<Question>,
    /// The pages its browser showed, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shots: Vec<Shot>,
    /// A person looked at what it left to do and wants nothing more of it. A run kept from
    /// before this was written is taken as looked at.
    #[serde(default = "yes")]
    pub dismissed: bool,
}

impl Run {
    /// Why this run needs a person now, when it does.
    pub fn needs(&self) -> Option<&'static str> {
        if self.waiting.is_some() {
            return Some("It waits for your answer");
        }
        if self.dismissed || self.applying {
            return None;
        }
        let any = |state: ItemState| self.plan.iter().any(|item| item.state == state);
        match self.state {
            RunState::Running => None,
            RunState::Done if any(ItemState::Proposed) => Some("Its changes wait to be applied"),
            // A change a schedule made with nobody there, and that did not work.
            RunState::Done if self.origin.is_some() && any(ItemState::Failed) => {
                Some("A change it made did not work")
            }
            RunState::Done => None,
            // A run nobody watched: somebody should hear that it failed.
            RunState::Failed => self.origin.is_some().then_some("It failed"),
        }
    }
}

/// A change as the model proposed it: the tool and the arguments it was given.
/// Applying runs them through the same tool, as the person who applies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub name: String,
    pub args: Value,
}

/// One part of a change in full: what it is, and its text as it will be written or sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub label: String,
    pub text: String,
}

/// An argument short enough to stand on one line beside its name.
const SHORT: usize = 80;

impl Call {
    /// The change in full, for a person to read before applying it: the text of a note, each
    /// replacement of an edit, every argument a plugin's tool is sent. Empty for a change
    /// its line already says whole (a move, a removal).
    pub fn parts(&self) -> Vec<Part> {
        let text = |key: &str| self.args[key].as_str().unwrap_or_default().to_owned();
        let part = |label: &str, text: String| Part {
            label: label.to_owned(),
            text,
        };
        match self.name.as_str() {
            "write_note" => vec![part("The note", text("content"))],
            "append_note" => vec![part("Added at its end", text("content"))],
            "edit_note" => self.args["edits"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|edit| {
                    let of = |key: &str| edit[key].as_str().unwrap_or_default().to_owned();
                    let every = edit["replace_all"].as_bool().unwrap_or(false);
                    match (of("new_text").is_empty(), every) {
                        (true, false) => vec![part("Taken out", of("old_text"))],
                        (true, true) => vec![part("Taken out, wherever it stands", of("old_text"))],
                        (false, false) => vec![
                            part("Replaced", of("old_text")),
                            part("With", of("new_text")),
                        ],
                        (false, true) => vec![
                            part("Replaced, wherever it stands", of("old_text")),
                            part("With", of("new_text")),
                        ],
                    }
                })
                .collect(),
            // What is gathered stands in the workspace, not in the call: the route that
            // shows a change in full puts the note in the place of this line.
            super::tools::GATHER => vec![part(
                "Gathered",
                format!(
                    "The {} of the minutes under {}",
                    text("part").replace('_', " "),
                    match text("folder").as_str() {
                        "" => "the workspace".to_owned(),
                        folder => folder.to_owned(),
                    }
                ),
            )],
            name if name.starts_with(super::tools::PLUGIN_CALL) => self.sent(),
            _ => Vec::new(),
        }
    }

    /// What a plugin's tool is sent: the short arguments together, one to a line, then each
    /// long one (a text of several lines, a list, an object) under its own name.
    fn sent(&self) -> Vec<Part> {
        let Some(args) = self.args.as_object() else {
            return Vec::new();
        };
        let (mut short, mut long) = (Vec::new(), Vec::new());
        for (name, value) in args {
            let text = match value {
                Value::String(text) => text.clone(),
                Value::Array(_) | Value::Object(_) => {
                    serde_json::to_string_pretty(value).unwrap_or_default()
                }
                other => other.to_string(),
            };
            if text.contains('\n') || text.chars().count() > SHORT {
                long.push(Part {
                    label: name.clone(),
                    text,
                });
            } else {
                short.push(format!("{name}: {text}"));
            }
        }
        let mut parts = Vec::new();
        if !short.is_empty() {
            parts.push(Part {
                label: "Sent to the plugin".to_owned(),
                text: short.join("\n"),
            });
        }
        parts.extend(long);
        parts
    }
}

/// A run as it is kept: the run, the calls behind its plan (one per item) and
/// whether its plan was applied already.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stored {
    pub run: Run,
    #[serde(default)]
    pub calls: Vec<Call>,
    #[serde(default)]
    pub applied: bool,
}

/// The runs of one workspace.
pub struct Runs {
    path: PathBuf,
    runs: Mutex<Vec<Stored>>,
}

impl Runs {
    /// The runs kept in `dir`. A run that was running when the server stopped
    /// is failed: nothing is going on for it any more.
    pub fn open(dir: &Path) -> Runs {
        let path = dir.join(FILE);
        let mut runs: Vec<Stored> = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let mut changed = false;
        for stored in runs.iter_mut().filter(|s| s.run.state == RunState::Running) {
            stored.run.state = RunState::Failed;
            stored.run.applying = false;
            stored.run.waiting = None;
            stored.run.error = Some("the server restarted".into());
            changed = true;
        }
        // A run kept before plan items said so: each item has more when its call does.
        for stored in &mut runs {
            let Stored { run, calls, .. } = stored;
            for (item, call) in run.plan.iter_mut().zip(calls.iter()) {
                let more = !call.parts().is_empty();
                changed |= item.more != more;
                item.more = more;
            }
        }
        let runs = Runs {
            path,
            runs: Mutex::new(runs),
        };
        if changed {
            runs.save(&runs.lock());
        }
        runs
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Stored>> {
        self.runs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A run is going.
    pub fn busy(&self) -> bool {
        self.lock().iter().any(|s| s.run.state == RunState::Running)
    }

    /// The latest runs, oldest first.
    pub fn recent(&self) -> Vec<Run> {
        let runs = self.lock();
        let skip = runs.len().saturating_sub(KEPT);
        runs.iter().skip(skip).map(|s| s.run.clone()).collect()
    }

    /// The pinned runs, newest first.
    pub fn pinned(&self) -> Vec<Run> {
        self.lock()
            .iter()
            .rev()
            .filter(|s| s.run.pinned)
            .map(|s| s.run.clone())
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<Stored> {
        self.lock().iter().find(|s| s.run.id == id).cloned()
    }

    /// Keep a new run, unless one is going.
    pub fn start(&self, stored: Stored) -> Result<(), ApiError> {
        let mut runs = self.lock();
        if runs.iter().any(|s| s.run.state == RunState::Running) {
            return Err(ApiError::conflict(
                "a run of this workspace is still going: wait for it to finish",
            ));
        }
        let before = Self::ids(&runs);
        runs.push(stored);
        prune(&mut runs);
        self.drop_shots(&before, &runs);
        self.save(&runs);
        Ok(())
    }

    /// Change the run `id`, keep it and return it. `None` when there is no such run.
    pub fn update(&self, id: &str, change: impl FnOnce(&mut Stored)) -> Option<Run> {
        let mut runs = self.lock();
        let stored = runs.iter_mut().find(|s| s.run.id == id)?;
        change(stored);
        let run = stored.run.clone();
        prune(&mut runs);
        self.save(&runs);
        Some(run)
    }

    /// Start applying the plan items `items` of run `id`: the others are skipped.
    /// Refused unless the run is done and its plan was not applied before.
    pub fn begin_apply(&self, id: &str, items: &[usize]) -> Result<Run, ApiError> {
        let mut runs = self.lock();
        let stored = runs
            .iter_mut()
            .find(|s| s.run.id == id)
            .ok_or_else(|| ApiError::not_found("no such run"))?;
        if stored.run.state != RunState::Done {
            return Err(ApiError::conflict(
                "the run is not done: its plan can be applied once it is",
            ));
        }
        if stored.applied || stored.run.applying {
            return Err(ApiError::conflict(
                "the plan of this run was applied before",
            ));
        }
        if let Some(bad) = items.iter().find(|i| **i >= stored.run.plan.len()) {
            return Err(ApiError::invalid(format!("item {bad} is not in the plan")));
        }
        stored.applied = true;
        stored.run.applying = true;
        // What the run already did by itself stays done; of the rest, what was not chosen
        // is skipped.
        for (index, item) in stored.run.plan.iter_mut().enumerate() {
            if item.state == ItemState::Proposed && !items.contains(&index) {
                item.state = ItemState::Skipped;
            }
        }
        let run = stored.run.clone();
        self.save(&runs);
        Ok(run)
    }

    /// Start applying, without a person, the items a scheduled run was granted. The rest
    /// stays proposed, for a person to apply or leave.
    pub fn begin_granted(&self, id: &str, items: &[usize]) -> Option<Run> {
        let mut runs = self.lock();
        let stored = runs.iter_mut().find(|s| s.run.id == id)?;
        if stored.run.state != RunState::Done || stored.applied || items.is_empty() {
            return None;
        }
        stored.run.applying = true;
        let run = stored.run.clone();
        self.save(&runs);
        Some(run)
    }

    /// Where the pictures of a run are kept.
    pub fn shots_dir(&self, id: &str) -> PathBuf {
        self.path.with_file_name(SHOTS).join(id)
    }

    /// The ids of the runs that are kept.
    fn ids(runs: &[Stored]) -> Vec<String> {
        runs.iter().map(|stored| stored.run.id.clone()).collect()
    }

    /// Removes the pictures of the runs that were in `before` and are kept no more.
    fn drop_shots(&self, before: &[String], runs: &[Stored]) {
        for id in before {
            if !runs.iter().any(|stored| &stored.run.id == id) {
                let _ = std::fs::remove_dir_all(self.shots_dir(id));
            }
        }
    }

    /// Delete a run that is not going and whose plan is not being applied.
    pub fn remove(&self, id: &str) -> Result<(), ApiError> {
        let mut runs = self.lock();
        let index = runs
            .iter()
            .position(|s| s.run.id == id)
            .ok_or_else(|| ApiError::not_found("no such run"))?;
        if runs[index].run.state == RunState::Running || runs[index].run.applying {
            return Err(ApiError::conflict(
                "this run is still going: it can be deleted when it has finished",
            ));
        }
        runs.remove(index);
        let _ = std::fs::remove_dir_all(self.shots_dir(id));
        self.save(&runs);
        Ok(())
    }

    /// Write the runs to the file: through a temporary one, so that a crash
    /// keeps the file as it was. A failure is logged; the runs stay in memory.
    fn save(&self, runs: &[Stored]) {
        let write = || -> std::io::Result<()> {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = self.path.with_extension("json.tmp");
            let bytes = serde_json::to_vec_pretty(runs).unwrap_or_default();
            std::fs::write(&tmp, bytes)?;
            std::fs::rename(&tmp, &self.path)
        };
        if let Err(e) = write() {
            tracing::warn!("could not save the runs of the agent: {e}");
        }
    }
}

/// Keep the latest runs, every pinned one and the one going.
fn prune(runs: &mut Vec<Stored>) {
    let mut kept_unpinned = 0;
    let mut keep = vec![false; runs.len()];
    for (index, stored) in runs.iter().enumerate().rev() {
        keep[index] = if stored.run.pinned || stored.run.state == RunState::Running {
            true
        } else if kept_unpinned < KEPT {
            kept_unpinned += 1;
            true
        } else {
            false
        };
    }
    let mut keep = keep.into_iter();
    runs.retain(|_| keep.next().unwrap_or(false));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(id: &str, started: i64, state: RunState) -> Stored {
        Stored {
            run: Run {
                id: id.into(),
                ask: "a question".into(),
                scope: String::new(),
                agent: None,
                by: None,
                started,
                state,
                steps: Vec::new(),
                title: String::new(),
                blocks: Vec::new(),
                plan: Vec::new(),
                applying: false,
                error: None,
                pinned: false,
                attached: Vec::new(),
                origin: None,
                grants: None,
                waiting: None,
                shots: Vec::new(),
                dismissed: false,
            },
            calls: Vec::new(),
            applied: false,
        }
    }

    /// A run needs a person while it waits for an answer, while changes it proposed are
    /// not applied, and when a scheduled one failed, until somebody says it is looked at.
    #[test]
    fn a_run_says_when_it_needs_a_person() {
        let mut run = stored("a", 1, RunState::Done).run;
        assert_eq!(run.needs(), None);
        run.plan.push(PlanItem {
            verb: "Move".into(),
            what: "a.md".into(),
            to: Some("b.md".into()),
            why: "tidy".into(),
            state: ItemState::Proposed,
            error: None,
            more: false,
        });
        assert_eq!(run.needs(), Some("Its changes wait to be applied"));
        run.plan[0].state = ItemState::Done;
        assert_eq!(run.needs(), None);
        run.plan[0].state = ItemState::Proposed;
        run.dismissed = true;
        assert_eq!(run.needs(), None);

        let mut failed = stored("b", 2, RunState::Failed).run;
        assert_eq!(failed.needs(), None, "a person saw their own run fail");
        failed.origin = Some(Origin {
            schedule: "s".into(),
            title: "Every morning".into(),
        });
        assert_eq!(failed.needs(), Some("It failed"));

        // A change that did not work: the person who applied it saw that, a schedule's
        // run had nobody to see it.
        let mut broken = stored("d", 4, RunState::Done).run;
        broken.plan.push(run.plan[0].clone());
        broken.plan[0].state = ItemState::Failed;
        assert_eq!(broken.needs(), None);
        broken.origin = failed.origin.clone();
        assert_eq!(broken.needs(), Some("A change it made did not work"));

        let mut asking = stored("c", 3, RunState::Running).run;
        asking.waiting = Some(Question {
            kind: "secret".into(),
            text: "May it?".into(),
            since: 3,
        });
        assert_eq!(asking.needs(), Some("It waits for your answer"));

        // A run kept from before runs could be dismissed asks for nothing now.
        let old: Run = serde_json::from_value(serde_json::json!({
            "id": "old", "ask": "x", "scope": "", "by": null, "started": 1, "state": "done",
            "plan": [{"verb": "Move", "what": "a", "why": "b", "state": "proposed"}],
        }))
        .expect("an old run");
        assert!(old.dismissed && old.needs().is_none());
    }

    /// What a person reads before applying: the text of a note, each replacement, and what
    /// a plugin is sent, with code under its own name. A move says everything in its line.
    #[test]
    fn a_change_shows_in_full_what_it_writes_or_sends() {
        let call = |name: &str, args: Value| Call {
            name: name.to_owned(),
            args,
        };
        let shown = |call: &Call| -> Vec<(String, String)> {
            call.parts()
                .into_iter()
                .map(|part| (part.label, part.text))
                .collect()
        };
        let pair = |label: &str, text: &str| (label.to_owned(), text.to_owned());

        let write = call(
            "write_note",
            serde_json::json!({"path": "a.md", "content": "# A\n\nText."}),
        );
        assert_eq!(shown(&write), [pair("The note", "# A\n\nText.")]);
        let edit = call(
            "edit_note",
            serde_json::json!({"path": "a.md", "edits": [
                {"old_text": "lama", "new_text": "baru"},
                {"old_text": "hapus", "new_text": "", "replace_all": true},
            ]}),
        );
        assert_eq!(
            shown(&edit),
            [
                pair("Replaced", "lama"),
                pair("With", "baru"),
                pair("Taken out, wherever it stands", "hapus"),
            ]
        );
        let directive = call(
            "plugin:epicor_bpm_create_data_directive",
            // Named in the order of the alphabet, which is how they are kept.
            serde_json::json!({
                "code": "foreach (var row in ttRcvDtl)\n{\n    continue;\n}",
                "columns": ["PONum", "POLine"],
                "enabled": false,
                "table": "RcvDtl",
            }),
        );
        assert_eq!(
            shown(&directive),
            [
                pair("Sent to the plugin", "enabled: false\ntable: RcvDtl"),
                pair("code", "foreach (var row in ttRcvDtl)\n{\n    continue;\n}"),
                pair("columns", "[\n  \"PONum\",\n  \"POLine\"\n]"),
            ]
        );
        let moved = call("move", serde_json::json!({"from": "a.md", "to": "b.md"}));
        assert!(moved.parts().is_empty());
    }

    /// A run kept by an Otake that did not say so yet gets it on load.
    #[test]
    fn a_kept_plan_learns_which_of_its_changes_have_more_to_show() {
        let dir = tempfile::tempdir().unwrap();
        let kept = serde_json::json!([{
            "run": {
                "id": "old", "ask": "x", "scope": "", "by": null, "started": 1, "state": "done",
                "plan": [
                    {"verb": "Write", "what": "a.md", "why": "b", "state": "proposed"},
                    {"verb": "Move", "what": "a.md", "to": "b.md", "why": "b", "state": "proposed"},
                ],
            },
            "calls": [
                {"name": "write_note", "args": {"path": "a.md", "content": "# A"}},
                {"name": "move", "args": {"from": "a.md", "to": "b.md"}},
            ],
        }]);
        std::fs::write(dir.path().join(FILE), kept.to_string()).unwrap();
        let plan = Runs::open(dir.path()).get("old").expect("the run").run.plan;
        assert!(plan[0].more && !plan[1].more);
    }

    #[test]
    fn a_run_left_running_by_a_stopped_server_is_failed_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let runs = Runs::open(dir.path());
        runs.start(stored("a", 1, RunState::Done)).unwrap();
        runs.start(stored("b", 2, RunState::Running)).unwrap();
        drop(runs);

        let reopened = Runs::open(dir.path());
        let recent = reopened.recent();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].state, RunState::Done);
        assert_eq!(recent[1].state, RunState::Failed);
        assert_eq!(recent[1].error.as_deref(), Some("the server restarted"));
        assert!(!reopened.busy());
    }

    #[test]
    fn only_one_run_goes_at_a_time_and_a_going_run_cannot_be_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let runs = Runs::open(dir.path());
        runs.start(stored("a", 1, RunState::Running)).unwrap();
        assert!(runs.start(stored("b", 2, RunState::Running)).is_err());
        assert!(runs.remove("a").is_err());
        runs.update("a", |s| s.run.state = RunState::Done);
        runs.remove("a").unwrap();
        assert!(runs.get("a").is_none());
    }

    #[test]
    fn the_latest_runs_and_every_pinned_one_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let runs = Runs::open(dir.path());
        runs.start(stored("old", 0, RunState::Done)).unwrap();
        runs.update("old", |s| s.run.pinned = true);
        for i in 1..=(KEPT as i64 + 5) {
            runs.start(stored(&format!("r{i}"), i, RunState::Done))
                .unwrap();
        }
        assert!(runs.get("old").is_some(), "a pinned run is never dropped");
        assert!(
            runs.get("r1").is_none(),
            "the oldest unpinned runs are dropped"
        );
        assert!(runs.get(&format!("r{}", KEPT + 5)).is_some());
        assert_eq!(runs.recent().len(), KEPT);
        assert_eq!(runs.pinned()[0].id, "old");
    }
}
