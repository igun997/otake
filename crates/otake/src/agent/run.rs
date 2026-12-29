//! One run of the agent: the rig agent loop over the workspace's model, and
//! how its outcome is kept. Also applying a plan, which runs the proposed
//! calls through the MCP executor as the person who applies.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use otake_core::history;
use otake_core::session::Session;
use rig_agent::agent::{AgentBuilder, AgentRunner, MultiTurnStreamItem};
use rig_core::providers::openai::OpenAIConfig;
use serde_json::Value;

use super::blocks::cut;
use super::runs::{Grants, ItemState, RunState, Runs, Stored};
use super::tools::{self, Ctx, Kept, Manner, Steps, AGENT_TURNS, LONG_TURNS, MAX_TURNS};
use crate::mcp::{self, Who};
use crate::state::AppState;

/// What the call behind a plan item is named when it saves a picture the run's browser took.
pub(crate) const SAVE_SHOT: &str = "save_shot";
const TITLE_MAX: usize = 80;
const ERROR_MAX: usize = 400;
/// How often a run goes on after the connection to its model broke.
const RESUMES: u64 = 3;
/// What the model is told when a run goes on after a break.
const GO_ON: &str = "The connection to you broke for a moment, and your last answer did not arrive. Go on from where you stopped. Do not repeat a step that is done. When that answer was a long one, such as a whole file, give it in smaller parts this time: a long answer is cut off on its way.";
/// The model calls a run gets to close with after it used the steps it has: enough to plan
/// the change it was working towards and to answer.
const CLOSING_TURNS: usize = 8;
/// What the model is told then.
const CLOSE: &str = "You have used the steps this run has. Look nothing more up. With what you found so far, do what was asked now: plan the change or give the answer, and say plainly what you could not check.";

/// What a run needs to go on: the workspace, who asked, and the run's id.
pub(crate) struct Job {
    pub(crate) ctx: Ctx,
    pub(crate) ask: String,
}

/// Run the agent for `job` and keep what it did. Runs in its own task.
pub(crate) async fn execute(job: Job) {
    let actor = job.ctx.who.caller.actor.clone();
    let ctx = job.ctx.clone();
    let outcome = history::acting(actor, answer(job)).await;
    // The run's browser goes with it.
    ctx.page.lock().await.take();
    ctx.change(|stored| finish(stored, outcome));
    if let Some(grants) = &ctx.grants {
        apply_granted(&ctx, grants).await;
    }
}

/// The plan items of a finished run that its grants cover: the changes to the workspace
/// when it may make them, and the changing tools of the plugins it was given.
async fn granted(ctx: &Ctx, grants: &Grants) -> Vec<usize> {
    let Some(stored) = ctx.runs.get(&ctx.run) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for (index, call) in stored.calls.iter().enumerate() {
        if stored.run.plan.get(index).map(|item| item.state) != Some(ItemState::Proposed) {
            continue;
        }
        let covered = match call.name.strip_prefix(tools::PLUGIN_CALL) {
            Some(tool) => match crate::plugins::tools::find(&ctx.state, &ctx.session, tool).await {
                Ok((live, _)) => grants.plugins.contains(&live.manifest.id),
                Err(_) => false,
            },
            None => {
                grants.changes
                    && (call.name == SAVE_SHOT || tools::PROPOSING.contains(&call.name.as_str()))
            }
        };
        if covered {
            items.push(index);
        }
    }
    items
}

/// Applies, without a person, what a scheduled run proposed and was granted. The rest of
/// its plan stays proposed, and the run then waits for a person.
async fn apply_granted(ctx: &Ctx, grants: &Grants) {
    let items = granted(ctx, grants).await;
    if ctx.runs.begin_granted(&ctx.run, &items).is_none() {
        return;
    }
    ctx.session.announce_agent(&ctx.run);
    apply(Apply {
        state: ctx.state.clone(),
        session: ctx.session.clone(),
        who: ctx.who.clone(),
        runs: ctx.runs.clone(),
        run: ctx.run.clone(),
        items,
    })
    .await;
}

