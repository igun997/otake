//! The agents plugins bring to a workspace.
//!
//! An agent of a plugin is run by Otake, with the workspace's chat model, beside the
//! workspace's own agent: its instructions come from the plugin, and so do its tools. It is
//! named after its plugin, as a plugin's tools are, so two plugins cannot shadow each other.

use std::sync::Arc;

use otake_core::session::Session;
use otake_core::Error;
use otake_plugin::protocol::Agent;
use serde_json::{json, Value};

use super::tools::{self, Offered};
use super::Live;
use crate::state::AppState;

/// The most of an agent's instructions and of its brief that a run is told, in characters.
const INSTRUCTIONS_MAX: usize = 40_000;
const BRIEF_MAX: usize = 8_000;
const NAME_MAX: usize = 60;
const LINE_MAX: usize = 200;
const SUGGESTIONS_MAX: usize = 4;

/// An agent as a workspace sees it.
#[derive(Clone)]
pub struct Brought {
    /// The plugin's id and the agent's own, joined: `motion:director`.
    pub id: String,
    pub live: Arc<Live>,
    pub agent: Agent,
    pub tools: Vec<Offered>,
}

fn cut(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

impl Brought {
    /// What a person chooses it by.
    pub fn name(&self) -> String {
        cut(self.agent.name.trim(), NAME_MAX)
    }

    pub fn instructions(&self) -> String {
        cut(&self.agent.instructions, INSTRUCTIONS_MAX)
    }

    /// What the plugin says stands in it now, for the run that is about to start. A plugin
    /// that has nothing to say, or does not answer, gives nothing.
    pub async fn brief(&self) -> String {
        let asked = self
            .live
            .call("agent.brief", json!({"agent": self.agent.id}))
            .await;
        let text = asked
            .ok()
            .and_then(|answer| {
                answer
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        cut(text.trim(), BRIEF_MAX)
    }

    /// The agent as the apps list it.
    pub fn listed(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name(),
            "plugin": self.live.manifest.name,
            "description": cut(self.agent.description.trim(), LINE_MAX),
            "suggestions": self
                .agent
                .suggestions
                .iter()
                .map(|line| cut(line.trim(), LINE_MAX))
                .filter(|line| !line.is_empty())
                .take(SUGGESTIONS_MAX)
                .collect::<Vec<_>>(),
        })
    }
}

/// Every agent of the plugins switched on in the workspace. A plugin that does not start
/// brings none.
pub async fn brought(state: &AppState, session: &Arc<Session>) -> Vec<Brought> {
    let mut agents = Vec::new();
    for live in tools::running(state, session) {
        if !live.manifest.provides.agent {
            continue;
        }
        let Ok(described) = live.describe().await else {
            continue;
        };
        for agent in &described.agents {
            if !tools::sound(&agent.id) || agent.name.trim().is_empty() {
                continue;
            }
            agents.push(Brought {
                id: format!("{}:{}", live.manifest.id, agent.id),
                tools: tools::of_agent(&live, described, agent),
                agent: agent.clone(),
                live: live.clone(),
            });
        }
    }
    agents
}

/// The agent a run names.
pub async fn find(state: &AppState, session: &Arc<Session>, id: &str) -> Result<Brought, Error> {
    brought(state, session)
        .await
        .into_iter()
        .find(|agent| agent.id == id)
        .ok_or_else(|| {
            Error::not_found(format!(
                "no plugin that is switched on in this workspace brings an agent `{id}`"
            ))
        })
}
