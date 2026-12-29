//! The agent end to end over HTTP: a scripted Chat Completions server stands
//! in for the model, and the routes, the rig loop, the plan and its apply run
//! for real on a workspace in a temporary folder.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::http;
use crate::state::testing::served;

/// One answer of the scripted model.
enum Reply {
    /// A Chat Completions answer, streamed when the request asks for a stream.
    Answer(Value),
    /// An answer from a server that does not stream: it comes in one piece whatever was asked.
    OnePiece(Value),
    /// The server refuses the request with this message.
    Refuse(String),
    /// A gateway in front of the model has no answer this time.
    Gone,
}

#[derive(Default)]
struct Script {
    replies: Mutex<VecDeque<Reply>>,
    /// The requests the model was sent, in order.
    seen: Mutex<Vec<Value>>,
}

/// Tool calls need ids the model made up: any unique text will do.
static CALL_IDS: AtomicUsize = AtomicUsize::new(0);

async fn chat(
    axum::extract::State(script): axum::extract::State<Arc<Script>>,
    Json(request): Json<Value>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let streams = request["stream"] == true;
    script.seen.lock().unwrap().push(request);
    let reply = script.replies.lock().unwrap().pop_front();
    match reply {
        Some(Reply::Answer(answer)) if streams => as_stream(&answer),
        Some(Reply::Answer(answer) | Reply::OnePiece(answer)) => Json(answer).into_response(),
        Some(Reply::Refuse(message)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"message": message}})),
        )
            .into_response(),
        Some(Reply::Gone) => (StatusCode::BAD_GATEWAY, "502 Bad Gateway").into_response(),
        None => (StatusCode::INTERNAL_SERVER_ERROR, "the script is over").into_response(),
    }
}

/// An answer as the stream of events a server sends when it is asked for one: what the
/// model says or calls, why it stopped, the usage, and the end.
fn as_stream(answer: &Value) -> axum::response::Response {
    use axum::response::IntoResponse;
    let choice = &answer["choices"][0];
    let mut delta = json!({"role": "assistant", "content": choice["message"]["content"]});
    if let Some(calls) = choice["message"]["tool_calls"].as_array() {
        delta["tool_calls"] = calls
            .iter()
            .enumerate()
            .map(|(index, call)| {
                let mut call = call.clone();
                call["index"] = json!(index);
                call
            })
            .collect();
    }
    let event = |choices: Value, usage: Value| {
        let chunk = json!({
            "id": "turn",
            "object": "chat.completion.chunk",
            "created": 0,
            "model": "scripted",
            "choices": choices,
            "usage": usage,
        });
        format!("data: {chunk}\n\n")
    };
    let body = [
        event(
            json!([{"index": 0, "delta": delta, "finish_reason": null}]),
            Value::Null,
        ),
        event(
            json!([{"index": 0, "delta": {}, "finish_reason": choice["finish_reason"]}]),
            Value::Null,
        ),
        event(json!([]), answer["usage"].clone()),
        "data: [DONE]\n\n".to_owned(),
    ]
    .concat();
    ([(header::CONTENT_TYPE, "text/event-stream")], body).into_response()
}

/// A scripted model on a local port: its base URL, and its script.
async fn scripted_model(replies: Vec<Reply>) -> (String, Arc<Script>) {
    let script = Arc::new(Script {
        replies: Mutex::new(replies.into()),
        seen: Mutex::default(),
    });
    let app = Router::new()
        .route("/v1/chat/completions", post(chat))
        .with_state(script.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.ok();
    });
    (format!("http://{address}/v1"), script)
}

/// A model turn that calls one tool.
fn calls(tool: &str, arguments: Value) -> Reply {
    Reply::Answer(json!({
        "id": "turn",
        "object": "chat.completion",
        "created": 0,
        "model": "scripted",
        "choices": [{
            "index": 0,
            "finish_reason": "tool_calls",
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": format!("call_{}", CALL_IDS.fetch_add(1, Ordering::Relaxed)),
                    "type": "function",
                    "function": {"name": tool, "arguments": arguments.to_string()},
                }],
            },
        }],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2},
    }))
}