/// Record how the run ended.
fn finish(stored: &mut Stored, outcome: Result<String, String>) {
    stored.run.applying = false;
    match outcome {
        Ok(text) => {
            stored.run.state = RunState::Done;
            if stored.run.blocks.is_empty() {
                stored.run.blocks = vec![tools::text_block(&text)];
            }
            if stored.run.title.is_empty() {
                stored.run.title = cut(&stored.run.ask, TITLE_MAX);
            }
        }
        Err(message) => {
            stored.run.state = RunState::Failed;
            stored.run.error = Some(cut(&message, ERROR_MAX));
        }
    }
}

/// The rig agent loop: the workspace's chat model, the tools, the preamble,
/// at most [`MAX_TURNS`] model calls, or [`LONG_TURNS`] for a run that takes many small
/// steps. Returns the model's final text.
async fn answer(job: Job) -> Result<String, String> {
    let Job { ctx, ask } = job;
    let llm = ctx.session.chat_model();
    // An agent of a plugin runs with the model the workspace named for it, when it named one.
    let named = ctx.agent.as_ref().and_then(|agent| {
        let models = ctx.session.settings().agent.models;
        models.get(&agent.id).map(|model| model.trim().to_owned())
    });
    let model_name = named
        .filter(|model| !model.is_empty())
        .unwrap_or_else(|| llm.model.clone());
    // The chat completions route: OpenAI-compatible servers often have no Responses API.
    let model = OpenAIConfig::new(llm.api_key.clone())
        .with_base_url(llm.base_url.clone())
        .client()
        .chat(model_name);
    let date = chrono::Local::now()
        .format("%Y-%m-%d %H:%M (%A)")
        .to_string();
    let (preamble, turns, definitions) = match &ctx.agent {
        Some(agent) => {
            let brief = agent.brief().await;
            let preamble =
                tools::agent_preamble(ctx.session.workspace().name(), &date, agent, &brief);
            let (definitions, _) = tools::build(&ctx).await?;
            (preamble, AGENT_TURNS, definitions)
        }
        None => own_setup(&ctx, &ask, &date).await?,
    };
    let agent = AgentBuilder::new(model)
        .preamble(preamble)
        .dynamic_tools(definitions)
        .build();
    // The reminder sits next to the request: a model reading files in another language otherwise
    // drifts into theirs.
    let request = format!(
        "{ask}\n\n(Reply in the language of the request above. File names and quotes stay as written.)"
    );
    // A run of many steps is many requests to the model, and one of them failing on its way
    // (a connection that broke, a gateway that had no answer) is not the model failing: the
    // run goes on with what was said so far.
    let kept = Kept::default();
    let run = |asked: &str, turns: usize| {
        let said = super::lock(&kept).clone();
        let runner = agent
            .prompt(asked)
            .max_turns(turns)
            .add_hook(Steps(ctx.clone(), kept.clone()));
        if said.is_empty() {
            runner
        } else {
            runner.history(said)
        }
    };
    let (mut asked, mut breaks) = (request.clone(), 0);
    // The failure of a run that used its steps, once it is closing.
    let mut spent: Option<String> = None;
    loop {
        let turns = if spent.is_some() {
            CLOSING_TURNS
        } else {
            turns
        };
        let streams = !super::lock(&ONE_PIECE).contains(&llm.base_url);
        let error = if streams {
            match streamed(run(&asked, turns)).await {
                Ok(text) => return Ok(text),
                Err(Unstreamed::OnePiece) => {
                    super::lock(&ONE_PIECE).insert(llm.base_url.clone());
                    super::lock(&kept).clear();
                    continue;
                }
                Err(Unstreamed::Failed(error)) => error,
            }
        } else {
            match run(&asked, turns).await {
                Ok(response) => return Ok(response.output()),
                Err(error) => error.to_string(),
            }
        };
        // A run that looked things up until its steps were gone has found things: it is told
        // to close with them, once, and what it found is not lost.
        if out_of_steps(&error) {
            if let Some(first) = spent {
                return Err(plain(&first));
            }
            if super::lock(&kept).len() <= 1 {
                return Err(plain(&error));
            }
            spent = Some(error);
            CLOSE.clone_into(&mut asked);
            continue;
        }
        if breaks == RESUMES || !broke_on_the_way(&error) {
            return Err(plain(&error));
        }
        breaks += 1;
        tracing::warn!("the connection to the model broke ({error}); the run goes on");
        tokio::time::sleep(std::time::Duration::from_secs(2 * breaks)).await;
        // With nothing answered yet there is nothing to go on from: the request is asked again.
        if super::lock(&kept).len() <= 1 {
            super::lock(&kept).clear();
            asked.clone_from(&request);
        } else {
            GO_ON.clone_into(&mut asked);
        }
    }
}

