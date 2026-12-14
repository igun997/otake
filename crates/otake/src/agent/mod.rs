//! The agent of each workspace (see `DESIGN.md`, "The agent"). It reads the
//! workspace with the tools of the MCP server, answers with blocks, and
//! proposes changes as a plan that a person applies. It can open web pages
//! (`web.rs`), with the secrets of the vault typed in for it, and it runs by
//! itself where a schedule says so (`schedules.rs`). Its runs are kept in
//! `.otake/agent/runs.json`; the API is in `docs/api.md`.

pub(crate) mod blocks;
mod planner;
mod run;
mod runs;
mod schedules;
mod tools;
mod web;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse as _, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use otake_core::briefing::Briefing;
use otake_core::history::Actor;
use otake_core::paths;
use otake_core::session::Session;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::http::{self, Admin, Api, ApiError, App, Ws};
use crate::instance::Access;
use crate::mcp::Who;
use crate::state::{AppState, Caller};
use runs::{Grants, Origin, Run, RunState, Runs, Stored};
use schedules::{Schedule, Schedules};

/// Longest request to the agent, in characters.
const ASK_MAX: usize = 2000;
/// Memories the agent may hand back at once.
const MEMORY_LIST_MAX: usize = 200;
/// How often the schedules are looked at.
const TICK: std::time::Duration = std::time::Duration::from_secs(20);
/// How long a schedule waits to try again when the agent was busy.
const BUSY_RETRY_MS: i64 = 60_000;

