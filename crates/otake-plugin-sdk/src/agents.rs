//! Agents: a plugin can bring an agent of its own, which Otake runs with the workspace's chat
//! model. Declare it in [`Plugin::describe`](crate::Plugin::describe) with its instructions
//! and the tools it works with, implement [`Agents`], and hand the calls to [`dispatch`].
//!
//! A run does not see the runs before it. What the agent has to know of the plugin's state
//! (the projects it holds, what was made last) is what [`Agents::brief`] answers: Otake asks
//! it before every run and puts the answer under the instructions.
//!
//! A tool is told which files came with the request: `tool.call` carries `attached`, a list of
//! `{path, file}`, where `file` is the name (`@...`) the plugin reads the file by for this call.

use serde_json::{json, Value};

pub use crate::protocol::Agent;
use crate::{Error, Result};

pub trait Agents {
    /// What stands in the plugin now, for the agent `agent` to work from. Empty when there is
    /// nothing to say.
    fn brief(&mut self, agent: &str) -> Result<String> {
        let _ = agent;
        Ok(String::new())
    }
}

/// Answers `agent.brief` with `agents`; `None` for any other method.
pub fn dispatch<A: Agents>(agents: &mut A, method: &str, params: &Value) -> Option<Result<Value>> {
    if method != "agent.brief" {
        return None;
    }
    let Some(agent) = params.get("agent").and_then(Value::as_str) else {
        return Some(Err(Error::invalid("the call names no agent")));
    };
    Some(agents.brief(agent).map(|text| json!({"text": text})))
}
