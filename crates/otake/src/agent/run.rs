//! One run of the agent: the rig agent loop over the workspace's model, and
//! how its outcome is kept. Also applying a plan, which runs the proposed
//! calls through the MCP executor as the person who applies.

use std::sync::Arc;

use otake_core::history;
use otake_core::session::Session;
use rig_agent::agent::AgentBuilder;
use rig_core::providers::openai::OpenAIConfig;
use serde_json::Value;

use super::blocks::cut;
use super::runs::{ItemState, RunState, Runs, Stored};
use super::tools::{self, Ctx, Steps, MAX_TURNS};
use crate::mcp::{self, Who};
use crate::state::AppState;

const TITLE_MAX: usize = 80;
const ERROR_MAX: usize = 400;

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
    ctx.change(|stored| finish(stored, outcome));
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
/// at most [`MAX_TURNS`] model calls. Returns the model's final text.
async fn answer(job: Job) -> Result<String, String> {
    let Job { ctx, ask } = job;
    let llm = ctx.session.chat_model();
    // The chat completions route: OpenAI-compatible servers often have no Responses API.
    let model = OpenAIConfig::new(llm.api_key.clone())
        .with_base_url(llm.base_url.clone())
        .client()
        .chat(llm.model.clone());
    let memories = tools::memories_for(&ctx.session, &ask).await;
    let preamble = tools::preamble(
        ctx.session.workspace().name(),
        &ctx.scope,
        &chrono::Local::now().format("%Y-%m-%d").to_string(),
        &memories,
    );
    let definitions = tools::build(&ctx)?;
    let agent = AgentBuilder::new(model)
        .preamble(preamble)
        .dynamic_tools(definitions)
        .build();
    // The reminder sits next to the request: a model reading files in another language otherwise
    // drifts into theirs.
    let request = format!(
        "{ask}\n\n(Reply in the language of the request above. File names and quotes stay as written.)"
    );
    let response = agent
        .prompt(request)
        .max_turns(MAX_TURNS)
        .add_hook(Steps(ctx))
        .await
        .map_err(|e| plain(&e.to_string()))?;
    Ok(response.output())
}

/// A failure of the SDK or the model, in words a person can act on: the
/// model's own message when it sent one, without the SDK's type names and
/// the raw answer around it.
fn plain(error: &str) -> String {
    let lower = error.to_lowercase();
    if lower.contains("maxturns") || lower.contains("max turns") {
        return format!("The agent did not finish in {MAX_TURNS} steps.");
    }
    // The model's server answered with a JSON error: its message is the useful part.
    let said = error
        .find('{')
        .and_then(|at| serde_json::from_str::<Value>(&error[at..]).ok())
        .and_then(|body| {
            body.pointer("/error/message")
                .or_else(|| body.pointer("/message"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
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
    let Value::Object(map) = args else {
        return Err("the change is not a set of arguments".to_owned());
    };
    let mut invocation = mcp::invocation_of(&name, &map)?;
    invocation.workspace = Some(job.session.id());
    mcp::run(&job.state, &job.who, invocation)
        .await
        .map(|_| ())
        .map_err(|e| e.message().to_owned())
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
