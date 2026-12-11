//! The agent of each workspace (see `DESIGN.md`, "The agent"). It reads the
//! workspace with the tools of the MCP server, answers with blocks, and
//! proposes changes as a plan that a person applies. Its runs are kept in
//! `.otake/agent/runs.json`; the API is in `docs/api.md`.

pub(crate) mod blocks;
mod run;
mod runs;
mod tools;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use otake_core::briefing::Briefing;
use otake_core::paths;
use otake_core::session::Session;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::http::{self, Api, ApiError, App, Ws};
use crate::mcp::Who;
use crate::state::{AppState, Caller};
use runs::{Run, RunState, Runs, Stored};

/// Longest request to the agent, in characters.
const ASK_MAX: usize = 2000;
/// Memories the agent may hand back at once.
const MEMORY_LIST_MAX: usize = 200;

/// The runs of each open workspace, by workspace id. A workspace's runs are
/// read from its file the first time they are needed, and kept after that, so
/// that a run that is going is not mistaken for one the server left behind.
#[derive(Default)]
pub struct Agents {
    by_workspace: Mutex<HashMap<String, Arc<Runs>>>,
}

impl Agents {
    fn runs_of(&self, session: &Session) -> Arc<Runs> {
        let mut by_workspace = self
            .by_workspace
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        by_workspace
            .entry(session.id())
            .or_insert_with(|| Arc::new(Runs::open(&session.workspace().data_dir().join("agent"))))
            .clone()
    }
}

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/agent", get(agent_get))
        .route("/agent/runs", post(run_start))
        .route("/agent/runs/{run}", get(run_get).delete(run_delete))
        .route("/agent/runs/{run}/apply", post(run_apply))
        .route("/agent/runs/{run}/pin", put(run_pin))
        .route("/agent/memory", get(memory_get))
        .route("/agent/memory/{memory}", delete(memory_delete))
        .route("/briefing", get(briefing_get))
}

fn now() -> i64 {
    otake_core::now_ms()
}

/// The workspace and the id of the run a `/api/w/{id}/agent/runs/{run}…` request names.
type RunPath = Path<(String, String)>;

fn who(state: &AppState, caller: Caller, headers: &HeaderMap) -> Who {
    Who {
        caller,
        local: false,
        origin: http::origin(state, headers),
    }
}

/// Requests the home screen offers: what fits this workspace, at least three and at most four.
fn suggestions(briefing: &Briefing) -> Vec<&'static str> {
    let mut out = Vec::new();
    if briefing.minutes > 0 {
        out.push("Summarize the latest meeting");
    }
    if briefing.untranscribed > 0 {
        out.push("Transcribe the new recordings");
    }
    if briefing.minutes > 0 {
        out.push("Build a view of the action items");
    }
    out.push("Tidy this workspace");
    for fallback in ["What changed in the last day?", "Summarize this workspace"] {
        if out.len() < 3 {
            out.push(fallback);
        }
    }
    out.truncate(4);
    out
}

// ----- the agent -----------------------------------------------------------

async fn agent_get(State(state): App, Ws(session): Ws) -> Json<Value> {
    let runs = state.agents.runs_of(&session);
    let briefing = session.briefing(now());
    Json(json!({
        "runs": runs.recent(),
        "busy": runs.busy(),
        "ready": session.chat_model().usable(),
        "suggestions": suggestions(&briefing),
    }))
}

#[derive(Deserialize)]
struct RunCreate {
    ask: String,
    #[serde(default)]
    scope: Option<String>,
    /// Files already in the workspace that the request is about.
    #[serde(default)]
    attachments: Vec<String>,
}

/// Most files one request may bring along.
const ATTACHED_MAX: usize = 10;