/// Whether a failure is the run having used the model calls it may make.
fn out_of_steps(error: &str) -> bool {
    let error = error.to_lowercase();
    error.contains("maxturns") || error.contains("max turn")
}

/// Whether a failure is of the way to the model and not the model's own answer: the request
/// did not arrive, the answer broke off, or a gateway in between had none.
fn broke_on_the_way(error: &str) -> bool {
    let error = error.to_lowercase();
    [
        "error sending request",
        "error decoding response body",
        "connection",
        "timed out",
        "broken pipe",
        "unexpected eof",
        "ended before it was whole",
        "502 bad gateway",
        "503 service",
        "504 gateway",
        "status code 502",
        "status code 503",
        "status code 504",
        "status code 520",
        "status code 522",
        "status code 524",
        "status code 529",
        "overloaded",
    ]
    .iter()
    .any(|sign| error.contains(sign))
}

/// What a run of the workspace's own agent is told, how many model calls it may make, and its
/// tools.
async fn own_setup(
    ctx: &Ctx,
    ask: &str,
    date: &str,
) -> Result<(String, usize, Vec<rig_agent::tool::DynamicTool>), String> {
    let rules = ctx.session.house_rules().await.map_err(|e| e.to_string())?;
    let memories = tools::memories_for(&ctx.session, ask).await;
    let manner = Manner {
        browser: ctx.browses(),
        unattended: ctx.grants.is_some(),
        applies: ctx.grants.as_ref().is_some_and(|grants| grants.changes),
    };
    let (definitions, plugins) = tools::build(ctx).await?;
    let turns = if manner.browser || manner.unattended || plugins {
        LONG_TURNS
    } else {
        MAX_TURNS
    };
    let preamble = tools::preamble(
        ctx.session.workspace().name(),
        &ctx.scope,
        date,
        rules.as_deref(),
        &memories,
        manner,
    );
    Ok((preamble, turns, definitions))
}

/// Servers that answered a streamed request in one piece. They are asked the plain way from
/// then on, so that their first answer of a run is not thrown away again.
static ONE_PIECE: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Why a streamed run gave no answer.
enum Unstreamed {
    Failed(String),
    /// The server does not stream: its first answer came in one piece, before anything ran.
    OnePiece,
}

/// The run with every model call asked for as a stream, down to its final text. A gateway
/// in front of the model gives up on a connection that stays silent while a long answer is
/// written, and a document the agent writes is one long tool call.
async fn streamed(run: AgentRunner) -> Result<String, Unstreamed> {
    let mut items = run.stream();
    let (mut text, mut any) = (None, false);
    while let Some(item) = items.next().await {
        match item {
            Ok(MultiTurnStreamItem::FinalResponse(response)) => text = Some(response.output()),
            Ok(_) => any = true,
            Err(error) => {
                let error = error.to_string();
                return Err(if !any && error.contains("Invalid content type") {
                    Unstreamed::OnePiece
                } else {
                    Unstreamed::Failed(error)
                });
            }
        }
    }
    text.ok_or_else(|| Unstreamed::Failed("the answer ended before it was whole".to_owned()))
}

