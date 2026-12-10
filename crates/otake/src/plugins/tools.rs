//! The tools plugins offer in a workspace, for its agent and for MCP clients.
//!
//! A tool is named after its plugin, so two plugins cannot shadow each other or a tool of
//! Otake. A tool that changes something says so: the agent never runs such a tool, it puts
//! it into the plan a person applies.

use std::sync::Arc;

use otake_core::session::Session;
use otake_core::Error;
use otake_plugin::protocol::Tool;
use serde_json::{json, Value};

use super::{Live, Local};
use crate::state::AppState;

/// A tool as callers of a workspace see it.
#[derive(Debug, Clone)]
pub struct Offered {
    /// The plugin's id and the tool's own name, joined: `google_drive_search`.
    pub name: String,
    /// What the plugin is called, for a person.
    pub plugin: String,
    pub tool: Tool,
}

fn offered_name(plugin: &str, tool: &str) -> String {
    format!("{}_{tool}", plugin.replace('-', "_"))
}

/// A tool's own name: short, and safe as part of a function name of any model.
fn sound(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The plugins that are switched on in the workspace and say they have tools, running.
fn running(state: &AppState, session: &Arc<Session>) -> Vec<Arc<Live>> {
    state
        .plugins
        .installed()
        .iter()
        .filter(|plugin| plugin.manifest.provides.tools)
        .filter(|plugin| Local::load(session, &plugin.manifest.id).enabled)
        .filter_map(|plugin| state.plugins.live(state, session, &plugin.manifest.id).ok())
        .collect()
}

/// Every tool of the plugins switched on in the workspace. A plugin that does not start
/// offers none; why it does not is shown with the plugin, not here.
pub async fn offered(state: &AppState, session: &Arc<Session>) -> Vec<Offered> {
    let mut tools = Vec::new();
    for live in running(state, session) {
        let Ok(described) = live.describe().await else {
            continue;
        };
        for tool in &described.tools {
            if sound(&tool.name) {
                tools.push(Offered {
                    name: offered_name(&live.manifest.id, &tool.name),
                    plugin: live.manifest.name.clone(),
                    tool: tool.clone(),
                });
            }
        }
    }
    tools
}

/// The tool called `name` in the workspace, and the plugin that has it.
pub async fn find(
    state: &AppState,
    session: &Arc<Session>,
    name: &str,
) -> Result<(Arc<Live>, Offered), Error> {
    for live in running(state, session) {
        let Ok(described) = live.describe().await else {
            continue;
        };
        let found = described
            .tools
            .iter()
            .find(|tool| sound(&tool.name) && offered_name(&live.manifest.id, &tool.name) == name);
        if let Some(tool) = found {
            let offered = Offered {
                name: name.to_owned(),
                plugin: live.manifest.name.clone(),
                tool: tool.clone(),
            };
            return Ok((live, offered));
        }
    }
    Err(Error::not_found(format!(
        "no plugin of this workspace has a tool `{name}`"
    )))
}

/// Runs a tool and answers what it said.
pub async fn call(live: &Live, tool: &Tool, args: Value) -> Result<String, Error> {
    let answer = live
        .call("tool.call", json!({"name": tool.name, "args": args}))
        .await?;
    Ok(match answer.get("text").and_then(Value::as_str) {
        Some(text) => text.to_owned(),
        None => answer.to_string(),
    })
}

/// What a call would do, in a line for the plan. A plugin that has no words for it gets
/// the tool's name.
pub async fn preview(live: &Live, tool: &Tool, args: &Value) -> String {
    let asked = live
        .call("tool.preview", json!({"name": tool.name, "args": args}))
        .await;
    let line = asked
        .ok()
        .and_then(|answer| {
            answer
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .filter(|line| !line.trim().is_empty())
        .unwrap_or_else(|| tool.name.replace('_', " "));
    line.chars().take(200).collect()
}