/// A model turn that answers in text.
fn says(text: &str) -> Reply {
    Reply::Answer(json!({
        "id": "turn",
        "object": "chat.completion",
        "created": 0,
        "model": "scripted",
        "choices": [{
            "index": 0,
            "finish_reason": "stop",
            "message": {"role": "assistant", "content": text},
        }],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2},
    }))
}

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    let body = match body {
        Some(value) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A workspace with a built-in knowledge engine and a scripted model, served over HTTP.
struct Harness {
    app: Router,
    state: Arc<crate::state::AppState>,
    id: String,
    token: String,
    root: tempfile::TempDir,
}

impl Harness {
    async fn new(replies: Vec<Reply>) -> Harness {
        Harness::scripted(replies).await.0
    }

    /// The harness and the script its model follows, to see what the model was sent.
    async fn scripted(replies: Vec<Reply>) -> (Harness, Arc<Script>) {
        let root = tempfile::tempdir().unwrap();
        let (state, id, token) = served(root.path()).await;
        let session = state.session(&id).await.unwrap();
        let (base_url, script) = scripted_model(replies).await;
        session
            .update_settings(json!({
                "adapter": {"kind": "builtin"},
                "llm": {"base_url": base_url, "api_key": "test-key", "model": "scripted"},
            }))
            .await
            .unwrap();
        let harness = Harness {
            app: http::router(state.clone()),
            state,
            id,
            token,
            root,
        };
        (harness, script)
    }

    fn uri(&self, rest: &str) -> String {
        format!("/api/w/{}{rest}", self.id)
    }

    async fn send(&self, method: Method, rest: &str, body: Option<Value>) -> (StatusCode, Value) {
        send(&self.app, method, &self.uri(rest), &self.token, body).await
    }

    /// Wait until the run is no longer going, and return it.
    async fn settled(&self, run: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let (status, value) = self
                .send(Method::GET, &format!("/agent/runs/{run}"), None)
                .await;
            assert_eq!(status, StatusCode::OK, "{value}");
            if value["state"] != "running" {
                return value;
            }
            assert!(Instant::now() < deadline, "the run did not end: {value}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Wait until no plan is being applied, and return the run.
    async fn applied(&self, run: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let (_, value) = self
                .send(Method::GET, &format!("/agent/runs/{run}"), None)
                .await;
            if value["applying"] == false {
                return value;
            }
            assert!(
                Instant::now() < deadline,
                "the plan did not finish: {value}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn file(&self, path: &str) -> std::path::PathBuf {
        self.root.path().join("Notes").join(path)
    }
}

#[tokio::test]
async fn a_scripted_run_reads_shows_and_proposes_and_only_the_ticked_items_are_applied() {
    let harness = Harness::new(vec![
        calls("read", json!({"path": "Plan.md"})),
        calls(
            "delete",
            json!({"path": "Untitled.md", "why": "An empty note with no name"}),
        ),
        calls(
            "delete",
            json!({"path": "Missing.md", "why": "A file that is not there"}),
        ),
        calls(
            "write_note",
            json!({"path": "Extra.md", "content": "# Extra\n", "why": "A note nobody asked for"}),
        ),
        calls(
            "show",
            json!({
                "title": "Tidy",
                "blocks": [
                    {"type": "text", "text": "Three changes are proposed."},
                    {"type": "sources", "items": [{"title": "Plan", "path": "Plan.md"}]},
                ],
            }),
        ),
        says("Done."),
    ])
    .await;
    let session = harness.state.session(&harness.id).await.unwrap();
    session
        .create_note("Plan.md", "# Plan\n\nShip on Friday.\n")
        .await
        .unwrap();
    session.create_note("Untitled.md", "").await.unwrap();
    let mut events = session.subscribe();

    let (status, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "Tidy this workspace"})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    assert_eq!(started["state"], "running");
    let run = started["id"].as_str().unwrap().to_owned();

    let done = harness.settled(&run).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["title"], "Tidy");
    assert_eq!(done["blocks"].as_array().unwrap().len(), 2);
    assert_eq!(done["blocks"][1]["type"], "sources");
    let steps: Vec<&str> = done["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect();
    assert!(steps.contains(&"Reading Plan.md"), "{steps:?}");
    assert!(
        steps.contains(&"Planning a change to Untitled.md"),
        "{steps:?}"
    );
    let plan = done["plan"].as_array().unwrap();
    assert_eq!(plan.len(), 3, "{done}");
    assert_eq!(plan[0]["verb"], "Remove");
    assert_eq!(plan[2]["verb"], "Write");
    assert!(plan.iter().all(|item| item["state"] == "proposed"));
    // Nothing changes before a person applies the plan.
    assert!(harness.file("Untitled.md").is_file());
    assert!(!harness.file("Extra.md").exists());

    let mut saw_agent_event = false;
    while let Ok(event) = events.try_recv() {
        if matches!(&event, otake_core::session::Event::Agent { run: id } if *id == run) {
            saw_agent_event = true;
        }
    }
    assert!(
        saw_agent_event,
        "the agent event reached the workspace's listeners"
    );

    // Tick the first two items; the third stays unticked and is skipped.
    let (status, applying) = harness
        .send(
            Method::POST,
            &format!("/agent/runs/{run}/apply"),
            Some(json!({"items": [0, 1]})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{applying}");
    let applied = harness.applied(&run).await;
    let plan = applied["plan"].as_array().unwrap();
    assert_eq!(plan[0]["state"], "done", "{applied}");
    assert_eq!(plan[1]["state"], "failed", "{applied}");
    assert!(
        plan[1]["error"].as_str().unwrap().contains("Missing.md"),
        "{applied}"
    );
    assert_eq!(plan[2]["state"], "skipped", "{applied}");

    assert!(
        !harness.file("Untitled.md").exists(),
        "the removed file is gone from the workspace"
    );
    let trash: Vec<String> = std::fs::read_dir(harness.root.path().join("Notes/.otake/trash"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        trash.iter().any(|name| name.ends_with("-Untitled.md")),
        "{trash:?}"
    );
    assert!(!harness.file("Extra.md").exists());

    let (status, _) = harness
        .send(
            Method::POST,
            &format!("/agent/runs/{run}/apply"),
            Some(json!({"items": [0]})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "a plan is applied once");

    let (status, listed) = harness.send(Method::GET, "/agent", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["ready"], true);
    assert_eq!(listed["runs"].as_array().unwrap().len(), 1);
    assert_eq!(listed["busy"], false);
    assert!(listed["suggestions"].as_array().unwrap().len() >= 3);

    let (status, _) = harness
        .send(
            Method::PUT,
            &format!("/agent/runs/{run}/pin"),
            Some(json!({"pinned": true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, briefing) = harness.send(Method::GET, "/briefing", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(briefing["views"][0]["id"], run.as_str());

    let (status, _) = harness
        .send(Method::DELETE, &format!("/agent/runs/{run}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = harness
        .send(Method::GET, &format!("/agent/runs/{run}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_request_is_refused_without_a_model_or_when_empty() {
    let root = tempfile::tempdir().unwrap();
    let (state, id, token) = served(root.path()).await;
    let app = http::router(state.clone());
    let uri = format!("/api/w/{id}/agent/runs");

    let (status, body) = send(&app, Method::POST, &uri, &token, Some(json!({"ask": "  "}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, body) = send(
        &app,
        Method::POST,
        &uri,
        &token,
        Some(json!({"ask": "Tidy"})),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");

    let (status, listed) = send(
        &app,
        Method::GET,
        &format!("/api/w/{id}/agent"),
        &token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["ready"], false);
}

#[tokio::test]
async fn a_model_that_refuses_the_request_fails_the_run_in_plain_words() {
    let harness = Harness::new(vec![Reply::Refuse(
        "this model does not support tools".into(),
    )])
    .await;
    let (status, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "What is in the workspace?"})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let failed = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(failed["state"], "failed", "{failed}");
    assert!(
        failed["error"]
            .as_str()
            .unwrap()
            .contains("does not support tools"),
        "{failed}"
    );
}

/// A run of many steps does not end because one request to the model failed on its way: it
/// goes on with what was said so far.
#[tokio::test]
async fn a_run_goes_on_after_the_way_to_the_model_broke() {
    let (harness, script) = Harness::scripted(vec![
        calls("list", json!({})),
        Reply::Gone,
        calls(
            "show",
            json!({"title": "Plan", "blocks": [{"type": "text", "text": "One note."}]}),
        ),
        says("Done."),
    ])
    .await;
    let (status, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "What is in the workspace?"})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let run = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(run["state"], "done", "{run}");
    assert_eq!(run["title"], "Plan", "{run}");
    // The request after the break carries the step that was done and is told to go on.
    let seen = script.seen.lock().unwrap();
    let after = seen[2]["messages"].to_string();
    assert!(after.contains("What is in the workspace?"), "{after}");
    assert!(after.contains("\"role\":\"tool\""), "{after}");
    assert!(after.contains("Go on from where you stopped"), "{after}");
}

/// A run that used its steps looking things up closes with what it found: it is told once to
/// answer, and its answer is kept.
#[tokio::test]
async fn a_run_out_of_steps_closes_with_what_it_found() {
    let mut replies: Vec<Reply> = (0..30).map(|_| calls("list", json!({}))).collect();
    replies.push(calls(
        "show",
        json!({"title": "Found", "blocks": [{"type": "text", "text": "Two notes."}]}),
    ));
    replies.push(says("Done."));
    let (harness, script) = Harness::scripted(replies).await;
    let (status, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "What is in the workspace?"})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let run = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(run["state"], "done", "{run}");
    assert_eq!(run["title"], "Found", "{run}");
    // The request after the last step carries what was looked up and says to close.
    let seen = script.seen.lock().unwrap();
    let after = seen[30]["messages"].to_string();
    assert!(after.contains("\"role\":\"tool\""), "{after}");
    assert!(
        after.contains("You have used the steps this run has"),
        "{after}"
    );
}

/// The same answer, from a server that does not stream.
fn in_one_piece(reply: Reply) -> Reply {
    match reply {
        Reply::Answer(answer) => Reply::OnePiece(answer),
        other => other,
    }
}

#[tokio::test]
async fn a_server_that_does_not_stream_is_asked_the_plain_way_from_then_on() {
    let shows = || {
        in_one_piece(calls(
            "show",
            json!({"title": "Plan", "blocks": [{"type": "text", "text": "One note."}]}),
        ))
    };
    let (harness, script) = Harness::scripted(vec![
        // The answer to the streamed request comes in one piece and cannot be read as a stream.
        shows(),
        shows(),
        in_one_piece(says("Done.")),
        // The second run asks the plain way at once: nothing is thrown away.
        shows(),
        in_one_piece(says("Done.")),
    ])
    .await;
    for _ in 0..2 {
        let (status, started) = harness
            .send(
                Method::POST,
                "/agent/runs",
                Some(json!({"ask": "What is in the workspace?"})),
            )
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{started}");
        let run = harness.settled(started["id"].as_str().unwrap()).await;
        assert_eq!(run["state"], "done", "{run}");
        assert_eq!(run["title"], "Plan", "{run}");
    }
    let streamed: Vec<bool> = script
        .seen
        .lock()
        .unwrap()
        .iter()
        .map(|request| request["stream"] == true)
        .collect();
    assert_eq!(streamed, [true, false, false, false, false]);
}

#[tokio::test]
async fn rows_of_many_minutes_are_gathered_by_otake_and_seen_before_they_are_written() {
    let (harness, script) = Harness::scripted(vec![
        // A note needs its ending: the model is told at once, not the person at apply.
        calls(
            "gather_minutes",
            json!({"path": "Daftar kebutuhan", "part": "requirements", "folder": "MoM",
                   "why": "Every requirement of the meetings in one list"}),
        ),
        calls(
            "gather_minutes",
            json!({"path": "Daftar kebutuhan.md", "part": "requirements", "folder": "MoM",
                   "why": "Every requirement of the meetings in one list"}),
        ),
        // No minutes have rows of risks: the model is told, and nothing joins the plan.
        calls(
            "gather_minutes",
            json!({"path": "Risiko.md", "part": "risks", "folder": "MoM", "why": "Every risk"}),
        ),
        calls(
            "show",
            json!({"title": "Daftar", "blocks": [{"type": "text", "text": "Dua kebutuhan."}]}),
        ),
        says("Done."),
    ])
    .await;
    let session = harness.state.session(&harness.id).await.unwrap();
    for (path, date, row) in [
        (
            "MoM/Gudang - Minutes.md",
            "2026-04-30",
            "| RQ-01 | Label rak | Belum dipastikan |",
        ),
        (
            "MoM/Pembelian - Minutes.md",
            "2026-04-22",
            "| RQ-01 | Cetak PO | Perlu custom |",
        ),
    ] {
        let minutes = format!(
            "---\ntype: minutes\ndate: {date}\n---\n# Notulen\n\n## 9. Kebutuhan\n\n\
| No | Kebutuhan | Jawaban |\n|---|---|---|\n{row}\n"
        );
        session.create_note(path, &minutes).await.unwrap();
    }

    let (status, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "Daftar semua kebutuhan dari notulen"})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let run = started["id"].as_str().unwrap().to_owned();
    let done = harness.settled(&run).await;
    assert_eq!(done["state"], "done", "{done}");
    let plan = done["plan"].as_array().unwrap();
    assert_eq!(plan.len(), 1, "{done}");
    assert_eq!(plan[0]["verb"], "Gather");
    assert_eq!(plan[0]["what"], "Daftar kebutuhan.md");
    assert_eq!(plan[0]["more"], true);
    // The model learns what will be gathered, and that the second list would be empty.
    let seen: Vec<String> = script
        .seen
        .lock()
        .unwrap()
        .iter()
        .map(Value::to_string)
        .collect();
    assert!(seen[1].contains("`path` must end in .md"), "{}", seen[1]);
    assert!(
        seen[2].contains("2 rows of requirements from 2 minutes under MoM."),
        "{}",
        seen[2]
    );
    assert!(
        seen[3].contains("No minutes under MoM have rows of risks."),
        "{}",
        seen[3]
    );

    // A person sees every row before applying, and nothing is written until then.
    let (status, full) = harness
        .send(Method::GET, &format!("/agent/runs/{run}/plan/0"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{full}");
    let note = "# Daftar kebutuhan\n\n\
| Minutes | No | Kebutuhan | Jawaban |\n| --- | --- | --- | --- |\n\
| Pembelian | RQ-01 | Cetak PO | Perlu custom |\n\
| Gudang | RQ-01 | Label rak | Belum dipastikan |\n\n\
## Minutes\n\n\
- [[MoM/Pembelian - Minutes.md|Pembelian]]\n\
- [[MoM/Gudang - Minutes.md|Gudang]]\n";
    assert_eq!(full["parts"][0]["text"], note, "{full}");
    assert!(!harness.file("Daftar kebutuhan.md").exists());

    let (status, applying) = harness
        .send(
            Method::POST,
            &format!("/agent/runs/{run}/apply"),
            Some(json!({"items": [0]})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{applying}");
    let applied = harness.applied(&run).await;
    assert_eq!(applied["plan"][0]["state"], "done", "{applied}");
    assert_eq!(
        std::fs::read_to_string(harness.file("Daftar kebutuhan.md")).unwrap(),
        note
    );
}

#[tokio::test]
async fn a_run_limited_to_a_folder_proposes_nothing_outside_it() {
    let harness = Harness::new(vec![
        calls(
            "write_note",
            json!({"path": "Plan2.md", "content": "x", "why": "outside"}),
        ),
        says("Nothing to change in that folder."),
    ])
    .await;
    let session = harness.state.session(&harness.id).await.unwrap();
    session.create_folder("Projects").await.unwrap();
    session
        .create_note("Projects/Plan.md", "# Plan\n")
        .await
        .unwrap();

    let (status, _) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "Tidy", "scope": "Missing"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "Tidy", "scope": "Projects"})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let done = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["plan"], json!([]), "{done}");
    assert_eq!(done["blocks"][0]["type"], "text");
}

#[tokio::test]
async fn a_move_to_where_the_file_is_and_a_repeated_proposal_stay_out_of_the_plan() {
    let harness = Harness::new(vec![
        calls(
            "move",
            json!({"from": "Plan.md", "to": "Plan.md", "why": "it is in the right place"}),
        ),
        calls(
            "move",
            json!({"from": "Plan.md", "to": "Archive/Plan.md", "why": "older notes live there"}),
        ),
        calls(
            "move",
            json!({"from": "Plan.md", "to": "Archive/Plan.md", "why": "older notes live there"}),
        ),
        says("One move proposed."),
    ])
    .await;
    let session = harness.state.session(&harness.id).await.unwrap();
    session.create_note("Plan.md", "# Plan\n").await.unwrap();

    let (status, started) = harness
        .send(Method::POST, "/agent/runs", Some(json!({"ask": "Tidy"})))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let done = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let plan = done["plan"].as_array().unwrap();
    assert_eq!(plan.len(), 1, "{done}");
    assert_eq!(plan[0]["verb"], "Move");
    assert_eq!(plan[0]["to"], "Archive/Plan.md");
}

/// A plugin can bring an agent of its own. Otake runs it with the plugin's instructions and
/// brief, the tools the agent names and the tools that read, and the model the workspace
/// named for it. Its tools are lent the files that came with the request, and are not the
/// workspace's own agent's to call.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_of_a_plugin_runs_with_its_own_instructions_tools_and_model() {
    let (harness, script) = Harness::scripted(vec![
        // The plugin's agent.
        calls("sample_recite", json!({})),
        // A tool of the workspace's agent is not this agent's, whatever the model asks for.
        calls("delete", json!({"path": "Brief.md", "why": "Not needed"})),
        calls(
            "show",
            json!({"title": "Lampiran", "blocks": [
                {"type": "text", "text": "Satu berkas ikut."},
                {"type": "media", "path": "Clip.mp4"},
            ]}),
        ),
        says("Done."),
        // The workspace's own agent: the tool the plugin's agent keeps is not its to call.
        calls("sample_recite", json!({})),
        calls(
            "show",
            json!({"title": "Tidak ada", "blocks": [{"type": "text", "text": "Bukan alat saya."}]}),
        ),
        says("Done."),
    ])
    .await;
    crate::plugins::testing::with_sample(&harness.state, &harness.id, &[""], |manifest| manifest)
        .await;
    let session = harness.state.session(&harness.id).await.unwrap();
    session.create_note("Brief.md", "# Brief\n").await.unwrap();
    std::fs::write(harness.file("Clip.mp4"), b"not really a video").unwrap();
    let mut settings = serde_json::to_value(session.settings()).unwrap();
    settings["agent"]["models"] = json!({"sample:helper": "helper-model"});
    session.update_settings(settings).await.unwrap();

    // The apps list the agent beside the workspace's own.
    let (_, agent) = harness.send(Method::GET, "/agent", None).await;
    assert_eq!(
        agent["agents"],
        json!([{
            "id": "sample:helper",
            "name": "Sample helper",
            "plugin": "Sample",
            "description": "Says what came with a request.",
            "suggestions": ["What did I attach?"],
        }])
    );

    let (status, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({
                "ask": "Apa yang saya lampirkan?",
                "agent": "sample:helper",
                "attachments": ["Brief.md"],
            })),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    assert_eq!(started["agent"], "sample:helper");
    let done = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["agent"], "sample:helper");
    assert_eq!(
        done["blocks"][1],
        json!({"type": "media", "path": "Clip.mp4"})
    );
    assert_eq!(done["plan"], json!([]), "{done}");
    assert!(harness.file("Brief.md").exists());

    let (status, unknown) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "Halo", "agent": "sample:nobody"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{unknown}");

    let (_, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "Pakai alat sample"})),
        )
        .await;
    let own = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(own["state"], "done", "{own}");
    assert_eq!(own.get("agent"), None, "{own}");

    let seen = script.seen.lock().unwrap().clone();
    let tools = |request: &Value| -> Vec<String> {
        request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap().to_owned())
            .collect()
    };
    // What the plugin's agent is told: who it is, the plugin's instructions and its brief,
    // with the model the workspace named for it.
    let told = seen[0].to_string();
    assert_eq!(seen[0]["model"], "helper-model");
    for part in [
        "You are Sample helper, an agent that the plugin Sample brings",
        "You recite what a request brought along, with the tool recite.",
        "The sample's helper was asked after",
        "- Brief.md",
    ] {
        assert!(told.contains(part), "{part} is missing: {told}");
    }
    let given = tools(&seen[0]);
    for name in ["sample_recite", "read", "search", "decode", "show"] {
        assert!(given.contains(&name.to_owned()), "{name}: {given:?}");
    }
    for name in [
        "delete",
        "write_note",
        "remember",
        "sample_count",
        "sample_note",
    ] {
        assert!(!given.contains(&name.to_owned()), "{name}: {given:?}");
    }
    // Its tool was lent the file that came with the request.
    assert!(
        seen[1].to_string().contains("Brief.md has 8 bytes."),
        "{}",
        seen[1]
    );
    assert!(
        seen[2].to_string().contains("unknown tool: delete"),
        "{}",
        seen[2]
    );

    // The workspace's own agent runs with the workspace's model and without that tool.
    assert_eq!(seen[4]["model"], "scripted");
    let given = tools(&seen[4]);
    assert!(given.contains(&"sample_count".to_owned()), "{given:?}");
    assert!(!given.contains(&"sample_recite".to_owned()), "{given:?}");
    assert!(
        seen[5].to_string().contains("unknown tool: sample_recite"),
        "{}",
        seen[5]
    );
}

/// The tools of a plugin join the agent's. One that reads runs for the agent. One that
/// changes something waits in the plan, and runs when a person applies it. The same tools
/// are there for MCP clients, where a connection that only reads cannot call one that
/// changes something.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plugins_tool_that_changes_something_waits_in_the_plan() {
    let harness = Harness::new(vec![
        calls("sample_count", json!({})),
        calls(
            "sample_note",
            json!({
                "path": "From a plugin.md",
                "text": "written by the sample",
                "why": "The person asked for a note.",
            }),
        ),
        calls(
            "show",
            json!({"title": "Noted", "blocks": [{"type": "text", "text": "A note is proposed."}]}),
        ),
        says("Done."),
    ])
    .await;
    crate::plugins::testing::with_sample(&harness.state, &harness.id, &[""], |manifest| manifest)
        .await;

    let (status, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "Write a note with the sample"})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let run = started["id"].as_str().unwrap().to_owned();
    let done = harness.settled(&run).await;
    assert_eq!(done["state"], "done", "{done}");
    let steps = done["steps"].to_string();
    assert!(steps.contains("Using sample count"), "{steps}");

    // The plan names the plugin and what its tool would do; nothing has happened yet.
    let plan = done["plan"].as_array().unwrap();
    assert_eq!(plan.len(), 1, "{done}");
    assert_eq!(plan[0]["verb"], "Sample");
    assert_eq!(plan[0]["what"], "Write From a plugin.md");
    assert_eq!(plan[0]["why"], "The person asked for a note.");
    assert!(!harness.file("From a plugin.md").exists());

    // What the plugin would be sent can be read in full before it is applied.
    assert_eq!(plan[0]["more"], true, "{done}");
    let (status, full) = harness
        .send(Method::GET, &format!("/agent/runs/{run}/plan/0"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{full}");
    assert_eq!(
        full["parts"],
        json!([{
            "label": "Sent to the plugin",
            "text": "path: From a plugin.md\ntext: written by the sample",
        }])
    );
    let (status, _) = harness
        .send(Method::GET, &format!("/agent/runs/{run}/plan/1"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, applying) = harness
        .send(
            Method::POST,
            &format!("/agent/runs/{run}/apply"),
            Some(json!({"items": [0]})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{applying}");
    let applied = harness.applied(&run).await;
    assert_eq!(applied["plan"][0]["state"], "done", "{applied}");
    assert_eq!(
        std::fs::read_to_string(harness.file("From a plugin.md")).unwrap(),
        "written by the sample"
    );

    // MCP: the tools of the plugin are tools of the server, listed and called by name.
    let session = harness.state.session(&harness.id).await.unwrap();
    let who = |access| crate::mcp::Who {
        caller: crate::state::Caller::token(access, "t1", "test"),
        local: false,
        origin: String::new(),
    };
    let (reader, writer) = (
        who(crate::instance::Access::Read),
        who(crate::instance::Access::Write),
    );
    let ask = |who: crate::mcp::Who, method: &str, params: Value| {
        let state = harness.state.clone();
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        async move {
            crate::mcp::handle(&state, &who, message)
                .await
                .expect("an answer")["result"]
                .clone()
        }
    };
    let names = |listed: &Value| -> Vec<String> {
        listed["tools"]
            .as_array()
            .expect("the tools")
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .filter(|name| name.starts_with("sample_"))
            .map(str::to_owned)
            .collect()
    };
    let listed = ask(writer.clone(), "tools/list", json!({})).await;
    assert_eq!(names(&listed), ["sample_count", "sample_note"]);
    // A connection that only reads is not shown what changes something.
    let listed = ask(reader.clone(), "tools/list", json!({})).await;
    assert_eq!(names(&listed), ["sample_count"]);

    let call = |name: &str, arguments: Value| json!({"name": name, "arguments": arguments});
    let counted = ask(
        reader.clone(),
        "tools/call",
        call("sample_count", json!({})),
    )
    .await;
    assert_eq!(counted["isError"], false, "{counted}");
    assert!(
        counted["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("Called ")),
        "{counted}"
    );
    let note = json!({"path": "By MCP.md", "text": "hello"});
    let refused = ask(reader, "tools/call", call("sample_note", note.clone())).await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(session.read_note("By MCP.md").is_err());
    let written = ask(writer, "tools/call", call("sample_note", note)).await;
    assert_eq!(written["isError"], false, "{written}");
    assert_eq!(session.read_note("By MCP.md").unwrap().content, "hello");
}

/// The model is given the documentation rules of the workspace and the files that came with
/// the request, and reads an attached document with `decode`.
#[tokio::test]
async fn the_rules_and_the_attached_files_reach_the_model_which_decodes_what_it_is_given() {
    let (harness, script) = Harness::scripted(vec![
        calls("decode", json!({"path": "Inbox/memo.txt"})),
        calls(
            "move",
            json!({"from": "Inbox/memo.txt", "to": "03. MOM/memo.txt", "why": "rule 3: minutes go in 03. MOM"}),
        ),
        says("Filed the memo by the rules."),
    ])
    .await;
    let session = harness.state.session(&harness.id).await.unwrap();
    session
        .create_note("Rules.md", "# Rules\n\nMinutes live in 03. MOM.\n")
        .await
        .unwrap();
    let mut settings = session.settings_view();
    settings["rules"] = json!({"file": "Rules.md"});
    session.update_settings(settings).await.unwrap();
    std::fs::create_dir_all(harness.file("Inbox")).unwrap();
    std::fs::write(
        harness.file("Inbox/memo.txt"),
        "Rapat 22 April: PO harus disetujui.\n",
    )
    .unwrap();
    session
        .rescan(vec!["Inbox/memo.txt".to_owned()])
        .await
        .unwrap();

    // A file that is not in the workspace is refused, and so are too many.
    let (status, _) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "File it", "attachments": ["Inbox/nowhere.txt"]})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let many: Vec<String> = (0..11).map(|n| format!("f{n}.txt")).collect();
    let (status, _) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "File it", "attachments": many})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "File the attached memo", "attachments": ["Inbox/memo.txt"]})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    assert_eq!(started["attached"], json!(["Inbox/memo.txt"]));
    let done = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["plan"][0]["verb"], "Move", "{done}");

    let seen = script.seen.lock().unwrap().clone();
    let first = seen[0].to_string();
    assert!(
        first.contains("Minutes live in 03. MOM."),
        "the rules: {first}"
    );
    assert!(first.contains("Files attached to this request"), "{first}");
    assert!(first.contains("- Inbox/memo.txt"), "{first}");
    // The text `decode` gave the model, in the request after it.
    let second = seen[1].to_string();
    assert!(second.contains("PO harus disetujui"), "{second}");
}

/// Looking something up in the system behind a plugin is a step each, so a run that has a
/// plugin's tools gets the longer limit and finishes where thirty steps would stop it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_with_a_plugins_tools_may_take_more_than_thirty_steps() {
    let mut script: Vec<Reply> = (0..34).map(|_| calls("sample_count", json!({}))).collect();
    script.push(says("Looked it all up."));
    let harness = Harness::new(script).await;
    crate::plugins::testing::with_sample(&harness.state, &harness.id, &[""], |manifest| manifest)
        .await;
    let (status, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "Check every record with the sample"})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let done = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert!(
        done["steps"]
            .as_array()
            .is_some_and(|steps| steps.len() >= 34),
        "{done}"
    );
}

/// A file longer than one answer is read to its end: each part says where the next starts.
#[tokio::test]
async fn a_long_file_is_read_in_parts_to_its_end() {
    let (harness, script) = Harness::scripted(vec![
        calls("read", json!({"path": "Long.md"})),
        calls("read", json!({"path": "Long.md", "from": 24000})),
        calls("decode", json!({"path": "Inbox/long.txt", "from": 24000})),
        says("Read to the end."),
    ])
    .await;
    let session = harness.state.session(&harness.id).await.unwrap();
    let mut text: String = (1..=600)
        .map(|n| format!("Baris {n}: barang diterima sesuai PO dan dicatat.\n"))
        .collect();
    text.push_str("Butir terakhir: PM-C-23.\n");
    let length = text.chars().count();
    assert!(length > 24_000 && length < 36_000, "{length}");
    session.create_note("Long.md", &text).await.unwrap();
    std::fs::create_dir_all(harness.file("Inbox")).unwrap();
    std::fs::write(harness.file("Inbox/long.txt"), &text).unwrap();
    session
        .rescan(vec!["Inbox/long.txt".to_owned()])
        .await
        .unwrap();

    let (status, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "Read the long files to their end"})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let done = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");

    let seen = script.seen.lock().unwrap().clone();
    // The first part: the start of the note, and where to go on.
    let first = seen[1].to_string();
    assert!(first.contains("Baris 1: barang diterima"), "{first}");
    assert!(first.contains("[Part: characters 0 to "), "{first}");
    assert!(first.contains("Read again with `from` "), "{first}");
    assert!(!first.contains("Butir terakhir"), "{first}");
    // The last part of the note, then of the file `decode` reads.
    for (request, what) in [(&seen[2], "read"), (&seen[3], "decode")] {
        let last = request["messages"]
            .as_array()
            .and_then(|messages| messages.last())
            .map(Value::to_string)
            .unwrap_or_default();
        assert!(last.contains("Butir terakhir: PM-C-23."), "{what}: {last}");
        assert!(
            last.contains("[Part: characters 24000 to "),
            "{what}: {last}"
        );
        assert!(last.contains(", the end of the text.]"), "{what}: {last}");
    }
}

/// An admin token for the harness's server, beside its device token.
fn admin_of(harness: &Harness) -> String {
    harness
        .state
        .instance()
        .add_token("admin", crate::instance::Role::Admin, None)
        .expect("an admin token")
        .1
}

/// The agent makes a schedule in a run, the schedule starts runs by itself, and what such a
/// run proposes is applied when its schedule was granted that, and waits for a person when
/// it was not. Every run and every coming time is a task with where it stands.
#[tokio::test]
async fn a_schedule_runs_by_itself_and_applies_only_what_it_was_granted() {
    let harness = Harness::new(vec![
        // The run a person asked for: it makes the schedule.
        calls("schedules", json!({})),
        calls(
            "schedule_set",
            json!({
                "title": "Morning report",
                "ask": "Write what changed since yesterday to Reports/Today.md.",
                "when": {"kind": "daily", "time": "07:00"},
                "may": {"changes": true},
            }),
        ),
        says("A schedule runs every day at 07:00."),
        // Its first run by itself: both changes are granted and applied.
        calls(
            "write_note",
            json!({"path": "Reports/Today.md", "content": "# Today\n\nNothing changed.\n", "why": "The report the schedule asks for"}),
        ),
        calls("show", json!({"title": "Morning report", "blocks": [{"type": "text", "text": "Written."}]})),
        says("Done."),
        // A schedule that was granted nothing: its change waits.
        calls(
            "write_note",
            json!({"path": "Reports/Other.md", "content": "# Other\n", "why": "Asked for by the schedule"}),
        ),
        says("One change waits."),
    ])
    .await;

    let (status, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "Every morning at 7, write a report of what changed"})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let asked = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(asked["state"], "done", "{asked}");
    assert!(
        asked["steps"]
            .as_array()
            .unwrap()
            .contains(&json!("Setting the schedule \"Morning report\"")),
        "{asked}"
    );

    let (status, listed) = harness.send(Method::GET, "/agent/schedules", None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let schedule = listed["schedules"][0].clone();
    assert_eq!(schedule["title"], "Morning report");
    assert_eq!(schedule["text"], "Every day at 07:00");
    assert_eq!(schedule["by_agent"], true);
    assert_eq!(schedule["grants"]["changes"], true);
    assert_eq!(schedule["grants"]["browser"], false);
    let id = schedule["id"].as_str().unwrap().to_owned();
    let next = schedule["next"].as_i64().expect("a next time");
    // A writer may grant changes, and nothing that is an admin's to hand out.
    assert_eq!(listed["may_grant"]["changes"], true);
    assert_eq!(listed["may_grant"]["browser"], false);

    // Nothing is due before its time; at its time it runs, as the person who asked.
    super::run_due(&harness.state, next - 1000).await;
    let (_, before) = harness.send(Method::GET, "/agent/tasks", None).await;
    let statuses = |tasks: &Value| -> Vec<String> {
        tasks["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|task| {
                format!(
                    "{}:{}",
                    task["kind"].as_str().unwrap(),
                    task["status"].as_str().unwrap()
                )
            })
            .collect()
    };
    assert_eq!(statuses(&before), ["run:done", "schedule:scheduled"]);

    super::run_due(&harness.state, next).await;
    let (_, tasks) = harness.send(Method::GET, "/agent/tasks", None).await;
    let run = tasks["tasks"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(tasks["tasks"][0]["schedule"]["title"], "Morning report");
    let done = harness.settled(&run).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["origin"]["schedule"], id.as_str());
    let applied = harness.applied(&run).await;
    assert_eq!(applied["plan"][0]["state"], "done", "{applied}");
    assert!(harness.file("Reports/Today.md").is_file());
    let (_, after) = harness.send(Method::GET, "/agent/tasks", None).await;
    assert_eq!(
        statuses(&after),
        ["run:done", "run:done", "schedule:scheduled"]
    );
    let (_, home) = harness.send(Method::GET, "/briefing", None).await;
    assert_eq!(home["tasks"], json!([]));

    // A person makes a schedule that may only read. A writer cannot give it the browser.
    let once = json!({"kind": "every", "minutes": 60});
    let (status, refused) = harness
        .send(
            Method::POST,
            "/agent/schedules",
            Some(json!({"ask": "Look at the site", "when": once, "grants": {"browser": true}})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let (status, reader) = harness
        .send(
            Method::POST,
            "/agent/schedules",
            Some(json!({"title": "Hourly look", "ask": "Write Reports/Other.md", "when": once})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{reader}");
    assert_eq!(reader["by_agent"], false);
    let reader_id = reader["id"].as_str().unwrap().to_owned();

    // Run now, besides its times: what it proposes waits for a person, here and on Home.
    let (status, started) = harness
        .send(
            Method::POST,
            &format!("/agent/schedules/{reader_id}/run"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let waiting = started["id"].as_str().unwrap().to_owned();
    let left = harness.settled(&waiting).await;
    assert_eq!(left["plan"][0]["state"], "proposed", "{left}");
    assert!(!harness.file("Reports/Other.md").exists());
    let (_, tasks) = harness.send(Method::GET, "/agent/tasks", None).await;
    assert_eq!(tasks["tasks"][0]["status"], "needs_action", "{tasks}");
    assert_eq!(tasks["tasks"][0]["needs"], "Its changes wait to be applied");
    let (_, home) = harness.send(Method::GET, "/briefing", None).await;
    assert_eq!(home["tasks"][0]["id"], waiting.as_str(), "{home}");

    // The person applies it, and nothing waits any more.
    let (status, _) = harness
        .send(
            Method::POST,
            &format!("/agent/runs/{waiting}/apply"),
            Some(json!({"items": [0]})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    harness.applied(&waiting).await;
    assert!(harness.file("Reports/Other.md").is_file());
    let (_, home) = harness.send(Method::GET, "/briefing", None).await;
    assert_eq!(home["tasks"], json!([]));

    // Switched off it has no next time; removed it is gone.
    let (status, off) = harness
        .send(
            Method::PUT,
            &format!("/agent/schedules/{id}"),
            Some(json!({"enabled": false})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["next"], Value::Null);
    let (status, _) = harness
        .send(
            Method::DELETE,
            &format!("/agent/schedules/{reader_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, listed) = harness.send(Method::GET, "/agent/schedules", None).await;
    assert_eq!(listed["schedules"].as_array().unwrap().len(), 1);
}

/// A run that left changes nobody wants is dismissed, and a scheduled run that failed
/// asks for a person until it is.
#[tokio::test]
async fn what_needs_a_person_is_listed_until_it_is_dismissed() {
    let harness = Harness::new(vec![
        calls(
            "delete",
            json!({"path": "Old.md", "why": "It looks unused"}),
        ),
        says("One change is proposed."),
        Reply::Refuse("The model is not there.".into()),
    ])
    .await;
    let session = harness.state.session(&harness.id).await.unwrap();
    session.create_note("Old.md", "# Old\n").await.unwrap();

    let (_, started) = harness
        .send(Method::POST, "/agent/runs", Some(json!({"ask": "Tidy"})))
        .await;
    let run = started["id"].as_str().unwrap().to_owned();
    harness.settled(&run).await;
    let (_, home) = harness.send(Method::GET, "/briefing", None).await;
    assert_eq!(
        home["tasks"][0]["needs"], "Its changes wait to be applied",
        "{home}"
    );
    assert_eq!(home["tasks"][0]["changes"], 1, "{home}");
    let (status, dismissed) = harness
        .send(Method::POST, &format!("/agent/runs/{run}/dismiss"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{dismissed}");
    let (_, home) = harness.send(Method::GET, "/briefing", None).await;
    assert_eq!(home["tasks"], json!([]));
    assert!(harness.file("Old.md").is_file());

    let (_, schedule) = harness
        .send(
            Method::POST,
            "/agent/schedules",
            Some(json!({"ask": "Report", "when": {"kind": "every", "minutes": 30}})),
        )
        .await;
    let (_, started) = harness
        .send(
            Method::POST,
            &format!("/agent/schedules/{}/run", schedule["id"].as_str().unwrap()),
            None,
        )
        .await;
    let failed = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(failed["state"], "failed", "{failed}");
    let (_, tasks) = harness.send(Method::GET, "/agent/tasks", None).await;
    assert_eq!(tasks["tasks"][0]["status"], "needs_action", "{tasks}");
    assert_eq!(tasks["tasks"][0]["needs"], "It failed");
    // A run that is not waiting takes no answer.
    let admin = admin_of(&harness);
    let (status, _) = send(
        &harness.app,
        Method::POST,
        &harness.uri(&format!("/agent/runs/{run}/answer")),
        &admin,
        Some(json!({"allow": true})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

/// The vault is an admin's: its values are written and never answered, and the agent is
/// told what it holds without them.
#[tokio::test]
async fn the_vault_keeps_its_values_from_every_answer_and_from_the_model() {
    let (harness, script) =
        Harness::scripted(vec![calls("secrets", json!({})), says("Seen.")]).await;
    let admin = admin_of(&harness);
    let as_admin = |method: Method, rest: &str, body: Option<Value>| {
        let (app, uri, admin) = (harness.app.clone(), harness.uri(rest), admin.clone());
        async move { send(&app, method, &uri, &admin, body).await }
    };

    let secret = json!({
        "name": "Epicor",
        "note": "The service account",
        "sites": ["https://epicor.example.com/login"],
        "fields": {"username": "budi", "password": "rahasia-123"},
    });
    let (status, _) = harness
        .send(Method::POST, "/vault", Some(secret.clone()))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a device token is no admin");
    let (status, _) = harness.send(Method::GET, "/vault", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, made) = as_admin(Method::POST, "/vault", Some(secret)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["sites"], json!(["epicor.example.com"]));
    assert_eq!(made["fields"], json!(["password", "username"]));
    assert_eq!(made["agents"], "ask");
    let id = made["id"].as_str().unwrap().to_owned();
    let (status, changed) = as_admin(
        Method::PUT,
        &format!("/vault/{id}"),
        Some(json!({"agents": "free", "fields": {"password": "baru-456"}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["agents"], "free");
    let (_, listed) = as_admin(Method::GET, "/vault", None).await;
    for answer in [&made, &changed, &listed] {
        let text = answer.to_string();
        assert!(
            !text.contains("rahasia") && !text.contains("baru-456") && !text.contains("budi"),
            "{text}"
        );
    }

    // A secret marked for free use is one a writer may grant a schedule; the agent sees
    // its name and what it is for, never what it holds.
    let (_, schedules) = harness.send(Method::GET, "/agent/schedules", None).await;
    assert_eq!(schedules["may_grant"]["secrets"], json!(["Epicor"]));
    let session = harness.state.session(&harness.id).await.unwrap();
    let mut settings = session.settings_view();
    settings["agent"] = json!({"browser": true, "sites": ["Epicor.example.com", "*.example.org"]});
    session.update_settings(settings).await.unwrap();
    assert_eq!(
        session.settings().agent.sites,
        ["epicor.example.com", "*.example.org"]
    );
    let (_, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "What can you sign in to?"})),
        )
        .await;
    let done = harness.settled(started["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let seen = script.seen.lock().unwrap().clone();
    let told = seen[1].to_string();
    assert!(
        told.contains("Epicor") && told.contains("epicor.example.com"),
        "{told}"
    );
    assert!(told.contains("may be used without asking"), "{told}");
    for request in &seen {
        let text = request.to_string();
        assert!(
            !text.contains("baru-456") && !text.contains("budi"),
            "{text}"
        );
    }
    // The browser's tools are offered where the workspace switched the browser on.
    assert!(seen[0].to_string().contains("browser_open"));

    let (status, _) = as_admin(Method::DELETE, &format!("/vault/{id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, listed) = as_admin(Method::GET, "/vault", None).await;
    assert_eq!(listed, json!([]));
}

/// The agent signs in to a site with a secret of the vault that needs a yes, reads what is
/// behind the sign-in and saves a picture of it: with a real browser, where the environment
/// names one (`OTAKE_TEST_BROWSER`). The model never sees what the vault holds.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_agent_signs_in_with_the_vault_after_a_yes_and_saves_a_picture() {
    let Some(browser) = crate::browser::page::live::browser() else {
        return;
    };
    let site = crate::browser::page::live::site().await;
    // The controls of the sign-in page, in the order the page has them.
    let (harness, script) = Harness::scripted(vec![
        calls("browser_open", json!({"url": site})),
        calls("browser_type", json!({"control": 1, "secret": "Portal"})),
        calls(
            "browser_type",
            json!({"control": 2, "secret": "portal", "submit": true}),
        ),
        calls(
            "browser_screenshot",
            json!({"save_as": "Reports/report.png", "whole": true, "why": "The report asked for"}),
        ),
        calls(
            "show",
            json!({"title": "Report", "blocks": [{"type": "text", "text": "120 bolts."}]}),
        ),
        says("Done."),
    ])
    .await;
    let admin = admin_of(&harness);
    {
        let mut instance = harness.state.instance();
        instance.file_mut().browser = browser;
    }
    let session = harness.state.session(&harness.id).await.unwrap();
    let mut settings = session.settings_view();
    settings["agent"] = json!({"browser": true, "sites": ["127.0.0.1"]});
    session.update_settings(settings).await.unwrap();
    let (status, secret) = send(
        &harness.app,
        Method::POST,
        &harness.uri("/vault"),
        &admin,
        Some(json!({
            "name": "Portal",
            "sites": ["127.0.0.1"],
            "fields": {"username": "budi", "password": "rahasia-123"},
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{secret}");

    let (_, started) = harness
        .send(
            Method::POST,
            "/agent/runs",
            Some(json!({"ask": "Sign in to the portal and save the report"})),
        )
        .await;
    let run = started["id"].as_str().unwrap().to_owned();

    // The run stops at the secret and asks. Until someone says yes, it is a task that
    // needs a person, here and on Home.
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let (_, now) = harness
            .send(Method::GET, &format!("/agent/runs/{run}"), None)
            .await;
        if now["waiting"].is_object() {
            assert!(
                now["waiting"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("\"Portal\""),
                "{now}"
            );
            break;
        }
        assert_eq!(now["state"], "running", "{now}");
        assert!(Instant::now() < deadline, "the run never asked: {now}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (_, home) = harness.send(Method::GET, "/briefing", None).await;
    assert_eq!(
        home["tasks"][0]["needs"], "It waits for your answer",
        "{home}"
    );
    // The yes is an admin's.
    let answer = format!("/agent/runs/{run}/answer");
    let (status, _) = harness
        .send(Method::POST, &answer, Some(json!({"allow": true})))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &harness.app,
        Method::POST,
        &harness.uri(&answer),
        &admin,
        Some(json!({"allow": true})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let done = harness.settled(&run).await;
    assert_eq!(done["state"], "done", "{done}");
    assert!(done.get("waiting").is_none(), "{done}");
    let steps = done["steps"].to_string();
    assert!(
        steps.contains("Typing \\\"Portal\\\" from the vault"),
        "{steps}"
    );
    assert!(
        steps.contains("Taking a picture of the page for Reports/report.png"),
        "{steps}"
    );
    let shots = done["shots"].as_array().unwrap();
    assert!(shots.len() >= 3, "{done}");
    assert_eq!(shots.last().unwrap()["title"], "Monthly report");
    assert_eq!(shots.last().unwrap()["asked"], true);

    // What the model was told: the pages, never a value of the vault.
    let seen = script.seen.lock().unwrap().clone();
    let told: String = seen.iter().map(Value::to_string).collect();
    assert!(
        told.contains("# Monthly report") && told.contains("Bolts | 120"),
        "{told}"
    );
    assert!(told.contains("User name = (filled)"), "{told}");
    assert!(
        !told.contains("rahasia-123") && !told.contains("budi"),
        "{told}"
    );

    // The picture is served to whoever sees the run, and saved when the plan is applied.
    let file = shots.last().unwrap()["file"].as_str().unwrap();
    let request = Request::builder()
        .uri(harness.uri(&format!("/agent/runs/{run}/shots/{file}")))
        .header(header::AUTHORIZATION, format!("Bearer {}", harness.token))
        .body(Body::empty())
        .unwrap();
    let picture = harness.app.clone().oneshot(request).await.unwrap();
    assert_eq!(picture.status(), StatusCode::OK);
    assert_eq!(picture.headers()["content-type"], "image/png");
    let (status, _) = harness
        .send(
            Method::GET,
            &format!("/agent/runs/{run}/shots/..%2Fruns.json"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    assert_eq!(done["plan"][0]["verb"], "Save", "{done}");
    assert!(!harness.file("Reports/report.png").exists());
    let (status, _) = harness
        .send(
            Method::POST,
            &format!("/agent/runs/{run}/apply"),
            Some(json!({"items": [0]})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let applied = harness.applied(&run).await;
    assert_eq!(applied["plan"][0]["state"], "done", "{applied}");
    let saved = std::fs::read(harness.file("Reports/report.png")).expect("the picture");
    assert!(saved.starts_with(b"\x89PNG"));
}