/// `POST /agent/runs`: start a run. It answers at once; the run goes on in its own task.
async fn run_start(
    State(state): App,
    Ws(session): Ws,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Json(body): Json<RunCreate>,
) -> Result<(StatusCode, Json<Run>), ApiError> {
    let ask = body.ask.trim().to_owned();
    if ask.is_empty() {
        return Err(ApiError::invalid("the request is empty"));
    }
    if ask.chars().count() > ASK_MAX {
        return Err(ApiError::invalid(format!(
            "the request is longer than {ASK_MAX} characters"
        )));
    }
    let scope = paths::normalize(body.scope.as_deref().unwrap_or_default())?;
    if !scope.is_empty() && !session.is_folder(&scope) {
        return Err(ApiError::not_found(format!("no folder {scope}")));
    }
    if !session.chat_model().usable() {
        return Err(ApiError::unavailable(
            "no chat model is set up: set one in the workspace's settings",
        ));
    }
    if body.attachments.len() > ATTACHED_MAX {
        return Err(ApiError::invalid(format!(
            "at most {ATTACHED_MAX} files can come with a request"
        )));
    }
    let mut attached = Vec::new();
    for path in &body.attachments {
        let path = paths::normalize_entry(path)?;
        if session.meta(&path)?.kind == otake_core::kind::Kind::Folder {
            return Err(ApiError::not_found(format!("no file {path}")));
        }
        if !attached.contains(&path) {
            attached.push(path);
        }
    }
    // What the model is told: the request, then the files, which are in the workspace already.
    let told = if attached.is_empty() {
        ask.clone()
    } else {
        let list: Vec<String> = attached.iter().map(|path| format!("- {path}")).collect();
        format!(
            "{ask}\n\nFiles attached to this request (already in the workspace):\n{}",
            list.join("\n")
        )
    };
    let runs = state.agents.runs_of(&session);
    let id = uuid::Uuid::new_v4().simple().to_string();
    let run = Run {
        id: id.clone(),
        ask: ask.clone(),
        scope: scope.clone(),
        by: Some(caller.actor.clone()),
        started: now(),
        state: RunState::Running,
        steps: Vec::new(),
        title: String::new(),
        blocks: Vec::new(),
        plan: Vec::new(),
        applying: false,
        error: None,
        pinned: false,
        attached,
    };
    runs.start(Stored {
        run: run.clone(),
        calls: Vec::new(),
        applied: false,
    })?;
    session.announce_agent(&id);
    let ctx = tools::Ctx {
        state: state.clone(),
        session: session.clone(),
        who: who(&state, caller, &headers),
        runs,
        run: id,
        scope,
        ask: ask.clone(),
    };
    tokio::spawn(run::execute(run::Job { ctx, ask: told }));
    Ok((StatusCode::ACCEPTED, Json(run)))
}

async fn run_get(State(state): App, Ws(session): Ws, Path((_, run)): RunPath) -> Api {
    let runs = state.agents.runs_of(&session);
    let stored = runs
        .get(&run)
        .ok_or_else(|| ApiError::not_found("no such run"))?;
    Ok(Json(json!(stored.run)))
}

async fn run_delete(
    State(state): App,
    Ws(session): Ws,
    Path((_, run)): RunPath,
) -> Result<StatusCode, ApiError> {
    state.agents.runs_of(&session).remove(&run)?;
    session.announce_agent(&run);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Apply {
    /// Indexes of the plan items to do.
    #[serde(default)]
    items: Vec<usize>,
}

/// `POST /agent/runs/{run}/apply`: do the chosen items of the plan, as the caller.
async fn run_apply(
    State(state): App,
    Ws(session): Ws,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((_, id)): RunPath,
    Json(body): Json<Apply>,
) -> Result<(StatusCode, Json<Run>), ApiError> {
    let runs = state.agents.runs_of(&session);
    let mut items = body.items;
    items.sort_unstable();
    items.dedup();
    let run = runs.begin_apply(&id, &items)?;
    session.announce_agent(&id);
    tokio::spawn(run::apply(run::Apply {
        who: who(&state, caller, &headers),
        state: state.clone(),
        session: session.clone(),
        runs,
        run: id,
        items,
    }));
    Ok((StatusCode::ACCEPTED, Json(run)))
}

#[derive(Deserialize)]
struct Pin {
    pinned: bool,
}

async fn run_pin(
    State(state): App,
    Ws(session): Ws,
    Path((_, run)): RunPath,
    Json(body): Json<Pin>,
) -> Api {
    let runs = state.agents.runs_of(&session);
    let changed = runs
        .update(&run, |stored| stored.run.pinned = body.pinned)
        .ok_or_else(|| ApiError::not_found("no such run"))?;
    session.announce_agent(&run);
    Ok(Json(json!(changed)))
}

// ----- memory ----------------------------------------------------------------

async fn memory_get(Ws(session): Ws) -> Api {
    Ok(Json(json!(session.memories(MEMORY_LIST_MAX).await?)))
}

async fn memory_delete(
    Ws(session): Ws,
    Path((_, memory)): RunPath,
) -> Result<StatusCode, ApiError> {
    session.forget(&memory).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ----- briefing ----------------------------------------------------------------

/// `GET /briefing`: the home screen's figures, what waits, what changed, and the pinned views.
async fn briefing_get(State(state): App, Ws(session): Ws) -> Json<Value> {
    let briefing = session.briefing(now());
    let views = state.agents.runs_of(&session).pinned();
    Json(json!({
        "figures": briefing.figures,
        "waiting": briefing.waiting,
        "since": briefing.since,
        "recent": briefing.recent,
        "views": views,
    }))
}

#[cfg(test)]
mod tests;