/// The runs of each open workspace, by workspace id. A workspace's runs are
/// read from its file the first time they are needed, and kept after that, so
/// that a run that is going is not mistaken for one the server left behind.
#[derive(Default)]
pub struct Agents {
    by_workspace: Mutex<HashMap<String, Arc<Runs>>>,
    schedules: Mutex<HashMap<String, Arc<Schedules>>>,
    /// The runs that wait for a person's answer, by run.
    asking: Mutex<HashMap<String, tokio::sync::oneshot::Sender<bool>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Agents {
    fn runs_of(&self, session: &Session) -> Arc<Runs> {
        lock(&self.by_workspace)
            .entry(session.id())
            .or_insert_with(|| Arc::new(Runs::open(&session.workspace().data_dir().join("agent"))))
            .clone()
    }

    pub(crate) fn schedules_of(&self, session: &Session) -> Arc<Schedules> {
        lock(&self.schedules)
            .entry(session.id())
            .or_insert_with(|| {
                Arc::new(Schedules::open(
                    &session.workspace().data_dir().join("agent"),
                ))
            })
            .clone()
    }

    /// The run `run` waits for a person's yes or no.
    fn asking(&self, run: &str, answer: tokio::sync::oneshot::Sender<bool>) {
        lock(&self.asking).insert(run.to_owned(), answer);
    }

    /// The run `run` waits no more.
    fn asked(&self, run: &str) {
        lock(&self.asking).remove(run);
    }

    /// Gives a waiting run its answer. `false` when it was not waiting.
    fn answer(&self, run: &str, allow: bool) -> bool {
        match lock(&self.asking).remove(run) {
            Some(waiting) => waiting.send(allow).is_ok(),
            None => false,
        }
    }
}

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/agent", get(agent_get))
        .route("/agent/runs", post(run_start))
        .route("/agent/runs/{run}", get(run_get).delete(run_delete))
        .route("/agent/runs/{run}/plan/{item}", get(plan_item_get))
        .route("/agent/runs/{run}/apply", post(run_apply))
        .route("/agent/runs/{run}/pin", put(run_pin))
        .route("/agent/runs/{run}/answer", post(run_answer))
        .route("/agent/runs/{run}/dismiss", post(run_dismiss))
        .route("/agent/runs/{run}/shots/{shot}", get(run_shot))
        .route("/agent/tasks", get(tasks_get))
        .route("/agent/schedules", get(schedules_get).post(schedule_post))
        .route(
            "/agent/schedules/{schedule}",
            put(schedule_put).delete(schedule_delete),
        )
        .route("/agent/schedules/{schedule}/run", post(schedule_run))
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
    let agents: Vec<Value> = crate::plugins::agents::brought(&state, &session)
        .await
        .iter()
        .map(crate::plugins::agents::Brought::listed)
        .collect();
    Json(json!({
        "runs": runs.recent(),
        "busy": runs.busy(),
        "ready": session.chat_model().usable(),
        "suggestions": suggestions(&briefing),
        "agents": agents,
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
    /// The agent of a plugin the request is for (`motion:director`); without it, the
    /// workspace's own agent.
    #[serde(default)]
    agent: Option<String>,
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
    let agent = match body
        .agent
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        Some(id) => Some(crate::plugins::agents::find(&state, &session, id).await?),
        None => None,
    };
    if agent.is_some() && !scope.is_empty() {
        return Err(ApiError::invalid(
            "an agent of a plugin works with what its plugin was handed, not with one folder",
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
    let run = launch(
        &state,
        &session,
        Launch {
            ask,
            told,
            scope,
            attached,
            who: who(&state, caller, &headers),
            origin: None,
            grants: None,
            agent,
        },
    )?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

/// What starting a run takes.
struct Launch {
    /// The request as a person reads it, and as the model is told it.
    ask: String,
    told: String,
    scope: String,
    attached: Vec<String>,
    who: Who,
    /// The schedule that starts it, with what its runs may do without a person.
    origin: Option<Origin>,
    grants: Option<Grants>,
    /// The agent of a plugin that runs it; `None` for the workspace's own.
    agent: Option<crate::plugins::agents::Brought>,
}

/// Starts a run in its own task. Refused while another run of the workspace is going.
fn launch(state: &Arc<AppState>, session: &Arc<Session>, launch: Launch) -> Result<Run, ApiError> {
    let runs = state.agents.runs_of(session);
    let id = uuid::Uuid::new_v4().simple().to_string();
    let run = Run {
        id: id.clone(),
        ask: launch.ask.clone(),
        scope: launch.scope.clone(),
        agent: launch.agent.as_ref().map(|agent| agent.id.clone()),
        by: Some(launch.who.caller.actor.clone()),
        started: now(),
        state: RunState::Running,
        steps: Vec::new(),
        title: String::new(),
        blocks: Vec::new(),
        plan: Vec::new(),
        applying: false,
        error: None,
        pinned: false,
        attached: launch.attached.clone(),
        origin: launch.origin,
        grants: launch.grants.clone(),
        waiting: None,
        shots: Vec::new(),
        dismissed: false,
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
        who: launch.who,
        runs,
        run: id,
        scope: launch.scope,
        ask: launch.ask,
        grants: launch.grants,
        page: Arc::default(),
        allowed: Arc::default(),
        agent: launch.agent.map(Arc::new),
        attached: launch.attached,
    };
    tokio::spawn(run::execute(run::Job {
        ctx,
        ask: launch.told,
    }));
    Ok(run)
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

/// `GET /agent/runs/{run}/plan/{item}`: one change of the plan in full, as it will be written
/// or sent. The run carries a line per change; this is what a person reads before applying
/// one that writes a note or sends code to a plugin.
async fn plan_item_get(
    State(state): App,
    Ws(session): Ws,
    Path((_, run, item)): Path<(String, String, usize)>,
) -> Api {
    let stored = state
        .agents
        .runs_of(&session)
        .get(&run)
        .ok_or_else(|| ApiError::not_found("no such run"))?;
    let call = stored
        .calls
        .get(item)
        .filter(|_| item < stored.run.plan.len())
        .ok_or_else(|| ApiError::not_found("no such change"))?;
    let mut parts = call.parts();
    if call.name == tools::GATHER {
        // The note as it would be written now, so that a person sees every row before applying.
        if let Some(args) = call.args.as_object() {
            let part = crate::mcp::part_arg(args).map_err(ApiError::invalid)?;
            let folder = args
                .get("folder")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let path = args.get("path").and_then(Value::as_str).unwrap_or_default();
            let gathered = crate::mcp::gathered(&session, path, part, folder.trim_matches('/'))?;
            parts = vec![runs::Part {
                label: "The note, as the minutes stand now".to_owned(),
                text: gathered.markdown,
            }];
        }
    }
    Ok(Json(json!({ "parts": parts })))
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

#[derive(Deserialize)]
struct Answer {
    allow: bool,
}

/// `POST /agent/runs/{run}/answer`: the yes or no a run waits for. What it asks is an
/// admin's to allow: a secret of the vault.
async fn run_answer(
    State(state): App,
    Ws(session): Ws,
    _: Admin,
    Path((_, run)): RunPath,
    Json(body): Json<Answer>,
) -> Api<StatusCode> {
    let waiting = state
        .agents
        .runs_of(&session)
        .get(&run)
        .ok_or_else(|| ApiError::not_found("no such run"))?
        .run
        .waiting
        .is_some();
    if !waiting || !state.agents.answer(&run, body.allow) {
        return Err(ApiError::conflict("this run is not waiting for an answer"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /agent/runs/{run}/dismiss`: a person looked at what the run left to do and wants
/// nothing more of it. It no longer asks for anybody.
async fn run_dismiss(State(state): App, Ws(session): Ws, Path((_, run)): RunPath) -> Api {
    let runs = state.agents.runs_of(&session);
    let changed = runs
        .update(&run, |stored| stored.run.dismissed = true)
        .ok_or_else(|| ApiError::not_found("no such run"))?;
    session.announce_agent(&run);
    Ok(Json(json!(changed)))
}

/// `GET /agent/runs/{run}/shots/{shot}`: a picture of a page the run's browser showed.
async fn run_shot(
    State(state): App,
    Ws(session): Ws,
    Path((_, run, shot)): Path<(String, String, String)>,
) -> Api<Response> {
    let runs = state.agents.runs_of(&session);
    let stored = runs
        .get(&run)
        .ok_or_else(|| ApiError::not_found("no such run"))?;
    // Only a picture the run names is read: the name in the address is not a path.
    if !stored.run.shots.iter().any(|kept| kept.file == shot) {
        return Err(ApiError::not_found("no such picture"));
    }
    let bytes = tokio::fs::read(runs.shots_dir(&run).join(&shot))
        .await
        .map_err(|_| ApiError::not_found("no such picture"))?;
    let headers = [
        (header::CONTENT_TYPE, "image/png"),
        (header::CACHE_CONTROL, "private, max-age=86400"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    Ok((headers, bytes).into_response())
}

// ----- tasks -------------------------------------------------------------------

/// What a run is to a person looking at everything the agent does.
fn status_of(run: &Run) -> &'static str {
    match (run.needs(), run.state) {
        (Some(_), _) => "needs_action",
        (None, RunState::Running) => "running",
        (None, RunState::Done) => "done",
        (None, RunState::Failed) => "failed",
    }
}

/// A run as a task: what it is about and where it stands, without its answer and its steps.
fn task_of(run: &Run) -> Value {
    json!({
        "id": run.id,
        "kind": "run",
        "status": status_of(run),
        "title": if run.title.is_empty() { &run.ask } else { &run.title },
        "ask": run.ask,
        "at": run.started,
        "by": run.by,
        "needs": run.needs(),
        "question": run.waiting,
        "error": run.error,
        "schedule": run.origin,
        // The changes that still wait for a person.
        "changes": run
            .plan
            .iter()
            .filter(|item| item.state == runs::ItemState::Proposed)
            .count(),
        "applying": run.applying,
    })
}

/// `GET /agent/tasks`: everything the agent does, did and is going to do: the runs, each
/// with where it stands, and the next time of every schedule.
async fn tasks_get(State(state): App, Ws(session): Ws) -> Json<Value> {
    let runs = state.agents.runs_of(&session);
    let mut tasks: Vec<Value> = runs.recent().iter().rev().map(task_of).collect();
    for schedule in state.agents.schedules_of(&session).all() {
        let (true, Some(next)) = (schedule.enabled, schedule.next) else {
            continue;
        };
        tasks.push(json!({
            "id": format!("schedule:{}", schedule.id),
            "kind": "schedule",
            "status": "scheduled",
            "title": schedule.title,
            "ask": schedule.ask,
            "at": next,
            "by": schedule.by,
            "needs": null,
            "question": null,
            "error": schedule.note,
            "schedule": {"schedule": schedule.id, "title": schedule.title},
            "when": schedule.when.text(),
            "changes": 0,
            "applying": false,
        }));
    }
    Json(json!({"tasks": tasks}))
}

/// The runs of a workspace that need a person now, newest first.
fn needing(runs: &Runs) -> Vec<Value> {
    runs.recent()
        .iter()
        .rev()
        .filter(|run| run.needs().is_some())
        .map(task_of)
        .collect()
}

// ----- schedules ---------------------------------------------------------------

fn schedule_json(schedule: &Schedule) -> Value {
    let mut value = json!(schedule);
    value["text"] = json!(schedule.when.text());
    value
}

/// What the caller may do in this workspace, when they may at least write in it.
fn writer(caller: &Caller, session: &Session) -> Result<Access, ApiError> {
    match caller.in_workspace(&session.id()) {
        Some(access) if access >= Access::Write => Ok(access),
        _ => Err(ApiError::forbidden(
            "schedules are made by those who may change this workspace",
        )),
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Stretch {
    /// Unix milliseconds: the stretch of the calendar to list the times of.
    from: Option<i64>,
    to: Option<i64>,
}

/// `GET /agent/schedules`: the schedules, when they run in a stretch of time, and what the
/// caller may grant one.
async fn schedules_get(
    State(state): App,
    Ws(session): Ws,
    Extension(caller): Extension<Caller>,
    Query(stretch): Query<Stretch>,
) -> Json<Value> {
    let schedules = state.agents.schedules_of(&session);
    let all: Vec<Value> = schedules.all().iter().map(schedule_json).collect();
    let occurrences: Vec<Value> = match (stretch.from, stretch.to) {
        (Some(from), Some(to)) if to >= from => schedules
            .occurrences(from, to)
            .into_iter()
            .map(|(schedule, at)| json!({"schedule": schedule, "at": at}))
            .collect(),
        _ => Vec::new(),
    };
    Json(json!({
        "schedules": all,
        "occurrences": occurrences,
        "may_grant": planner::ceiling(&state, &session, &caller).await,
        "browser": session.settings().agent.browser,
        // What times of day mean: the server's own clock, as minutes east of UTC.
        "offset_minutes": chrono::Local::now().offset().local_minus_utc() / 60,
    }))
}

/// Checks that `grants` is no more than `caller` may hand out, and that its secrets exist.
async fn check_grants(
    state: &Arc<AppState>,
    session: &Arc<Session>,
    caller: &Caller,
    grants: &Grants,
) -> Result<(), ApiError> {
    let most = planner::ceiling(state, session, caller).await;
    match planner::beyond(grants, &most) {
        Some(why) => Err(ApiError::forbidden(why)),
        None => Ok(()),
    }
}

async fn schedule_post(
    State(state): App,
    Ws(session): Ws,
    Extension(caller): Extension<Caller>,
    Json(draft): Json<schedules::Draft>,
) -> Api<(StatusCode, Json<Value>)> {
    let access = writer(&caller, &session)?;
    check_grants(
        &state,
        &session,
        &caller,
        &draft.grants.clone().unwrap_or_default(),
    )
    .await?;
    if let Some(scope) = draft.scope.as_deref().filter(|scope| !scope.is_empty()) {
        if !session.is_folder(&paths::normalize(scope)?) {
            return Err(ApiError::not_found(format!("no folder {scope}")));
        }
    }
    let made = state.agents.schedules_of(&session).create(
        draft,
        (Some(caller.actor.clone()), access),
        false,
    )?;
    session.announce_agent(&made.id);
    Ok((StatusCode::CREATED, Json(schedule_json(&made))))
}

/// `PUT /agent/schedules/{id}`: what is named changes. The schedule runs for whoever changed
/// it, so what it may do has to be theirs to grant.
async fn schedule_put(
    State(state): App,
    Ws(session): Ws,
    Extension(caller): Extension<Caller>,
    Path((_, id)): RunPath,
    Json(draft): Json<schedules::Draft>,
) -> Api {
    let access = writer(&caller, &session)?;
    let schedules = state.agents.schedules_of(&session);
    let held = match &draft.grants {
        Some(grants) => grants.clone(),
        None => {
            schedules
                .get(&id)
                .ok_or_else(|| ApiError::not_found("there is no such schedule"))?
                .grants
        }
    };
    check_grants(&state, &session, &caller, &held).await?;
    let changed = schedules.update(&id, draft, Some((Some(caller.actor.clone()), access)))?;
    session.announce_agent(&id);
    Ok(Json(schedule_json(&changed)))
}

async fn schedule_delete(
    State(state): App,
    Ws(session): Ws,
    Extension(caller): Extension<Caller>,
    Path((_, id)): RunPath,
) -> Api<StatusCode> {
    writer(&caller, &session)?;
    state.agents.schedules_of(&session).remove(&id)?;
    session.announce_agent(&id);
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /agent/schedules/{id}/run`: runs a schedule now, besides its times.
async fn schedule_run(
    State(state): App,
    Ws(session): Ws,
    Extension(caller): Extension<Caller>,
    Path((_, id)): RunPath,
) -> Api<(StatusCode, Json<Run>)> {
    writer(&caller, &session)?;
    let schedule = state
        .agents
        .schedules_of(&session)
        .get(&id)
        .ok_or_else(|| ApiError::not_found("there is no such schedule"))?;
    // What it may do was granted by whoever made it; running it now takes no more.
    let run = start_scheduled(&state, &session, &schedule)?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

/// Starts a run of a schedule, as whoever the schedule runs for.
fn start_scheduled(
    state: &Arc<AppState>,
    session: &Arc<Session>,
    schedule: &Schedule,
) -> Result<Run, ApiError> {
    if !session.chat_model().usable() {
        return Err(ApiError::unavailable(
            "no chat model is set up: set one in the workspace's settings",
        ));
    }
    let actor = schedule.by.clone().unwrap_or_else(|| Actor {
        id: "schedule".into(),
        name: "A schedule".into(),
        kind: otake_core::history::ActorKind::Local,
    });
    let who = Who {
        caller: Caller::acting(schedule.access, actor),
        local: false,
        origin: http::origin(state, &HeaderMap::new()),
    };
    let run = launch(
        state,
        session,
        Launch {
            ask: schedule.ask.clone(),
            told: schedule.ask.clone(),
            scope: schedule.scope.clone(),
            attached: Vec::new(),
            who,
            origin: Some(Origin {
                schedule: schedule.id.clone(),
                title: schedule.title.clone(),
            }),
            grants: Some(schedule.grants.clone()),
            agent: None,
        },
    )?;
    state
        .agents
        .schedules_of(session)
        .ran(&schedule.id, now(), Ok(run.id.clone()));
    Ok(run)
}

/// Starts looking at the schedules, for as long as the state lives.
pub fn start(state: &Arc<AppState>) {
    if cfg!(test) {
        return;
    }
    let state = Arc::downgrade(state);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(state) = Weak::upgrade(&state) else {
                return;
            };
            run_due(&state, now()).await;
        }
    });
}

/// Starts a run for every schedule that is due at `at`, in every workspace that has
/// schedules. One whose workspace is busy tries again in a minute.
pub(crate) async fn run_due(state: &Arc<AppState>, at: i64) {
    for workspace in state.store.list() {
        // A workspace without schedules is not opened for this.
        let file = std::path::Path::new(&workspace.path).join(".otake/agent/schedules.json");
        if !file.is_file() {
            continue;
        }
        let Ok(session) = state.session(&workspace.id).await else {
            continue;
        };
        let schedules = state.agents.schedules_of(&session);
        for schedule in schedules.take_due(at) {
            match start_scheduled(state, &session, &schedule) {
                Ok(run) => {
                    tracing::info!("the schedule {} started the run {}", schedule.title, run.id)
                }
                Err(e) if e.status() == StatusCode::CONFLICT => {
                    schedules.retry(&schedule.id, at + BUSY_RETRY_MS);
                }
                Err(e) => {
                    schedules.ran(&schedule.id, at, Err(e.message().to_owned()));
                    session.announce_agent(&schedule.id);
                }
            }
        }
    }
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
    let runs = state.agents.runs_of(&session);
    Json(json!({
        "figures": briefing.figures,
        "waiting": briefing.waiting,
        // What the agent's runs wait for a person to do.
        "tasks": needing(&runs),
        "since": briefing.since,
        "recent": briefing.recent,
        "views": runs.pinned(),
    }))
}

#[cfg(test)]
mod tests;