/// A failure of the SDK or the model, in words a person can act on: the
/// model's own message when it sent one, without the SDK's type names and
/// the raw answer around it.
fn plain(error: &str) -> String {
    let lower = error.to_lowercase();
    if out_of_steps(error) {
        // The error names the limit the run had.
        let steps: String = lower
            .rsplit(|c: char| !c.is_ascii_digit())
            .find(|part| !part.is_empty())
            .unwrap_or_default()
            .to_owned();
        return match steps.as_str() {
            "" => "The agent did not finish in the steps it has.".to_owned(),
            steps => format!("The agent did not finish in {steps} steps."),
        };
    }
    // The model's server answered with a JSON error: its message is the useful part. A gateway
    // in front of the model wraps the model's own JSON in its message, so look inside again.
    let mut said = message_in(error);
    for _ in 0..2 {
        match said.as_deref().and_then(message_in) {
            Some(inner) => said = Some(inner),
            None => break,
        }
    }
    if let Some(message) = said {
        return cut(
            &format!("The model refused the request: {message}"),
            ERROR_MAX,
        );
    }
    // "SomethingError: what happened" loses the type name.
    let text = match error.split_once(": ") {
        Some((kind, rest)) if kind.ends_with("Error") && !kind.contains(' ') => rest,
        _ => error,
    };
    cut(&format!("The model could not answer: {text}"), ERROR_MAX)
}

/// The message of the first JSON object in `text`, whatever follows it: `error.message`,
/// `message` or `detail`, as servers of chat models name it. A body that was cut short
/// on its way here no longer parses; the first of those strings that is whole is taken.
fn message_in(text: &str) -> Option<String> {
    let body = &text[text.find('{')?..];
    let parsed = serde_json::Deserializer::from_str(body)
        .into_iter::<Value>()
        .next()
        .and_then(Result::ok);
    match parsed {
        Some(value) => ["/error/message", "/message", "/detail"]
            .iter()
            .find_map(|at| value.pointer(at).and_then(Value::as_str))
            .map(str::to_owned),
        None => ["message", "detail"]
            .iter()
            .find_map(|name| whole_string(body, name)),
    }
}

/// The string value of `name` in JSON text that does not parse, when that string is whole.
fn whole_string(body: &str, name: &str) -> Option<String> {
    let opening = format!("\"{name}\":\"");
    let rest = &body[body.find(&opening)? + opening.len()..];
    let mut value = String::new();
    let mut escaped = false;
    for character in rest.chars() {
        match character {
            _ if escaped => {
                value.push(character);
                escaped = false;
            }
            '\\' => escaped = true,
            '"' => return Some(value),
            _ => value.push(character),
        }
    }
    None
}

/// What applying a plan needs.
pub(crate) struct Apply {
    pub(crate) state: Arc<AppState>,
    pub(crate) session: Arc<Session>,
    pub(crate) who: Who,
    pub(crate) runs: Arc<Runs>,
    pub(crate) run: String,
    /// Indexes of the plan items to do, in order.
    pub(crate) items: Vec<usize>,
}

/// Apply the listed items of a plan, in order, as the person who applies it.
/// One failure does not stop the rest.
pub(crate) async fn apply(job: Apply) {
    let actor = job.who.caller.actor.clone();
    history::acting(actor, async move {
        for index in &job.items {
            let call = job
                .runs
                .get(&job.run)
                .and_then(|stored| stored.calls.get(*index).cloned());
            let outcome = match call {
                Some(call) => perform(&job, call.name, call.args).await,
                None => Err("there is no change behind this item".to_owned()),
            };
            job.runs.update(&job.run, |stored| {
                if let Some(item) = stored.run.plan.get_mut(*index) {
                    match outcome {
                        Ok(()) => {
                            item.state = ItemState::Done;
                            item.error = None;
                        }
                        Err(message) => {
                            item.state = ItemState::Failed;
                            item.error = Some(cut(&message, ERROR_MAX));
                        }
                    }
                }
            });
            job.session.announce_agent(&job.run);
        }
        job.runs
            .update(&job.run, |stored| stored.run.applying = false);
        job.session.announce_agent(&job.run);
    })
    .await
}

