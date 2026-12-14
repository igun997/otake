//! The tools plugins offer in a workspace, for its agent and for MCP clients.
//!
//! A tool is named after its plugin, so two plugins cannot shadow each other or a tool of
//! Otake. A tool that changes something says so: the agent never runs such a tool, it puts
//! it into the plan a person applies.
//!
//! A plugin that keeps folders in step gets one more tool, made by Otake: `sync`, which
//! runs the passes of its links now and says how each stands.

use std::sync::Arc;

use otake_core::session::Session;
use otake_core::Error;
use otake_plugin::protocol::{Describe, Tool};
use serde_json::{json, Value};

use super::{connector, Live, Local};
use crate::state::AppState;

/// The name of the tool Otake makes for a plugin that syncs.
const SYNC: &str = "sync";

/// A tool as callers of a workspace see it.
#[derive(Debug, Clone)]
pub struct Offered {
    /// The plugin's id and the tool's own name, joined: `google_drive_search`.
    pub name: String,
    /// What the plugin is called, for a person.
    pub plugin: String,
    pub tool: Tool,
    /// Made by Otake for a plugin that syncs: it runs the passes of the plugin's links.
    pub sync: bool,
    /// An agent of the plugin names it: it is that agent's alone, and neither the workspace's
    /// agent nor an MCP client is given it.
    pub owned: bool,
}

impl Offered {
    /// Whether a call writes anything, in the workspace or outside: a connection that only
    /// reads may not make it. A sync is not a change the caller chooses, so the agent runs
    /// it without a plan, but it does write.
    pub fn writes(&self) -> bool {
        self.tool.changes || self.sync
    }
}

fn offered_name(plugin: &str, tool: &str) -> String {
    format!("{}_{tool}", plugin.replace('-', "_"))
}

/// A tool's own name: short, and safe as part of a function name of any model.
pub(super) fn sound(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The plugins that are switched on in the workspace and have tools or links, running.
pub(super) fn running(state: &AppState, session: &Arc<Session>) -> Vec<Arc<Live>> {
    state
        .plugins
        .installed()
        .iter()
        .filter(|plugin| {
            let provides = &plugin.manifest.provides;
            provides.tools || provides.connector || provides.agent
        })
        .filter(|plugin| Local::load(session, &plugin.manifest.id).enabled)
        .filter_map(|plugin| state.plugins.live(state, session, &plugin.manifest.id).ok())
        .collect()
}

/// The tools of one running plugin: its own, and the sync Otake makes for one that keeps
/// folders in step and has no `sync` of its own.
fn tools_of(live: &Live, described: &Describe) -> Vec<Offered> {
    let offer = |tool: Tool, sync: bool| Offered {
        name: offered_name(&live.manifest.id, &tool.name),
        plugin: live.manifest.name.clone(),
        owned: described
            .agents
            .iter()
            .any(|agent| agent.tools.contains(&tool.name)),
        tool,
        sync,
    };
    let mut tools: Vec<Offered> = described
        .tools
        .iter()
        .filter(|tool| sound(&tool.name))
        .map(|tool| offer(tool.clone(), false))
        .collect();
    if live.manifest.provides.connector && !tools.iter().any(|tool| tool.tool.name == SYNC) {
        tools.push(offer(
            Tool {
                name: SYNC.to_owned(),
                description: format!(
                    "Bring the folders of this workspace that are linked with {} in step with it now, both ways, and say how each link stands.",
                    live.manifest.name
                ),
                schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
                changes: false,
            },
            true,
        ));
    }
    tools
}

/// Every tool of the plugins switched on in the workspace, but for those an agent of a
/// plugin keeps to itself. A plugin that does not start offers none; why it does not is shown
/// with the plugin, not here.
pub async fn offered(state: &AppState, session: &Arc<Session>) -> Vec<Offered> {
    let mut tools = Vec::new();
    for live in running(state, session) {
        if let Ok(described) = live.describe().await {
            tools.extend(
                tools_of(&live, described)
                    .into_iter()
                    .filter(|tool| !tool.owned),
            );
        }
    }
    tools
}

/// The tools an agent of a plugin works with: those of its plugin that it names.
pub fn of_agent(
    live: &Live,
    described: &Describe,
    agent: &otake_plugin::protocol::Agent,
) -> Vec<Offered> {
    tools_of(live, described)
        .into_iter()
        .filter(|tool| agent.tools.contains(&tool.tool.name))
        .collect()
}

/// Every tool a plugin offers in any open workspace, once each: what a caller that is not
/// in one workspace (an MCP client) is shown. A tool is the same wherever its plugin is on.
pub async fn offered_anywhere(state: &AppState) -> Vec<Offered> {
    let mut tools: Vec<Offered> = Vec::new();
    for session in state.open_sessions().await {
        for tool in offered(state, &session).await {
            if !tools.iter().any(|known| known.name == tool.name) {
                tools.push(tool);
            }
        }
    }
    tools.sort_by(|a, b| a.name.cmp(&b.name));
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
        if let Some(offered) = tools_of(&live, described)
            .into_iter()
            .find(|offered| offered.name == name)
        {
            return Ok((live, offered));
        }
    }
    Err(Error::not_found(format!(
        "no plugin that is switched on in this workspace has a tool `{name}`"
    )))
}

/// Runs a tool and answers what it said.
pub async fn call(
    state: &Arc<AppState>,
    session: &Arc<Session>,
    live: &Live,
    offered: &Offered,
    args: Value,
) -> Result<String, Error> {
    call_with(state, session, live, offered, args, &[]).await
}

/// Runs a tool for a request that brought files along: each of `attached` (paths of the
/// workspace) is lent to the plugin for this call, and the tool is told the name it reads
/// each by.
pub async fn call_with(
    state: &Arc<AppState>,
    session: &Arc<Session>,
    live: &Live,
    offered: &Offered,
    args: Value,
    attached: &[String],
) -> Result<String, Error> {
    if offered.sync {
        return connector::sync_for(state, session, &live.manifest.id, &live.manifest.name).await;
    }
    let mut lent = Vec::new();
    for path in attached {
        // A file that is gone since the request is left out, not a failure of the tool.
        if let Ok(file) = session.workspace().abs(path) {
            if file.is_file() {
                lent.push((path, live.lend(file)));
            }
        }
    }
    let files: Vec<Value> = lent
        .iter()
        .map(|(path, lent)| json!({"path": path, "file": lent.name()}))
        .collect();
    let mut params = json!({"name": offered.tool.name, "args": args});
    if !files.is_empty() {
        params["attached"] = Value::Array(files);
    }
    let answer = live.call("tool.call", params).await?;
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
