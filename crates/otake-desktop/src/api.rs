//! The typed client of Otake's HTTP API (`docs/api.md`). Everything a window
//! knows about workspaces comes through here, from the Otake this process
//! hosts or from the one already running on the machine.
//!
//! Requests run on the Tokio runtime the app owns; what a call returns is a
//! plain future, so the UI's own executor can await it.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::runtime::Handle;
use tokio::sync::mpsc;

// ----- what the API answers ------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Desktop,
    Server,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenRole {
    Admin,
    Device,
    ReadOnly,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Token {
    pub id: String,
    pub name: String,
    pub role: TokenRole,
    pub created: i64,
    pub last_used: Option<i64>,
    /// True for a connection an app made through the OAuth consent screen.
    #[serde(default)]
    pub oauth: bool,
    /// The secret: present only in the answer that creates the token.
    #[serde(default)]
    pub token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RemoteRef {
    pub connection: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct WorkspaceInfo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub open: bool,
    pub exists: bool,
    pub last_opened: i64,
    pub remote: Option<RemoteRef>,
    /// What the caller may do here. An older server does not say, so the server decides.
    #[serde(default)]
    pub access: Option<Access>,
}

/// What a caller may do in a workspace, least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Read,
    Write,
    Admin,
}

impl WorkspaceInfo {
    /// Whether the actions that change the workspace are shown.
    pub fn can_write(&self) -> bool {
        self.access != Some(Access::Read)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AppInfo {
    pub mode: Mode,
    pub admin: bool,
    pub workspaces: Vec<WorkspaceInfo>,
    pub home: Option<String>,
    pub root: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FsDir {
    pub name: String,
    pub path: String,
    pub is_workspace: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FsListing {
    pub path: String,
    pub parent: Option<String>,
    pub dirs: Vec<FsDir>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequirementStatus {
    Ok,
    Missing,
    Outdated,
    Installing,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct WhisperModel {
    pub name: String,
    pub size_mb: u64,
    pub note: String,
    pub installed: bool,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Requirement {
    /// `uteke`, `ffmpeg`, `whisper`, `whisper_model` or `diarization`.
    pub id: String,
    pub title: String,
    pub purpose: String,
    pub status: RequirementStatus,
    pub detail: String,
    pub installable: bool,
    pub hint: String,
    pub progress: Option<String>,
    #[serde(default)]
    pub models: Vec<WhisperModel>,
}

/// A workspace's settings. Kept as the JSON the API speaks, because a save
/// sends the whole object back and must not lose a field this build does
/// not know; the accessors below read and write the fields the UI shows.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct Settings(pub Value);

impl Settings {
    /// The value at a dotted path such as `stt.local.model`.
    pub fn get(&self, path: &str) -> &Value {
        path.split('.')
            .fold(&self.0, |value, key| value.get(key).unwrap_or(&Value::Null))
    }

    pub fn text(&self, path: &str) -> &str {
        self.get(path).as_str().unwrap_or("")
    }

    pub fn flag(&self, path: &str) -> bool {
        self.get(path).as_bool().unwrap_or(false)
    }

    pub fn number(&self, path: &str) -> u64 {
        self.get(path).as_u64().unwrap_or(0)
    }

    /// Set the value at a dotted path, creating the objects on the way.
    pub fn set(&mut self, path: &str, value: impl Into<Value>) {
        let mut at = &mut self.0;
        for key in path.split('.') {
            if !at.is_object() {
                *at = json!({});
            }
            at = at
                .as_object_mut()
                .expect("an object was just put here")
                .entry(key)
                .or_insert(Value::Null);
        }
        *at = value.into();
    }

    /// Whether the server's configuration fixes `field` of the endpoint at
    /// `section` (`llm` or `stt`).
    pub fn overridden(&self, section: &str, field: &str) -> bool {
        self.get(&format!("{section}.overridden"))
            .as_array()
            .is_some_and(|fields| fields.iter().any(|f| f == field))
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AdapterStatus {
    pub kind: String,
    pub mode: Option<String>,
    /// `ready`, `starting` or `unavailable`.
    pub state: String,
    pub message: String,
    pub version: Option<String>,
    pub semantic: bool,
    pub similar: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct IndexStatus {
    pub total: u64,
    pub indexed: u64,
    pub pending: u64,
    pub failed: u64,
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MediaQueue {
    pub queued: u64,
    pub processing: Option<String>,
    pub progress: Option<u8>,
    pub failed: u64,
    /// The stages of the job on `processing`, in order; empty when nothing is processing.
    #[serde(default)]
    pub stages: Vec<String>,
    /// The index of the running stage in `stages`.
    #[serde(default)]
    pub stage: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Status {
    pub adapter: AdapterStatus,
    pub index: IndexStatus,
    pub media: MediaQueue,
    pub ffmpeg: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Folder,
    Note,
    Image,
    Pdf,
    Document,
    Audio,
    Video,
    Other,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    pub mtime: i64,
    /// How many tables a note holds; zero for other files.
    #[serde(default)]
    pub tables: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Tree {
    pub name: String,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Link {
    pub target: String,
    pub display: Option<String>,
    pub embed: bool,
    pub line: u32,
    pub resolved: Option<String>,
    pub kind: Option<Kind>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Backlink {
    pub path: String,
    pub title: String,
    pub line: u32,
    pub context: String,
    pub embed: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Speaker {
    pub id: String,
    pub name: String,
    pub seconds: u64,
}

/// A word the model is not sure of, with the spelling it proposes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Suggestion {
    /// The word as it stands in the transcript.
    pub heard: String,
    /// The spelling the model proposes.
    pub meant: String,
    /// How often `heard` is in the transcript.
    pub count: u64,
    /// One passage it is in, cut to about 150 characters.
    pub context: String,
}

/// A word of the transcript to replace, through the whole transcript.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Replacement {
    pub heard: String,
    pub meant: String,
}

/// A term of the workspace: its spelling and the ways it was misheard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Term {
    pub term: String,
    pub heard: Vec<String>,
}

/// The terms of a workspace, as the server keeps them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Terms {
    pub terms: Vec<Term>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MediaState {
    /// `reference`, `advanced` or `text`.
    pub mode: String,
    /// `reference`, `queued`, `processing`, `done` or `failed`.
    pub status: String,
    pub text: Option<String>,
    pub error: Option<String>,
    pub model: Option<String>,
    pub processed_at: Option<i64>,
    pub speakers: Option<Vec<Speaker>>,
    /// The words the model is not sure of, for a person to check.
    #[serde(default)]
    pub suggestions: Vec<Suggestion>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MinutesState {
    /// `none`, `running`, `done` or `failed`.
    pub status: String,
    pub step: String,
    pub note: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FileMeta {
    pub path: String,
    pub kind: Kind,
    pub title: String,
    pub size: u64,
    pub mtime: i64,
    pub tags: Vec<String>,
    pub headings: Vec<Heading>,
    pub links: Vec<Link>,
    pub backlinks: Vec<Backlink>,
    pub media: Option<MediaState>,
    pub minutes: Option<MinutesState>,
    /// The latest change to the file, when it has a history.
    #[serde(default)]
    pub edited: Option<Edited>,
}

/// Who made a change. Where a revision has no actor, the file was changed
/// outside Otake.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Actor {
    pub name: String,
}

/// The latest change to a file. `time` is Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Edited {
    pub by: Option<Actor>,
    pub time: i64,
}

/// A saved state of a file. `time` is Unix milliseconds; `text` says whether
/// its content is kept, so that it can be opened and restored. The lists of
/// recent changes (home, a folder) also say which file a change is about.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Revision {
    pub id: String,
    pub time: i64,
    /// `created`, `edited`, `deleted`, `moved` or `restored`.
    pub action: String,
    pub by: Option<Actor>,
    pub text: bool,
    /// The file the change is about, in the lists of recent changes.
    #[serde(default)]
    pub path: Option<String>,
}

/// A revision with its content, when the content is kept.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RevisionContent {
    pub revision: Revision,
    pub content: Option<String>,
}

/// What a restore wrote: the file's new modification time.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Restored {
    pub mtime: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Note {
    pub path: String,
    pub content: String,
    pub mtime: i64,
    pub meta: FileMeta,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SavedNote {
    pub mtime: i64,
    pub meta: FileMeta,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MoveResult {
    pub entry: Entry,
    pub updated_notes: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Resolved {
    pub path: String,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Resolution {
    pub resolved: BTreeMap<String, Option<Resolved>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Hit {
    pub path: String,
    pub title: String,
    pub kind: Kind,
    pub snippet: String,
    pub heading: String,
    pub score: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchMode {
    Hybrid,
    Semantic,
    Fts,
}

impl SearchMode {
    fn name(self) -> &'static str {
        match self {
            SearchMode::Hybrid => "hybrid",
            SearchMode::Semantic => "semantic",
            SearchMode::Fts => "fts",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SearchResponse {
    pub hits: Vec<Hit>,
    pub mode: String,
    pub adapter: String,
    pub degraded: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Hits {
    hits: Vec<Hit>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TagCount {
    pub tag: String,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TagNote {
    pub path: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub title: String,
    pub kind: Kind,
    pub exists: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    pub embed: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    /// The agent's memories: each is drawn as a node linked to its sources.
    #[serde(default)]
    pub memories: Vec<GraphMemory>,
}

/// A memory of the agent, as the graph draws it: its fact and the paths it rests on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct GraphMemory {
    pub id: String,
    pub fact: String,
    pub sources: Vec<String>,
    /// The ids of other memories this one is linked to.
    #[serde(default)]
    pub related: Vec<String>,
}

/// A fact the agent keeps about the workspace, with the notes it rests on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Memory {
    pub id: String,
    pub fact: String,
    pub sources: Vec<String>,
    /// The ids of the memories this one is linked to, either way.
    #[serde(default)]
    pub related: Vec<String>,
    pub time: i64,
}

// ----- the agent, the briefing and a folder's page -----------------------------

/// One part of what the agent hands back. The same parts everywhere: text, figures, bars,
/// a table and the files an answer rests on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Block {
    Text {
        text: String,
    },
    Stats {
        items: Vec<StatItem>,
    },
    Bars {
        title: String,
        rows: Vec<BarRow>,
    },
    Table {
        title: String,
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Sources {
        items: Vec<SourceItem>,
    },
    /// A video, a picture or a sound of the workspace.
    Media {
        path: String,
    },
    /// A block of a kind this build does not know: it is left out.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StatItem {
    pub label: String,
    pub value: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct BarRow {
    pub label: String,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SourceItem {
    pub title: String,
    pub path: String,
}

/// One change the agent proposes. Nothing happens before a person applies the plan.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PlanItem {
    /// One word shown in bold: "Move", "Remove", "Rename", "Write", "Transcribe", "Minutes".
    pub verb: String,
    /// The path or thing it acts on.
    pub what: String,
    /// Where it goes, for a move or a rename.
    #[serde(default)]
    pub to: Option<String>,
    /// One short line on why.
    pub why: String,
    /// `proposed`, `done`, `skipped` or `failed`.
    pub state: String,
    #[serde(default)]
    pub error: Option<String>,
    /// There is more to it than its line: the text of a note, the code a plugin is sent.
    #[serde(default)]
    pub more: bool,
}

/// One part of a change in full: what it is, and its text as it will be written or sent.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PlanPart {
    pub label: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct PlanFull {
    parts: Vec<PlanPart>,
}

/// A run of the agent: one request and what came of it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Run {
    pub id: String,
    /// What the person wrote.
    pub ask: String,
    /// "" for the whole workspace, else a folder path.
    #[serde(default)]
    pub scope: String,
    /// The agent of a plugin that ran it; `None` for the workspace's own.
    #[serde(default)]
    pub agent: Option<String>,
    pub by: Option<Actor>,
    /// Unix milliseconds.
    pub started: i64,
    /// `running`, `done` or `failed`.
    pub state: String,
    /// What the agent says it is doing, in order; grows while it runs.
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
    /// Files that came with the request, in the workspace.
    #[serde(default)]
    pub attached: Vec<String>,
    /// The schedule that started it, when one did.
    #[serde(default)]
    pub origin: Option<Origin>,
    /// What it stopped to ask a person.
    #[serde(default)]
    pub waiting: Option<Question>,
    /// The pictures its browser took, oldest first.
    #[serde(default)]
    pub shots: Vec<Shot>,
    /// Nothing more is wanted of what it left to do.
    #[serde(default)]
    pub dismissed: bool,
}

/// The schedule behind a run.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Origin {
    pub schedule: String,
    pub title: String,
}

/// What a run waits for a person to answer.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Question {
    pub text: String,
}

/// A picture of a page a run's browser showed.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Shot {
    pub file: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    /// The agent took it on purpose.
    #[serde(default)]
    pub asked: bool,
}

/// What a schedule's runs may do with no person there.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Grants {
    #[serde(default)]
    pub changes: bool,
    #[serde(default)]
    pub browser: bool,
    /// Secrets of the vault, by name.
    #[serde(default)]
    pub secrets: Vec<String>,
    /// Plugins, by id.
    #[serde(default)]
    pub plugins: Vec<String>,
}

/// A request the agent runs by itself. `when` is the JSON the API speaks (`kind` and its fields).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub title: String,
    pub ask: String,
    #[serde(default)]
    pub scope: String,
    pub when: Value,
    /// `when` in words.
    pub text: String,
    pub enabled: bool,
    #[serde(default)]
    pub grants: Grants,
    pub by: Option<Actor>,
    #[serde(default)]
    pub by_agent: bool,
    /// Unix milliseconds, or none when it runs no more.
    pub next: Option<i64>,
    pub last: Option<i64>,
    /// Why it did not run when it was due.
    pub note: Option<String>,
}

/// One time a schedule runs.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Occurrence {
    pub schedule: String,
    pub at: i64,
}

/// What `GET /agent/schedules` answers.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SchedulePage {
    pub schedules: Vec<Schedule>,
    pub occurrences: Vec<Occurrence>,
    /// The most the caller may let a schedule do.
    pub may_grant: Grants,
    /// Whether this workspace's agent has the browser.
    pub browser: bool,
}

/// A run of the agent, or the next time of a schedule, with where it stands.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Task {
    /// A run's id, or `schedule:<id>` for a time to come.
    pub id: String,
    /// `run` or `schedule`.
    pub kind: String,
    /// `scheduled`, `running`, `needs_action`, `done` or `failed`.
    pub status: String,
    pub title: String,
    pub ask: String,
    /// Unix milliseconds: when it started, or when it is due.
    pub at: i64,
    pub by: Option<Actor>,
    /// Why it needs a person now.
    pub needs: Option<String>,
    pub question: Option<Question>,
    pub error: Option<String>,
    pub schedule: Option<Origin>,
    /// A schedule's times, in words.
    #[serde(default)]
    pub when: Option<String>,
    /// Changes of its plan nobody applied.
    #[serde(default)]
    pub changes: usize,
}

impl Task {
    pub fn is_schedule(&self) -> bool {
        self.kind == "schedule"
    }

    /// What the card is headed with.
    pub fn name(&self) -> &str {
        if self.title.is_empty() {
            &self.ask
        } else {
            &self.title
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct TaskList {
    tasks: Vec<Task>,
}

/// A secret of the vault: everything but its values.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Secret {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub note: String,
    pub sites: Vec<String>,
    /// `ask`: a person says yes each time; `free`: the agent uses it by itself.
    pub agents: String,
    /// The fields that hold a value: `username`, `password`, `value`.
    pub fields: Vec<String>,
    pub used: Option<i64>,
}

/// What the browser of the agents was found to be.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct BrowserFound {
    pub engine: String,
    pub path: Option<String>,
    pub version: Option<String>,
    #[serde(default)]
    pub installable: bool,
}

/// What `GET /api/browser` answers: which browser the agents drive.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct BrowserInfo {
    /// `obscura` or `chrome`.
    pub engine: String,
    pub path: String,
    pub private_network: bool,
    pub found: BrowserFound,
}

/// What `GET /agent` answers: the latest runs and whether the agent can answer at all.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AgentState {
    /// The latest 50 runs, oldest first.
    pub runs: Vec<Run>,
    pub busy: bool,
    /// False when no chat model is configured.
    pub ready: bool,
    pub suggestions: Vec<String>,
    /// The agents plugins bring to the workspace.
    #[serde(default)]
    pub agents: Vec<PluginAgent>,
}

/// An agent a plugin brings: Otake runs it beside the workspace's own.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginAgent {
    /// The plugin's id and the agent's own, joined: `motion:director`.
    pub id: String,
    pub name: String,
    /// What the plugin is called.
    #[serde(default)]
    pub plugin: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub suggestions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Figure {
    pub label: String,
    pub value: u64,
}

/// What waits for a person, and the action it takes: `review` or `transcribe`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Waiting {
    pub title: String,
    pub path: String,
    pub act: String,
}

/// What `GET /briefing` answers: the home screen of a workspace.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Briefing {
    /// Exactly three: action items, spellings to check, not transcribed.
    pub figures: Vec<Figure>,
    pub waiting: Vec<Waiting>,
    pub since: Vec<Revision>,
    /// False when `since` is the latest changes rather than the last 24 hours.
    pub recent: bool,
    pub views: Vec<Run>,
    /// The runs of the agent that need a person now.
    #[serde(default)]
    pub tasks: Vec<Task>,
}

/// What `GET /folder` answers: a folder's page.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FolderPage {
    pub path: String,
    pub name: String,
    /// The folder's own note, when it has one.
    pub note: Option<String>,
    pub summary: String,
    pub status: Option<String>,
    pub counts: FolderCounts,
    pub recent: Vec<Revision>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct FolderCounts {
    pub notes: u64,
    pub recordings: u64,
    pub minutes: u64,
    pub files: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LlmTest {
    pub ok: bool,
    pub model: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Daily {
    pub path: String,
    pub created: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Connection {
    pub id: String,
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RemoteWorkspace {
    pub id: String,
    pub name: String,
}

// ----- a server, managed through a connection (docs/api.md: Members, Mail, Storage) -----

/// An account on a server.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Me {
    pub id: String,
    pub name: String,
    pub email: String,
}

/// Who a connection is on its server, and the workspaces it sees there.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ServerInfo {
    pub version: String,
    /// The connection holds an admin token: it may manage members, mail and storage.
    pub admin: bool,
    /// The member the connection is signed in as; `None` for a token.
    #[serde(default)]
    pub user: Option<Me>,
    pub workspaces: Vec<RemoteWorkspace>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MemberRole {
    Editor,
    Viewer,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub email: String,
    pub role: MemberRole,
    pub joined: i64,
    pub last_seen: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Invite {
    pub id: String,
    pub email: String,
    pub role: MemberRole,
    pub created: i64,
    pub expires: i64,
    pub mailed: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Members {
    pub members: Vec<Member>,
    pub invites: Vec<Invite>,
    /// The server has a mail server set up: invitations are mailed.
    pub mail: bool,
}

/// A link the server made for someone (an invitation, a password reset), and whether a mail
/// carried it. Without mail the admin passes the link on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HandedLink {
    #[serde(default)]
    pub invite: Option<Invite>,
    pub link: String,
    pub mailed: bool,
    #[serde(default)]
    pub mail_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MailSecurity {
    Starttls,
    Tls,
    None,
}

/// A server's mail settings as it answers them. The password itself is never returned.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MailSettings {
    pub host: String,
    pub port: u16,
    pub security: MailSecurity,
    pub username: String,
    pub password_set: bool,
    pub from: String,
    pub from_name: String,
    pub public_url: String,
    pub configured: bool,
}

/// What `PUT /api/mail` takes. `password`: `None` keeps the stored one, `""` clears it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MailUpdate {
    pub host: String,
    pub port: u16,
    pub security: MailSecurity,
    pub username: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    pub from: String,
    pub from_name: String,
    pub public_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StorageKind {
    Local,
    S3,
}

/// A server's storage settings as it answers them. The secret key itself is never returned.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StorageSettings {
    pub kind: StorageKind,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub path_style: bool,
    pub access_key: String,
    pub secret_set: bool,
    /// The largest file the server takes, in bytes.
    pub max_upload: u64,
    /// The JSON for the bucket's CORS settings, which browsers need to upload to it.
    pub cors_rule: String,
}

/// What `PUT /api/storage` and its test take. `secret_key`: `None` keeps the stored one.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StorageUpdate {
    pub kind: StorageKind,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub path_style: bool,
    pub access_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_key: Option<String>,
}

/// Whether the bucket took the CORS rule; `message` says why not.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CorsApplied {
    pub applied: bool,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RemoteStatus {
    pub linked: bool,
    pub connection: Option<Connection>,
    pub workspace: Option<RemoteWorkspace>,
    /// `idle`, `syncing`, `offline` or `error`.
    pub state: String,
    pub message: String,
    pub last_sync: Option<i64>,
    pub pending: u64,
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StdioCommand {
    pub command: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct McpTool {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct McpInfo {
    pub http_url: String,
    pub stdio: StdioCommand,
    pub tools: Vec<McpTool>,
}

/// Something changed on the other side.
#[derive(Debug, Clone, PartialEq)]
pub enum Live {
    /// The list of workspaces, or the state of one.
    Workspaces,
    /// What is installed, or an install's progress.
    Requirements,
    /// Files were added, removed or renamed.
    Tree,
    /// A file's content changed.
    File { path: String, mtime: i64 },
    /// Backlinks, generated text or minutes of a file changed.
    Meta { path: String },
    /// Engine, index or media queue state changed.
    Status,
    /// The state of the link to a server changed.
    Remote,
    /// The workspace's settings changed, here or from somewhere else.
    Settings,
    /// What plugins do in the workspace changed: one switched, signed in or out, a link moved on.
    Plugins,
    /// A run of the agent changed: a step, its end, a plan item applied, pinned or deleted.
    Agent { run: String },
    /// The stream was lost and is back: anything may have changed meanwhile.
    Reconnected,
}

impl Live {
    fn parse(name: &str, data: &str) -> Option<Live> {
        let field = |key: &str| {
            serde_json::from_str::<Value>(data)
                .ok()
                .and_then(|value| value.get(key).cloned())
        };
        Some(match name {
            "workspaces" => Live::Workspaces,
            "requirements" => Live::Requirements,
            "tree" => Live::Tree,
            "status" => Live::Status,
            "remote" => Live::Remote,
            "settings" => Live::Settings,
            "plugins" => Live::Plugins,
            "agent" => Live::Agent {
                run: field("run")?.as_str()?.to_owned(),
            },
            "meta" => Live::Meta {
                path: field("path")?.as_str()?.to_owned(),
            },
            "file" => Live::File {
                path: field("path")?.as_str()?.to_owned(),
                mtime: field("mtime")?.as_i64()?,
            },
            _ => return None,
        })
    }
}

// ----- plugins (docs/api.md: Plugins) -------------------------------------------

/// What a plugin runs in: the sandbox, or a program of its own outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Runtime {
    Wasm,
    Native,
}

/// What installing a version means agreeing to. An install or an update sends back the one
/// that was shown.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Approval {
    pub runtime: Runtime,
    pub network: Vec<String>,
    pub files: bool,
    pub scopes: Vec<String>,
    /// It asks the workspace's chat endpoint, with the workspace's key.
    #[serde(default)]
    pub model: bool,
}

/// The parts of a plugin's manifest the UI shows.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub repository: String,
}

/// A newer release of an installed plugin that is waiting to be installed.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Available {
    pub version: String,
    pub asks_more: bool,
    pub approval: Approval,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct InstalledRecord {
    /// The version that runs.
    pub current: String,
    /// The version before it, kept as the way back.
    pub previous: Option<String>,
    pub listed: bool,
    /// The marketplace it was installed from, when it was installed from one.
    #[serde(default)]
    pub marketplace: Option<String>,
    pub automatic: bool,
    pub available: Option<Available>,
    /// Why a newer release is not offered, or why an update failed.
    pub note: Option<String>,
}

/// One setting of an installed plugin. A secret is never answered: `set` says whether there is one.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct InstalledSetting {
    pub key: String,
    pub label: String,
    pub hint: Option<String>,
    pub secret: bool,
    pub set: bool,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Installed {
    pub manifest: Manifest,
    pub record: InstalledRecord,
    pub settings: Vec<InstalledSetting>,
}

/// A plugin as a marketplace lists it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Listed {
    pub name: String,
    pub repository: String,
    /// One line.
    pub description: String,
    /// A few paragraphs of plain text.
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub version: Option<String>,
    /// Paths in the marketplace's repository, read with [`Api::marketplace_picture`].
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub screenshots: Vec<String>,
    #[serde(default)]
    pub homepage: Option<String>,
}

/// A repository that lists plugins. `official` is the one Otake keeps.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Marketplace {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub repository: String,
    pub official: bool,
    /// Read with a token. The token itself is never answered.
    #[serde(default)]
    pub private: bool,
    /// Why its list could not be read now; what it lists is then what was read before.
    #[serde(default)]
    pub error: Option<String>,
    pub plugins: Vec<Listed>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PluginsAnswer {
    pub installed: Vec<Installed>,
    #[serde(default)]
    pub marketplaces: Vec<Marketplace>,
    /// What a server from before there were marketplaces answers: its reviewed plugins.
    #[serde(default)]
    listed: Vec<Listed>,
}

impl PluginsAnswer {
    /// The answer of an older server as one marketplace, Otake's own.
    pub fn with_marketplaces(mut self) -> PluginsAnswer {
        if self.marketplaces.is_empty() && !self.listed.is_empty() {
            self.marketplaces.push(Marketplace {
                id: "official".into(),
                name: "Otake marketplace".into(),
                description: String::new(),
                repository: String::new(),
                official: true,
                private: false,
                error: None,
                plugins: std::mem::take(&mut self.listed),
            });
        }
        self
    }
}

/// The newest release of a repository that this Otake can install, read and checked.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Offer {
    pub manifest: Manifest,
    pub approval: Approval,
    pub listed: bool,
    /// The marketplace that lists it, when one does.
    #[serde(default)]
    pub marketplace: Option<String>,
    pub notes: Option<String>,
}

/// A folder of a plugin's store, as a link, a browse answer or a find answer names it.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct StoreFolder {
    pub id: String,
    pub name: String,
    /// A place to open and choose from, which is not linked itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub container: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StoreFolders {
    pub folders: Vec<StoreFolder>,
}

/// Where a workspace folder is kept in step with a plugin's store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkState {
    Idle,
    Syncing,
    Failed,
    /// The server this workspace is linked to runs the link.
    Elsewhere,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FolderLink {
    pub id: String,
    /// The workspace folder; "" is all of it.
    pub folder: String,
    pub remote: StoreFolder,
    pub state: LinkState,
    pub pending: u64,
    pub message: Option<String>,
    /// Unix milliseconds.
    pub last_sync: Option<i64>,
}

/// Where a view is drawn: a settings page, a line of status, a card on home, a file's menu, or a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewPlace {
    Settings,
    Status,
    Home,
    File,
    Page,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ViewRef {
    pub id: String,
    pub title: String,
    pub place: ViewPlace,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PluginAccount {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PluginAuth {
    /// The admin filled in the OAuth client id and secret.
    pub ready: bool,
    /// The address the OAuth client has to allow.
    pub redirect_uri: String,
    pub account: Option<PluginAccount>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PluginProvides {
    pub connector: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PluginPermissions {
    pub files: bool,
}

/// A plugin as one workspace has it: on or off, its folders, its links and its views.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct WorkspacePlugin {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub provides: PluginProvides,
    pub permissions: PluginPermissions,
    pub enabled: bool,
    /// The folders of the workspace handed to the plugin; "" is all of it.
    pub folders: Vec<String>,
    pub links: Vec<FolderLink>,
    pub views: Vec<ViewRef>,
    /// Why the plugin does not run, when it is on and does not.
    pub problem: Option<String>,
    pub auth: Option<PluginAuth>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct WorkspacePlugins {
    pub plugins: Vec<WorkspacePlugin>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SignIn {
    /// Open it in a browser.
    pub url: String,
}

/// A field's value: text, or a switch.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum FieldValue {
    Text(String),
    Flag(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    Text,
    Secret,
    Select,
    Toggle,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FieldOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ViewField {
    pub key: String,
    pub label: String,
    pub kind: FieldKind,
    pub value: FieldValue,
    pub options: Vec<FieldOption>,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ViewAction {
    pub id: String,
    pub label: String,
    /// The question to ask before the action runs, if any.
    pub confirm: Option<String>,
    pub primary: bool,
}

/// A view of a plugin: data drawn by the app with the parts it has.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct View {
    pub title: String,
    pub blocks: Vec<Block>,
    pub fields: Vec<ViewField>,
    pub actions: Vec<ViewAction>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ActionAnswer {
    pub message: Option<String>,
    /// The view again, when the action changed what it shows.
    pub view: Option<View>,
}

// ----- errors --------------------------------------------------------------

/// Why a call failed, in the API's own terms: `code` is `not_found`,
/// `conflict`, `invalid`, `unavailable`, … and `unreachable` when the app
/// did not answer at all.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub message: String,
}

impl ApiError {
    fn unreachable(error: impl fmt::Display) -> ApiError {
        ApiError {
            status: 0,
            code: "unreachable".into(),
            message: format!("Otake did not answer: {error}"),
        }
    }

    fn disk(error: std::io::Error) -> ApiError {
        ApiError {
            status: 0,
            code: "disk".into(),
            message: format!("The file could not be written: {error}"),
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApiError {}

pub type ApiResult<T> = Result<T, ApiError>;

/// A call in flight. Dropping it does not cancel the request.
pub type Call<T> = Pin<Box<dyn Future<Output = ApiResult<T>> + Send>>;

// ----- the client ----------------------------------------------------------

enum Body {
    None,
    Json(Value),
    Bytes { bytes: Vec<u8>, mime: String },
}

/// How long the stream of changes waits before it connects again.
const RECONNECT: Duration = Duration::from_secs(2);

/// What the server answered about the pages of a Word or PowerPoint file.
pub enum PagesAnswer {
    /// The PDF.
    Ready(Vec<u8>),
    /// Still being made: what the server is doing.
    Pending(String),
}

#[derive(Clone)]
pub struct Api {
    http: reqwest::Client,
    base: Arc<str>,
    token: Arc<str>,
    runtime: Handle,
}

impl Api {
    /// A client of the Otake at `url`, which `token` opens.
    pub fn new(url: &str, token: &str, runtime: Handle) -> Api {
        Api {
            http: reqwest::Client::new(),
            base: url.trim_end_matches('/').into(),
            token: token.into(),
            runtime,
        }
    }

    fn send(
        &self,
        method: Method,
        path: String,
        query: Vec<(&'static str, String)>,
        body: Body,
    ) -> impl Future<Output = ApiResult<Vec<u8>>> + Send + 'static {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.token);
        if !query.is_empty() {
            request = request.query(&query);
        }
        request = match body {
            Body::None => request,
            Body::Json(value) => request.json(&value),
            Body::Bytes { bytes, mime } => request
                .header(reqwest::header::CONTENT_TYPE, mime)
                .body(bytes),
        };
        let answer = self.runtime.spawn(async move {
            let response = request.send().await.map_err(ApiError::unreachable)?;
            let status = response.status();
            let bytes = response.bytes().await.map_err(ApiError::unreachable)?;
            if status.is_success() {
                return Ok(bytes.to_vec());
            }
            let told: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            let text = |key: &str| told.get(key).and_then(Value::as_str).map(str::to_owned);
            Err(ApiError {
                status: status.as_u16(),
                code: text("error").unwrap_or_else(|| "internal".into()),
                message: text("message")
                    .unwrap_or_else(|| format!("Request failed ({})", status.as_u16())),
            })
        });
        async move { answer.await.map_err(ApiError::unreachable)? }
    }

    fn call<T: DeserializeOwned + Send + 'static>(
        &self,
        method: Method,
        path: String,
        query: Vec<(&'static str, String)>,
        body: Body,
    ) -> Call<T> {
        let sent = self.send(method, path, query, body);
        Box::pin(async move {
            let bytes = sent.await?;
            // 204 and empty answers read as `null`, which is `()`.
            let json: &[u8] = if bytes.is_empty() { b"null" } else { &bytes };
            serde_json::from_slice(json).map_err(|e| ApiError {
                status: 200,
                code: "internal".into(),
                message: format!("Otake answered something unexpected: {e}"),
            })
        })
    }

    fn get<T: DeserializeOwned + Send + 'static>(&self, path: String) -> Call<T> {
        self.call(Method::GET, path, Vec::new(), Body::None)
    }

    fn get_with<T: DeserializeOwned + Send + 'static>(
        &self,
        path: String,
        query: Vec<(&'static str, String)>,
    ) -> Call<T> {
        self.call(Method::GET, path, query, Body::None)
    }

    fn post<T: DeserializeOwned + Send + 'static>(&self, path: String, json: Value) -> Call<T> {
        self.call(Method::POST, path, Vec::new(), Body::Json(json))
    }

    fn of(workspace: &str, suffix: &str) -> String {
        format!("/api/w/{workspace}{suffix}")
    }

    fn at(path: &str) -> Vec<(&'static str, String)> {
        vec![("path", path.to_owned())]
    }

    // ----- app ---------------------------------------------------------------

    pub fn app(&self) -> Call<AppInfo> {
        self.get("/api/app".into())
    }

    pub fn fs(&self, path: Option<&str>) -> Call<FsListing> {
        let query = path.map(Self::at).unwrap_or_default();
        self.get_with("/api/fs".into(), query)
    }

    pub fn mcp_info(&self) -> Call<McpInfo> {
        self.get("/api/mcp".into())
    }

    // ----- workspaces ---------------------------------------------------------

    pub fn create_workspace(&self, name: &str, parent: Option<&str>) -> Call<WorkspaceInfo> {
        self.post(
            "/api/workspaces".into(),
            json!({"name": name, "parent": parent}),
        )
    }

    pub fn open_workspace_path(&self, path: &str) -> Call<WorkspaceInfo> {
        self.post("/api/workspaces/open".into(), json!({"path": path}))
    }

    pub fn close_workspace(&self, id: &str) -> Call<()> {
        self.call(Method::POST, Self::of(id, "/close"), Vec::new(), Body::None)
    }

    pub fn forget_workspace(&self, id: &str) -> Call<()> {
        self.call(
            Method::DELETE,
            format!("/api/workspaces/{id}"),
            Vec::new(),
            Body::None,
        )
    }

    // ----- requirements -------------------------------------------------------

    pub fn requirements(&self) -> Call<Vec<Requirement>> {
        self.get("/api/requirements".into())
    }

    pub fn install_requirement(&self, id: &str, model: Option<&str>) -> Call<()> {
        let body = match model {
            Some(model) => json!({"model": model}),
            None => json!({}),
        };
        self.post(format!("/api/requirements/{id}/install"), body)
    }

    // ----- access tokens ------------------------------------------------------

    pub fn tokens(&self) -> Call<Vec<Token>> {
        self.get("/api/tokens".into())
    }

    pub fn create_token(&self, name: &str, role: TokenRole) -> Call<Token> {
        self.post("/api/tokens".into(), json!({"name": name, "role": role}))
    }

    pub fn delete_token(&self, id: &str) -> Call<()> {
        self.call(
            Method::DELETE,
            format!("/api/tokens/{id}"),
            Vec::new(),
            Body::None,
        )
    }

    // ----- servers ------------------------------------------------------------

    pub fn connections(&self) -> Call<Vec<Connection>> {
        self.get("/api/connections".into())
    }

    pub fn add_connection(&self, url: &str, token: &str, name: Option<&str>) -> Call<Connection> {
        self.post(
            "/api/connections".into(),
            json!({"url": url, "token": token, "name": name}),
        )
    }

    /// Connects this Otake to the server at `url` with an account's email and
    /// password. The server answers with a personal token, which is kept.
    pub fn add_connection_with_password(
        &self,
        url: &str,
        email: &str,
        password: &str,
        name: Option<&str>,
    ) -> Call<Connection> {
        self.post(
            "/api/connections".into(),
            json!({"url": url, "email": email, "password": password, "name": name}),
        )
    }

    /// The server of a connection moved to another address.
    pub fn move_connection(&self, id: &str, url: &str) -> Call<Connection> {
        self.put(format!("/api/connections/{id}"), json!({"url": url}))
    }

    pub fn remove_connection(&self, id: &str) -> Call<()> {
        self.call(
            Method::DELETE,
            format!("/api/connections/{id}"),
            Vec::new(),
            Body::None,
        )
    }

    // ----- a server, through a connection --------------------------------------
    //
    // These reach the server behind `connection` with the sign-in kept for it. The server
    // answers 403 when that sign-in is not its admin's.

    fn on_server(connection: &str, path: &str) -> String {
        format!("/api/connections/{connection}/server/api{path}")
    }

    fn put<T: DeserializeOwned + Send + 'static>(&self, path: String, json: Value) -> Call<T> {
        self.call(Method::PUT, path, Vec::new(), Body::Json(json))
    }

    fn remove<T: DeserializeOwned + Send + 'static>(&self, path: String) -> Call<T> {
        self.call(Method::DELETE, path, Vec::new(), Body::None)
    }

    pub fn server_info(&self, connection: &str) -> Call<ServerInfo> {
        self.get(Api::on_server(connection, "/app"))
    }

    pub fn server_members(&self, connection: &str, workspace: &str) -> Call<Members> {
        self.get(Api::on_server(
            connection,
            &format!("/w/{workspace}/members"),
        ))
    }

    /// Invites `email` into the workspace. Inviting an address again replaces its link.
    pub fn invite_member(
        &self,
        connection: &str,
        workspace: &str,
        email: &str,
        role: MemberRole,
    ) -> Call<HandedLink> {
        self.post(
            Api::on_server(connection, &format!("/w/{workspace}/members/invite")),
            json!({"email": email, "role": role}),
        )
    }

    pub fn resend_invite(
        &self,
        connection: &str,
        workspace: &str,
        invite: &str,
    ) -> Call<HandedLink> {
        self.post(
            Api::on_server(
                connection,
                &format!("/w/{workspace}/members/invite/{invite}/resend"),
            ),
            Value::Null,
        )
    }

    pub fn revoke_invite(&self, connection: &str, workspace: &str, invite: &str) -> Call<()> {
        self.remove(Api::on_server(
            connection,
            &format!("/w/{workspace}/members/invite/{invite}"),
        ))
    }

    pub fn set_member_role(
        &self,
        connection: &str,
        workspace: &str,
        user: &str,
        role: MemberRole,
    ) -> Call<Member> {
        self.put(
            Api::on_server(connection, &format!("/w/{workspace}/members/{user}")),
            json!({"role": role}),
        )
    }

    /// Takes the member out of the workspace. An account left in no workspace is deleted.
    pub fn remove_member(&self, connection: &str, workspace: &str, user: &str) -> Call<()> {
        self.remove(Api::on_server(
            connection,
            &format!("/w/{workspace}/members/{user}"),
        ))
    }

    /// A link for the member to choose a new password.
    pub fn reset_member_password(
        &self,
        connection: &str,
        workspace: &str,
        user: &str,
    ) -> Call<HandedLink> {
        self.post(
            Api::on_server(connection, &format!("/w/{workspace}/members/{user}/reset")),
            Value::Null,
        )
    }

    pub fn server_mail(&self, connection: &str) -> Call<MailSettings> {
        self.get(Api::on_server(connection, "/mail"))
    }

    pub fn save_server_mail(&self, connection: &str, mail: &MailUpdate) -> Call<MailSettings> {
        self.put(Api::on_server(connection, "/mail"), json!(mail))
    }

    /// Sends a test mail to `to`; the error carries the mail server's answer.
    pub fn test_server_mail(&self, connection: &str, to: &str) -> Call<()> {
        self.post(Api::on_server(connection, "/mail/test"), json!({"to": to}))
    }

    pub fn server_storage(&self, connection: &str) -> Call<StorageSettings> {
        self.get(Api::on_server(connection, "/storage"))
    }

    /// Saves the storage settings. With S3 the server checks the bucket first and stores
    /// nothing when the check fails; the error carries the store's answer.
    pub fn save_server_storage(
        &self,
        connection: &str,
        storage: &StorageUpdate,
    ) -> Call<StorageSettings> {
        self.put(Api::on_server(connection, "/storage"), json!(storage))
    }

    /// Writes, reads and deletes one small object with these settings, saved or not.
    pub fn test_server_storage(&self, connection: &str, storage: &StorageUpdate) -> Call<()> {
        self.post(Api::on_server(connection, "/storage/test"), json!(storage))
    }

    /// Sets the CORS rule on the bucket of the saved settings.
    pub fn apply_server_cors(&self, connection: &str) -> Call<CorsApplied> {
        self.post(Api::on_server(connection, "/storage/cors"), Value::Null)
    }

    pub fn remote_workspaces(&self, connection: &str) -> Call<Vec<RemoteWorkspace>> {
        self.get(format!("/api/connections/{connection}/workspaces"))
    }

    pub fn clone_workspace(
        &self,
        connection: &str,
        workspace: &str,
        parent: &str,
    ) -> Call<WorkspaceInfo> {
        self.post(
            format!("/api/connections/{connection}/clone"),
            json!({"workspace": workspace, "parent": parent}),
        )
    }

    // ----- settings, status, link to a server -----------------------------------

    pub fn settings(&self, ws: &str) -> Call<Settings> {
        self.get(Self::of(ws, "/settings"))
    }

    pub fn save_settings(&self, ws: &str, settings: &Settings) -> Call<Settings> {
        self.call(
            Method::PUT,
            Self::of(ws, "/settings"),
            Vec::new(),
            Body::Json(settings.0.clone()),
        )
    }

    /// Ask the chat model for one word, with unsaved endpoint fields on top.
    pub fn test_llm(&self, ws: &str, overrides: Value) -> Call<LlmTest> {
        self.post(Self::of(ws, "/llm/test"), overrides)
    }

    pub fn status(&self, ws: &str) -> Call<Status> {
        self.get(Self::of(ws, "/status"))
    }

    pub fn reindex(&self, ws: &str, full: bool) -> Call<()> {
        self.post(Self::of(ws, "/reindex"), json!({"full": full}))
    }

    pub fn remote(&self, ws: &str) -> Call<RemoteStatus> {
        self.get(Self::of(ws, "/remote"))
    }

    pub fn link_remote(
        &self,
        ws: &str,
        connection: &str,
        workspace: Option<&str>,
    ) -> Call<RemoteStatus> {
        self.call(
            Method::PUT,
            Self::of(ws, "/remote"),
            Vec::new(),
            Body::Json(json!({"connection": connection, "workspace": workspace})),
        )
    }

    pub fn unlink_remote(&self, ws: &str) -> Call<()> {
        self.call(
            Method::DELETE,
            Self::of(ws, "/remote"),
            Vec::new(),
            Body::None,
        )
    }

    pub fn sync_remote(&self, ws: &str) -> Call<()> {
        self.call(
            Method::POST,
            Self::of(ws, "/remote/sync"),
            Vec::new(),
            Body::None,
        )
    }

    // ----- files --------------------------------------------------------------

    pub fn tree(&self, ws: &str) -> Call<Tree> {
        self.get(Self::of(ws, "/tree"))
    }

    pub fn note(&self, ws: &str, path: &str) -> Call<Note> {
        self.get_with(Self::of(ws, "/note"), Self::at(path))
    }

    /// Save a note. With `base_mtime`, a file that changed on disk since is
    /// not overwritten: the call fails with `conflict`.
    pub fn save_note(
        &self,
        ws: &str,
        path: &str,
        content: &str,
        base_mtime: Option<i64>,
    ) -> Call<SavedNote> {
        let body = match base_mtime {
            Some(mtime) => json!({"content": content, "base_mtime": mtime}),
            None => json!({"content": content}),
        };
        self.call(
            Method::PUT,
            Self::of(ws, "/note"),
            Self::at(path),
            Body::Json(body),
        )
    }

    pub fn create_note(&self, ws: &str, path: &str, content: Option<&str>) -> Call<Entry> {
        let body = match content {
            Some(content) => json!({"path": path, "content": content}),
            None => json!({"path": path}),
        };
        self.post(Self::of(ws, "/note"), body)
    }

    pub fn create_folder(&self, ws: &str, path: &str) -> Call<Entry> {
        self.post(Self::of(ws, "/folder"), json!({"path": path}))
    }

    pub fn move_entry(&self, ws: &str, from: &str, to: &str) -> Call<MoveResult> {
        self.post(Self::of(ws, "/move"), json!({"from": from, "to": to}))
    }

    pub fn delete_entry(&self, ws: &str, path: &str) -> Call<()> {
        self.call(
            Method::DELETE,
            Self::of(ws, "/entry"),
            Self::at(path),
            Body::None,
        )
    }

    /// Store a file in `dir` (the attachments folder when `None`) under
    /// `name`, or the next free name.
    pub fn upload(
        &self,
        ws: &str,
        dir: Option<&str>,
        name: &str,
        bytes: Vec<u8>,
        mime: &str,
    ) -> Call<Entry> {
        let mut query = vec![("name", name.to_owned())];
        if let Some(dir) = dir {
            query.push(("dir", dir.to_owned()));
        }
        self.call(
            Method::POST,
            Self::of(ws, "/upload"),
            query,
            Body::Bytes {
                bytes,
                mime: mime.to_owned(),
            },
        )
    }

    /// The pages of a Word or PowerPoint file as a PDF, or what the server is doing to
    /// make them.
    pub fn pages(&self, ws: &str, path: &str) -> Call<PagesAnswer> {
        let request = self
            .http
            .get(format!("{}{}", self.base, Self::of(ws, "/pages")))
            .bearer_auth(&self.token)
            .query(&Self::at(path));
        let answer = self.runtime.spawn(async move {
            let response = request.send().await.map_err(ApiError::unreachable)?;
            let status = response.status();
            let bytes = response.bytes().await.map_err(ApiError::unreachable)?;
            let told = || serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
            let text =
                |told: &Value, key: &str| told.get(key).and_then(Value::as_str).map(str::to_owned);
            if status == reqwest::StatusCode::ACCEPTED {
                let message = text(&told(), "message");
                return Ok(PagesAnswer::Pending(
                    message.unwrap_or_else(|| "Preparing the pages".into()),
                ));
            }
            if status.is_success() {
                return Ok(PagesAnswer::Ready(bytes.to_vec()));
            }
            let told = told();
            Err(ApiError {
                status: status.as_u16(),
                code: text(&told, "error").unwrap_or_else(|| "internal".into()),
                message: text(&told, "message")
                    .unwrap_or_else(|| format!("Request failed ({})", status.as_u16())),
            })
        });
        Box::pin(async move { answer.await.map_err(ApiError::unreachable)? })
    }

    /// The bytes of a file of the workspace.
    pub fn raw(&self, ws: &str, path: &str) -> Call<Vec<u8>> {
        Box::pin(self.send(
            Method::GET,
            Self::of(ws, "/raw"),
            Self::at(path),
            Body::None,
        ))
    }

    /// The bytes at a web address a note shows (a picture on the web), read
    /// without the workspace's token: no credentials leave the app.
    pub fn fetch_url(&self, url: &str) -> Call<Vec<u8>> {
        let request = self.http.get(url);
        let answer = self.runtime.spawn(async move {
            let response = request.send().await.map_err(ApiError::unreachable)?;
            let status = response.status();
            if !status.is_success() {
                return Err(ApiError {
                    status: status.as_u16(),
                    code: "internal".into(),
                    message: format!("The picture could not be loaded ({}).", status.as_u16()),
                });
            }
            let bytes = response.bytes().await.map_err(ApiError::unreachable)?;
            Ok(bytes.to_vec())
        });
        Box::pin(async move { answer.await.map_err(ApiError::unreachable)? })
    }

    /// The response to a read of a file of the workspace, for the relay that
    /// feeds a player. `range` is the request's `Range` header, when there is one.
    /// The body is read as it arrives.
    pub fn file_response(
        &self,
        ws: &str,
        path: &str,
        range: Option<String>,
    ) -> Call<reqwest::Response> {
        let mut request = self
            .http
            .get(format!("{}{}", self.base, Self::of(ws, "/raw")))
            .query(&Self::at(path))
            .bearer_auth(&self.token);
        if let Some(range) = range {
            request = request.header(reqwest::header::RANGE, range);
        }
        let answer = self
            .runtime
            .spawn(async move { request.send().await.map_err(ApiError::unreachable) });
        Box::pin(async move { answer.await.map_err(ApiError::unreachable)? })
    }

    /// Writes the bytes of a file of the workspace to `dest` as they arrive, so
    /// that a large file is never held in memory. Returns the bytes written.
    pub fn save_raw(&self, ws: &str, path: &str, dest: PathBuf) -> Call<u64> {
        let request = self
            .http
            .get(format!("{}{}", self.base, Self::of(ws, "/raw")))
            .query(&Self::at(path))
            .bearer_auth(&self.token);
        let answer = self.runtime.spawn(async move {
            let mut response = request.send().await.map_err(ApiError::unreachable)?;
            let status = response.status();
            if !status.is_success() {
                return Err(ApiError {
                    status: status.as_u16(),
                    code: "internal".into(),
                    message: format!("Request failed ({})", status.as_u16()),
                });
            }
            let mut file = tokio::fs::File::create(&dest)
                .await
                .map_err(ApiError::disk)?;
            let copied = Self::copy_body(&mut response, &mut file).await;
            drop(file);
            if copied.is_err() {
                // A partly written file is not a download.
                let _ = tokio::fs::remove_file(&dest).await;
            }
            copied
        });
        Box::pin(async move { answer.await.map_err(ApiError::unreachable)? })
    }

    async fn copy_body(
        response: &mut reqwest::Response,
        file: &mut tokio::fs::File,
    ) -> ApiResult<u64> {
        let mut written = 0;
        while let Some(chunk) = response.chunk().await.map_err(ApiError::unreachable)? {
            file.write_all(&chunk).await.map_err(ApiError::disk)?;
            written += chunk.len() as u64;
        }
        file.flush().await.map_err(ApiError::disk)?;
        Ok(written)
    }

    /// A note as a Word, PDF or Excel file (`format`: `docx`, `pdf` or `xlsx`): the file's bytes.
    pub fn export_note(&self, ws: &str, path: &str, format: &str) -> Call<Vec<u8>> {
        let mut query = Self::at(path);
        query.push(("format", format.to_owned()));
        Box::pin(self.send(Method::GET, Self::of(ws, "/export"), query, Body::None))
    }

    pub fn meta(&self, ws: &str, path: &str) -> Call<FileMeta> {
        self.get_with(Self::of(ws, "/meta"), Self::at(path))
    }

    /// The saved states of one file, newest first.
    pub fn revisions(&self, ws: &str, path: &str) -> Call<Vec<Revision>> {
        let mut query = Self::at(path);
        query.push(("limit", "50".to_owned()));
        self.get_with(Self::of(ws, "/history"), query)
    }

    pub fn revision(&self, ws: &str, id: &str) -> Call<RevisionContent> {
        self.get(Self::of(ws, &format!("/history/{id}")))
    }

    /// Writes the content of a revision back as a new revision of its file.
    pub fn restore_revision(&self, ws: &str, id: &str) -> Call<Restored> {
        self.call(
            Method::POST,
            Self::of(ws, &format!("/history/{id}/restore")),
            Vec::new(),
            Body::None,
        )
    }

    /// What the links written in the note at `from` point to.
    pub fn resolve(&self, ws: &str, from: &str, links: &[String]) -> Call<Resolution> {
        self.post(
            Self::of(ws, "/resolve"),
            json!({"from": from, "links": links}),
        )
    }

    pub fn process_media(&self, ws: &str, path: &str) -> Call<()> {
        self.post(Self::of(ws, "/media/process"), json!({"path": path}))
    }

    pub fn set_speakers(
        &self,
        ws: &str,
        path: &str,
        names: &BTreeMap<String, String>,
    ) -> Call<FileMeta> {
        self.call(
            Method::PUT,
            Self::of(ws, "/speakers"),
            Self::at(path),
            Body::Json(json!({"names": names})),
        )
    }

    /// Accepts, dismisses and replaces spellings in a recording's transcript; answers its new meta.
    pub fn correct_spelling(
        &self,
        ws: &str,
        path: &str,
        replace: &[Replacement],
        dismiss: &[String],
        remember: bool,
    ) -> Call<FileMeta> {
        self.call(
            Method::POST,
            Self::of(ws, "/spelling"),
            Self::at(path),
            Body::Json(json!({"replace": replace, "dismiss": dismiss, "remember": remember})),
        )
    }

    pub fn terms(&self, ws: &str) -> Call<Terms> {
        self.get(Self::of(ws, "/terms"))
    }

    /// Stores the terms of the workspace; answers them as they are stored.
    pub fn set_terms(&self, ws: &str, terms: &[Term]) -> Call<Terms> {
        self.put(Self::of(ws, "/terms"), json!({"terms": terms}))
    }

    pub fn minutes(&self, ws: &str, path: &str) -> Call<()> {
        self.post(Self::of(ws, "/minutes"), json!({"path": path}))
    }

    pub fn daily(&self, ws: &str) -> Call<Daily> {
        self.call(Method::POST, Self::of(ws, "/daily"), Vec::new(), Body::None)
    }

    // ----- knowledge ----------------------------------------------------------

    pub fn search(
        &self,
        ws: &str,
        query: &str,
        mode: SearchMode,
        limit: u32,
    ) -> Call<SearchResponse> {
        self.get_with(
            Self::of(ws, "/search"),
            vec![
                ("q", query.to_owned()),
                ("mode", mode.name().to_owned()),
                ("limit", limit.to_string()),
            ],
        )
    }

    pub fn similar(&self, ws: &str, path: &str, limit: u32) -> Call<Vec<Hit>> {
        let hits: Call<Hits> = self.get_with(
            Self::of(ws, "/similar"),
            vec![("path", path.to_owned()), ("limit", limit.to_string())],
        );
        Box::pin(async move { Ok(hits.await?.hits) })
    }

    pub fn tags(&self, ws: &str) -> Call<Vec<TagCount>> {
        self.get(Self::of(ws, "/tags"))
    }

    pub fn tag(&self, ws: &str, name: &str) -> Call<Vec<TagNote>> {
        self.get_with(Self::of(ws, "/tag"), vec![("name", name.to_owned())])
    }

    pub fn graph(&self, ws: &str) -> Call<Graph> {
        self.get(Self::of(ws, "/graph"))
    }

    /// The page of a folder: its note, its counts and what changed in it lately.
    pub fn folder(&self, ws: &str, path: &str) -> Call<FolderPage> {
        self.get_with(Self::of(ws, "/folder"), Self::at(path))
    }

    /// The home screen of a workspace.
    pub fn briefing(&self, ws: &str) -> Call<Briefing> {
        self.get(Self::of(ws, "/briefing"))
    }

    // ----- the agent ----------------------------------------------------------

    pub fn agent(&self, ws: &str) -> Call<AgentState> {
        self.get(Self::of(ws, "/agent"))
    }

    /// Asks an agent. `scope` is "" for the whole workspace, else a folder path;
    /// `attachments` are files of the workspace the request is about; `agent` is "" for the
    /// workspace's own agent, else the id of one a plugin brings.
    pub fn start_run(
        &self,
        ws: &str,
        ask: &str,
        scope: &str,
        attachments: &[String],
        agent: &str,
    ) -> Call<Run> {
        let body = match agent {
            "" => json!({"ask": ask, "scope": scope, "attachments": attachments}),
            agent => json!({"ask": ask, "attachments": attachments, "agent": agent}),
        };
        self.post(Self::of(ws, "/agent/runs"), body)
    }

    /// One change of a run's plan in full: what it writes or sends.
    pub fn plan_item(&self, ws: &str, run: &str, item: usize) -> Call<Vec<PlanPart>> {
        let call: Call<PlanFull> =
            self.get(Self::of(ws, &format!("/agent/runs/{run}/plan/{item}")));
        Box::pin(async move { Ok(call.await?.parts) })
    }

    /// Applies the plan items at `items` (their indexes); the others are skipped.
    pub fn apply_run(&self, ws: &str, run: &str, items: &[usize]) -> Call<Run> {
        self.post(
            Self::of(ws, &format!("/agent/runs/{run}/apply")),
            json!({"items": items}),
        )
    }

    pub fn pin_run(&self, ws: &str, run: &str, pinned: bool) -> Call<Run> {
        self.put(
            Self::of(ws, &format!("/agent/runs/{run}/pin")),
            json!({"pinned": pinned}),
        )
    }

    /// Takes a run out of the agent's history; a pinned view leaves home with it.
    pub fn delete_run(&self, ws: &str, run: &str) -> Call<()> {
        self.call(
            Method::DELETE,
            Self::of(ws, &format!("/agent/runs/{run}")),
            Vec::new(),
            Body::None,
        )
    }

    /// Answers what a run stopped to ask: yes or no.
    pub fn answer_run(&self, ws: &str, run: &str, allow: bool) -> Call<()> {
        self.post(
            Self::of(ws, &format!("/agent/runs/{run}/answer")),
            json!({"allow": allow}),
        )
    }

    /// Nothing more is wanted of what the run left to do.
    pub fn dismiss_run(&self, ws: &str, run: &str) -> Call<Run> {
        self.post(
            Self::of(ws, &format!("/agent/runs/{run}/dismiss")),
            json!({}),
        )
    }

    /// A picture a run's browser took, as PNG.
    pub fn run_shot(&self, ws: &str, run: &str, file: &str) -> Call<Vec<u8>> {
        Box::pin(self.send(
            Method::GET,
            Self::of(ws, &format!("/agent/runs/{run}/shots/{file}")),
            Vec::new(),
            Body::None,
        ))
    }

    /// Every run and every coming time of a schedule, with where each stands.
    pub fn tasks(&self, ws: &str) -> Call<Vec<Task>> {
        let call: Call<TaskList> = self.get(Self::of(ws, "/agent/tasks"));
        Box::pin(async move { Ok(call.await?.tasks) })
    }

    /// The schedules, and the times they run between `from` and `to` (unix milliseconds).
    pub fn schedules(&self, ws: &str, from: i64, to: i64) -> Call<SchedulePage> {
        self.get_with(
            Self::of(ws, "/agent/schedules"),
            vec![("from", from.to_string()), ("to", to.to_string())],
        )
    }

    /// Makes a schedule (`id` none) or changes one. `draft` names what is set.
    pub fn save_schedule(&self, ws: &str, id: Option<&str>, draft: Value) -> Call<Schedule> {
        match id {
            Some(id) => self.put(Self::of(ws, &format!("/agent/schedules/{id}")), draft),
            None => self.post(Self::of(ws, "/agent/schedules"), draft),
        }
    }

    pub fn delete_schedule(&self, ws: &str, id: &str) -> Call<()> {
        self.remove(Self::of(ws, &format!("/agent/schedules/{id}")))
    }

    /// Runs a schedule now, as it would run at its time.
    pub fn run_schedule(&self, ws: &str, id: &str) -> Call<Run> {
        self.post(
            Self::of(ws, &format!("/agent/schedules/{id}/run")),
            json!({}),
        )
    }

    // ----- the vault and the agents' browser ------------------------------------

    pub fn vault(&self, ws: &str) -> Call<Vec<Secret>> {
        self.get(Self::of(ws, "/vault"))
    }

    /// Adds a secret (`id` none) or changes one. A field left out keeps its value.
    pub fn save_secret(&self, ws: &str, id: Option<&str>, draft: Value) -> Call<Secret> {
        match id {
            Some(id) => self.put(Self::of(ws, &format!("/vault/{id}")), draft),
            None => self.post(Self::of(ws, "/vault"), draft),
        }
    }

    pub fn delete_secret(&self, ws: &str, id: &str) -> Call<()> {
        self.remove(Self::of(ws, &format!("/vault/{id}")))
    }

    pub fn browser(&self) -> Call<BrowserInfo> {
        self.get("/api/browser".into())
    }

    pub fn save_browser(
        &self,
        engine: &str,
        path: &str,
        private_network: bool,
    ) -> Call<BrowserInfo> {
        self.put(
            "/api/browser".into(),
            json!({"engine": engine, "path": path, "private_network": private_network}),
        )
    }

    /// The agent's memories of the workspace, newest first.
    pub fn memories(&self, ws: &str) -> Call<Vec<Memory>> {
        self.get(Self::of(ws, "/agent/memory"))
    }

    /// Forgets one memory of the agent.
    pub fn forget_memory(&self, ws: &str, memory: &str) -> Call<()> {
        self.call(
            Method::DELETE,
            Self::of(ws, &format!("/agent/memory/{memory}")),
            Vec::new(),
            Body::None,
        )
    }

    // ----- plugins: the installation (admin) ----------------------------------------

    /// What is installed, and the marketplaces with what they list. `fresh` reads the
    /// marketplaces again now, instead of what the server read within the hour.
    pub fn plugins(&self, fresh: bool) -> Call<PluginsAnswer> {
        let query = if fresh {
            vec![("fresh", "true".to_owned())]
        } else {
            Vec::new()
        };
        self.get_with("/api/plugins".into(), query)
    }

    /// The newest release of `repository` (`owner/name`) that this Otake can install. Read and
    /// checked, not installed. `marketplace` is the one it was chosen from.
    pub fn plugin_offer(&self, repository: &str, marketplace: Option<&str>) -> Call<Offer> {
        let mut query = vec![("repository", repository.to_owned())];
        if let Some(marketplace) = marketplace {
            query.push(("marketplace", marketplace.to_owned()));
        }
        self.get_with("/api/plugins/offer".into(), query)
    }

    /// Installs the release of an offer. `approval` and `marketplace` are the ones the offer
    /// showed.
    pub fn install_plugin(
        &self,
        repository: &str,
        approval: &Approval,
        marketplace: Option<&str>,
    ) -> Call<Installed> {
        self.post(
            "/api/plugins".into(),
            json!({"repository": repository, "approval": approval, "marketplace": marketplace}),
        )
    }

    /// Adds a repository that lists plugins. `token` is for one that is not public; the
    /// server keeps it.
    pub fn add_marketplace(&self, repository: &str, token: Option<&str>) -> Call<Marketplace> {
        self.post(
            "/api/marketplaces".into(),
            json!({"repository": repository, "token": token}),
        )
    }

    /// Takes a marketplace away. What was installed from it stays installed.
    pub fn remove_marketplace(&self, id: &str) -> Call<()> {
        self.remove(format!("/api/marketplaces/{id}"))
    }

    /// The bytes of an icon or a screenshot a marketplace lists.
    pub fn marketplace_picture(&self, id: &str, path: &str) -> Call<Vec<u8>> {
        Box::pin(self.send(
            Method::GET,
            format!("/api/marketplaces/{id}/picture"),
            Self::at(path),
            Body::None,
        ))
    }

    /// Sets whether the plugin updates by itself, and its settings. A setting given as `None`
    /// or `""` is cleared; one that is not in `settings` stays as it is.
    pub fn save_plugin(
        &self,
        id: &str,
        automatic: Option<bool>,
        settings: Option<&BTreeMap<String, Option<String>>>,
    ) -> Call<Installed> {
        let mut body = serde_json::Map::new();
        if let Some(automatic) = automatic {
            body.insert("automatic".into(), json!(automatic));
        }
        if let Some(settings) = settings {
            body.insert("settings".into(), json!(settings));
        }
        self.put(format!("/api/plugins/{id}"), Value::Object(body))
    }

    /// Looks for a newer release now.
    pub fn check_plugin(&self, id: &str) -> Call<Installed> {
        self.post(format!("/api/plugins/{id}/check"), Value::Null)
    }

    /// Installs the newer release that `record.available` names. A release that asks for more
    /// than was approved is refused unless `approval` is exactly what it asks.
    pub fn install_plugin_update(&self, id: &str, approval: Option<&Approval>) -> Call<Installed> {
        let body = match approval {
            Some(approval) => json!({"approval": approval}),
            None => json!({}),
        };
        self.post(format!("/api/plugins/{id}/update"), body)
    }

    /// Runs the version before the current one again.
    pub fn back_plugin(&self, id: &str) -> Call<Installed> {
        self.post(format!("/api/plugins/{id}/back"), Value::Null)
    }

    /// Removes the plugin with every version and its settings.
    pub fn remove_plugin(&self, id: &str) -> Call<()> {
        self.remove(format!("/api/plugins/{id}"))
    }

    // ----- plugins: a workspace -----------------------------------------------------

    pub fn workspace_plugins(&self, ws: &str) -> Call<WorkspacePlugins> {
        self.get(Self::of(ws, "/plugins"))
    }

    /// Switches a plugin on or off, and sets the folders of the workspace handed to it. `""` in
    /// `folders` is all of the workspace.
    pub fn set_workspace_plugin(
        &self,
        ws: &str,
        plugin: &str,
        enabled: Option<bool>,
        folders: Option<&[String]>,
    ) -> Call<WorkspacePlugin> {
        let mut body = serde_json::Map::new();
        if let Some(enabled) = enabled {
            body.insert("enabled".into(), json!(enabled));
        }
        if let Some(folders) = folders {
            body.insert("folders".into(), json!(folders));
        }
        self.put(
            Self::of(ws, &format!("/plugins/{plugin}")),
            Value::Object(body),
        )
    }

    /// Starts the sign-in of the plugin. The caller opens `url` in a browser.
    pub fn plugin_signin(&self, ws: &str, plugin: &str) -> Call<SignIn> {
        self.post(
            Self::of(ws, &format!("/plugins/{plugin}/signin")),
            Value::Null,
        )
    }

    /// Takes the sign-in back at the provider and forgets it. The files stay.
    pub fn plugin_signout(&self, ws: &str, plugin: &str) -> Call<()> {
        self.remove(Self::of(ws, &format!("/plugins/{plugin}/signin")))
    }

    /// The folders of the plugin's store below `parent`, or at its top.
    pub fn plugin_browse(
        &self,
        ws: &str,
        plugin: &str,
        parent: Option<&str>,
    ) -> Call<StoreFolders> {
        let query = parent
            .map(|parent| ("parent", parent.to_owned()))
            .into_iter()
            .collect();
        self.get_with(Self::of(ws, &format!("/plugins/{plugin}/browse")), query)
    }

    /// The folder of the plugin's store at an address a person pasted: a link copied from
    /// the store's own app, or the store's id of the folder.
    pub fn plugin_find(&self, ws: &str, plugin: &str, address: &str) -> Call<StoreFolder> {
        self.get_with(
            Self::of(ws, &format!("/plugins/{plugin}/find")),
            vec![("address", address.to_owned())],
        )
    }

    /// Links a folder of the workspace to a folder of the store. The answer is the new link
    /// without its state; the list of links is read again for that.
    pub fn link_plugin_folder(
        &self,
        ws: &str,
        plugin: &str,
        folder: &str,
        remote: &StoreFolder,
    ) -> Call<Value> {
        self.post(
            Self::of(ws, &format!("/plugins/{plugin}/links")),
            json!({"folder": folder, "remote": remote}),
        )
    }

    /// Unlinks a folder. The files stay on both sides.
    pub fn unlink_plugin_folder(&self, ws: &str, plugin: &str, link: &str) -> Call<()> {
        self.remove(Self::of(ws, &format!("/plugins/{plugin}/links/{link}")))
    }

    /// Runs a pass of every link of the plugin now.
    pub fn sync_plugin(&self, ws: &str, plugin: &str) -> Call<()> {
        self.post(
            Self::of(ws, &format!("/plugins/{plugin}/sync")),
            Value::Null,
        )
    }

    /// A view of the plugin. `path` is the file a file view is about.
    pub fn plugin_view(
        &self,
        ws: &str,
        plugin: &str,
        view: &str,
        path: Option<&str>,
    ) -> Call<View> {
        let query = path.map(Self::at).unwrap_or_default();
        self.get_with(
            Self::of(ws, &format!("/plugins/{plugin}/views/{view}")),
            query,
        )
    }

    /// Runs an action of a view with the values of its fields.
    pub fn plugin_action(
        &self,
        ws: &str,
        plugin: &str,
        view: &str,
        action: &str,
        values: Value,
        path: Option<&str>,
    ) -> Call<ActionAnswer> {
        let mut body = json!({"values": values});
        if let Some(path) = path {
            body["path"] = json!(path);
        }
        self.post(
            Self::of(
                ws,
                &format!("/plugins/{plugin}/views/{view}/actions/{action}"),
            ),
            body,
        )
    }

    // ----- changes ------------------------------------------------------------

    /// What changes in the app (`None`) or in one workspace, for as long as
    /// the receiver is kept. A lost stream is opened again and announces
    /// itself with [`Live::Reconnected`].
    pub fn changes(&self, workspace: Option<&str>) -> mpsc::UnboundedReceiver<Live> {
        let path = match workspace {
            Some(id) => Self::of(id, "/events"),
            None => "/api/events".to_owned(),
        };
        let request = self
            .http
            .get(format!("{}{path}", self.base))
            .bearer_auth(&self.token);
        let (tell, told) = mpsc::unbounded_channel();
        self.runtime.spawn(async move {
            let mut connected_before = false;
            while !tell.is_closed() {
                let Some(attempt) = request.try_clone() else {
                    return;
                };
                if let Ok(response) = attempt.send().await {
                    if response.status().is_success() {
                        if connected_before && tell.send(Live::Reconnected).is_err() {
                            return;
                        }
                        connected_before = true;
                        if follow(response, &tell).await.is_err() {
                            return;
                        }
                    }
                }
                tokio::time::sleep(RECONNECT).await;
            }
        });
        told
    }
}

/// Read a server-sent event stream to its end. `Err` when nobody listens
/// any more.
async fn follow(
    mut response: reqwest::Response,
    tell: &mpsc::UnboundedSender<Live>,
) -> Result<(), ()> {
    let mut pending = String::new();
    let (mut name, mut data) = (String::new(), String::new());
    loop {
        let chunk = tokio::select! {
            chunk = response.chunk() => chunk,
            () = tell.closed() => return Err(()),
        };
        let Ok(Some(chunk)) = chunk else {
            return Ok(());
        };
        pending.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(end) = pending.find('\n') {
            let line: String = pending.drain(..=end).collect();
            let line = line.trim_end_matches(['\n', '\r']);
            if let Some(value) = line.strip_prefix("event:") {
                name = value.trim().to_owned();
            } else if let Some(value) = line.strip_prefix("data:") {
                data = value.trim().to_owned();
            } else if line.is_empty() {
                if let Some(event) = Live::parse(&name, &data) {
                    tell.send(event).map_err(|_| ())?;
                }
                name.clear();
                data.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_read_and_written_by_dotted_path() {
        let mut settings = Settings(json!({
            "stt": {"mode": "local", "vad": true, "local": {"model": "small"}, "overridden": ["api_key"]},
            "llm": {"video_frames": 8, "unknown_to_this_build": {"kept": true}},
        }));
        assert_eq!(settings.text("stt.local.model"), "small");
        assert!(settings.flag("stt.vad"));
        assert_eq!(settings.number("llm.video_frames"), 8);
        assert_eq!(settings.text("stt.missing.deeper"), "");
        assert!(settings.overridden("stt", "api_key"));
        assert!(!settings.overridden("llm", "api_key"));

        settings.set("stt.local.model", "large-v3-turbo");
        settings.set("minutes.folder", "Meetings");
        assert_eq!(settings.text("stt.local.model"), "large-v3-turbo");
        assert_eq!(settings.text("minutes.folder"), "Meetings");
        // What this build does not know goes back as it came.
        assert_eq!(settings.get("llm.unknown_to_this_build.kept"), &json!(true));
    }

    #[test]
    fn changes_are_read_from_their_event_names() {
        assert_eq!(Live::parse("tree", "{}"), Some(Live::Tree));
        assert_eq!(
            Live::parse("file", r#"{"path":"Notes/A.md","mtime":42}"#),
            Some(Live::File {
                path: "Notes/A.md".into(),
                mtime: 42
            })
        );
        assert_eq!(
            Live::parse("meta", r#"{"path":"a.mp3"}"#),
            Some(Live::Meta {
                path: "a.mp3".into()
            })
        );
        assert_eq!(Live::parse("workspaces", "{}"), Some(Live::Workspaces));
        assert_eq!(Live::parse("file", "{}"), None);
        assert_eq!(Live::parse("something-new", "{}"), None);
    }

    #[test]
    fn a_whole_answer_of_the_api_is_understood() {
        let meta: FileMeta = serde_json::from_value(json!({
            "path": "Meetings/a.mp3", "kind": "audio", "title": "a", "size": 10, "mtime": 5,
            "tags": [], "headings": [{"level": 2, "text": "Summary", "line": 1}],
            "links": [{"target": "B", "display": null, "embed": false, "line": 3, "resolved": "B.md", "kind": "note"}],
            "backlinks": [],
            "media": {"mode": "advanced", "status": "done", "text": "x", "error": null, "model": "whisper",
                      "processed_at": 7, "speakers": [{"id": "S1", "name": "", "seconds": 12}],
                      "suggestions": [{"heard": "MUM", "meant": "MOM", "count": 4, "context": "…the MUM said…"}]},
            "minutes": {"status": "none", "step": "", "note": null, "error": null}
        }))
        .unwrap();
        assert_eq!(meta.kind, Kind::Audio);
        assert_eq!(meta.links[0].kind, Some(Kind::Note));
        let media = meta.media.unwrap();
        assert_eq!(media.speakers.unwrap()[0].seconds, 12);
        assert_eq!(media.suggestions[0].heard, "MUM");
        assert_eq!(media.suggestions[0].meant, "MOM");
        assert_eq!(media.suggestions[0].count, 4);
    }

    #[test]
    fn a_plugin_of_a_workspace_is_understood() {
        let plugins: WorkspacePlugins = serde_json::from_value(json!({
            "plugins": [{
                "id": "invoices", "name": "Invoices", "description": "", "version": "1.2.0",
                "provides": {"connector": true, "tools": true, "processors": [], "views": true},
                "permissions": {"network": ["api.example.com"], "files": false},
                "enabled": true, "folders": [], "tools": [],
                "links": [{"id": "l1", "folder": "", "remote": {"id": "r1", "name": "Shared"},
                           "state": "elsewhere", "pending": 0, "message": null, "last_sync": null}],
                "views": [{"id": "settings", "title": "Settings", "place": "settings"}],
                "problem": null,
                "auth": {"ready": true, "redirect_uri": "https://otake.example/cb", "account": null}
            }]
        }))
        .unwrap();
        let plugin = &plugins.plugins[0];
        assert!(plugin.provides.connector);
        assert_eq!(plugin.links[0].state, LinkState::Elsewhere);
        assert_eq!(plugin.views[0].place, ViewPlace::Settings);

        let view: View = serde_json::from_value(json!({
            "title": "Settings",
            "blocks": [{"type": "text", "text": "Hi"}],
            "fields": [
                {"key": "token", "label": "Token", "kind": "secret", "value": "", "options": [], "hint": null},
                {"key": "on", "label": "On", "kind": "toggle", "value": true, "options": [], "hint": null}
            ],
            "actions": [{"id": "save", "label": "Save", "confirm": null, "primary": true}]
        }))
        .unwrap();
        assert_eq!(view.fields[0].kind, FieldKind::Secret);
        assert_eq!(view.fields[1].value, FieldValue::Flag(true));
    }
}