async fn perform(job: &Apply, name: String, args: Value) -> Result<(), String> {
    // A change a plugin carries out: its tool runs now, because a person said so.
    if let Some(tool) = name.strip_prefix(tools::PLUGIN_CALL) {
        let (live, offered) = crate::plugins::tools::find(&job.state, &job.session, tool)
            .await
            .map_err(|e| e.to_string())?;
        return crate::plugins::tools::call(&job.state, &job.session, &live, &offered, args)
            .await
            .map(drop)
            .map_err(|e| e.to_string());
    }
    let Value::Object(map) = args else {
        return Err("the change is not a set of arguments".to_owned());
    };
    if name == SAVE_SHOT {
        return save_shot(job, &map).await;
    }
    let mut invocation = mcp::invocation_of(&name, &map)?;
    invocation.workspace = Some(job.session.id());
    mcp::run(&job.state, &job.who, invocation)
        .await
        .map(|_| ())
        .map_err(|e| e.message().to_owned())
}

/// Saves a picture the run's browser took as a file of the workspace, under the name asked
/// for, or the next free one when a file of that name is there.
async fn save_shot(job: &Apply, args: &serde_json::Map<String, Value>) -> Result<(), String> {
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
    let (file, path) = (text("file"), text("path"));
    let kept = job
        .runs
        .get(&job.run)
        .is_some_and(|stored| stored.run.shots.iter().any(|shot| shot.file == file));
    if !kept {
        return Err("the picture is no longer kept with this run".to_owned());
    }
    if job.who.caller.in_workspace(&job.session.id()) < Some(crate::instance::Access::Write) {
        return Err("you may only read this workspace".to_owned());
    }
    let from = job.runs.shots_dir(&job.run).join(file);
    // The file is moved into place, so a copy goes: the run keeps its own.
    let copy = from.with_extension("saving");
    tokio::fs::copy(&from, &copy)
        .await
        .map_err(|e| format!("the picture could not be read: {e}"))?;
    let (folder, name) = match path.rsplit_once('/') {
        Some((folder, name)) => (folder, name),
        None => ("", path),
    };
    let saved = job.session.import_file(&copy, Some(folder), name).await;
    if saved.is_err() {
        let _ = tokio::fs::remove_file(&copy).await;
    }
    saved.map(drop).map_err(|e| e.to_string())
}

#[cfg(test)]
mod plain_tests {
    use super::plain;

    #[test]
    fn a_refusal_of_the_model_is_told_in_its_own_words() {
        let error = r#"ProviderResponseError: status 400 Bad Request: {"error": {"message": "This model does not support tool calling."}}"#;
        assert_eq!(
            plain(error),
            "The model refused the request: This model does not support tool calling."
        );
    }

    #[test]
    fn the_message_a_gateway_wraps_is_the_one_shown() {
        let error = r#"ProviderResponseError: status 400: {"error": {"message": "[cx/none] [400]: {\"detail\":\"The model is not supported.\",\"error\":{\"message\":\"The model is not supported.\"}} (request 12)"}}"#;
        assert_eq!(
            plain(error),
            "The model refused the request: The model is not supported."
        );
    }

    #[test]
    fn a_wrapped_message_that_was_cut_short_still_gives_its_whole_part() {
        let error = r#"ProviderResponseError: status 400: {"error": {"message": "[cx/none] [400]: {\"detail\":\"The model is not supported.\",\"error\":{\"code\":\"model_not_found\",\"message\":\"The mod (reset after 23m)"}}"#;
        assert_eq!(
            plain(error),
            "The model refused the request: The model is not supported."
        );
    }

    #[test]
    fn other_failures_lose_the_type_name_only() {
        assert_eq!(
            plain("HttpError: connection refused"),
            "The model could not answer: connection refused"
        );
        assert_eq!(
            plain("MaxTurnsError: (reached max turn limit: 30)"),
            "The agent did not finish in 30 steps."
        );
    }
}
