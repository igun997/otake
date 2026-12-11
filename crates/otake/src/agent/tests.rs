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
    /// A Chat Completions answer.
    Answer(Value),
    /// The server refuses the request with this message.
    Refuse(String),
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
    script.seen.lock().unwrap().push(request);
    let reply = script.replies.lock().unwrap().pop_front();
    match reply {
        Some(Reply::Answer(answer)) => Json(answer).into_response(),
        Some(Reply::Refuse(message)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"message": message}})),
        )
            .into_response(),
        None => (StatusCode::INTERNAL_SERVER_ERROR, "the script is over").into_response(),
    }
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
