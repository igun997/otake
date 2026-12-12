//! The agent's tools for schedules: it lists them, makes and changes them, and removes them.
//!
//! A schedule the agent makes is in effect at once. What it may grant such a schedule is
//! bounded by the run it makes it in (`ceiling`): the person who asked could have granted
//! it, or the schedule that started the run holds it. A run never hands out more than it
//! has itself.

use std::sync::Arc;

use chrono::{Local, TimeZone as _};
use otake_core::session::Session;
use rig_agent::tool::ToolOutput;
use serde_json::{json, Map, Value};

use super::blocks::cut;
use super::runs::Grants;
use super::schedules::{Draft, Schedule, When};
use super::tools::{failed, invalid, refused, text_of, Ctx, Outcome};
use crate::instance::Access;
use crate::state::{AppState, Caller};
use crate::vault::Use;

pub(super) const TOOLS: [&str; 3] = ["schedules", "schedule_set", "schedule_remove"];

/// The most that `caller` may grant a schedule of this workspace: what they could do
/// themselves. Changes take the right to write; the browser, the secrets that need a yes and
/// the plugins are an admin's to hand out. A secret marked for free use is anyone's.
pub(crate) async fn ceiling(
    state: &Arc<AppState>,
    session: &Arc<Session>,
    caller: &Caller,
) -> Grants {
    let workspace = session.id();
    let access = caller.in_workspace(&workspace).unwrap_or(Access::Read);
    let admin = caller.admin();
    let secrets = state
        .vault
        .list(&workspace)
        .unwrap_or_default()
        .into_iter()
        .filter(|secret| admin || secret.agents == Use::Free)
        .map(|secret| secret.name)
        .collect();
    let mut plugins: Vec<String> = Vec::new();
    if admin {
        for offered in crate::plugins::tools::offered(state, session).await {
            if !offered.tool.changes {
                continue;
            }
            if let Ok((live, _)) = crate::plugins::tools::find(state, session, &offered.name).await
            {
                if !plugins.contains(&live.manifest.id) {
                    plugins.push(live.manifest.id.clone());
                }
            }
        }
    }
    Grants {
        changes: access >= Access::Write,
        browser: admin && session.settings().agent.browser,
        secrets,
        plugins,
    }
}

/// Why `grants` is more than `most` allows, in words; `None` when it is not.
pub(crate) fn beyond(grants: &Grants, most: &Grants) -> Option<String> {
    if grants.within(most) {
        return None;
    }
    let mut over = Vec::new();
    if grants.changes && !most.changes {
        over.push("changing the workspace".to_owned());
    }
    if grants.browser && !most.browser {
        over.push("the browser".to_owned());
    }
    for name in grants
        .secrets
        .iter()
        .filter(|name| !most.secrets.contains(name))
    {
        over.push(format!("the secret `{name}`"));
    }
    for id in grants
        .plugins
        .iter()
        .filter(|id| !most.plugins.contains(id))
    {
        over.push(format!("the plugin `{id}`"));
    }
    Some(format!(
        "a schedule cannot be given {}: that is more than may be granted here",
        over.join(", ")
    ))
}

/// A schedule as one line for the model.
fn line(schedule: &Schedule) -> String {
    let next = match (schedule.enabled, schedule.next) {
        (false, _) => "switched off".to_owned(),
        (true, Some(next)) => Local
            .timestamp_millis_opt(next)
            .single()
            .map(|at| format!("next on {}", at.format("%Y-%m-%d at %H:%M")))
            .unwrap_or_default(),
        (true, None) => "runs no more".to_owned(),
    };
    let mut may = Vec::new();
    if schedule.grants.changes {
        may.push("change the workspace".to_owned());
    }
    if schedule.grants.browser {
        may.push("use the browser".to_owned());
    }
    for name in &schedule.grants.secrets {
        may.push(format!("use the secret `{name}`"));
    }
    for id in &schedule.grants.plugins {
        may.push(format!("run the plugin `{id}`"));
    }
    format!(
        "- [{}] {} · {} · {next} · may {} · asks: {}",
        schedule.id,
        schedule.title,
        schedule.when.text(),
        if may.is_empty() {
            "only read".to_owned()
        } else {
            may.join(", ")
        },
        cut(&schedule.ask.replace('\n', " "), 200),
    )
}

/// `when` as the model writes it.
fn when_of(value: &Value) -> Result<When, rig_agent::tool::ToolExecutionError> {
    let text = |key: &str| {
        value[key]
            .as_str()
            .map(str::trim)
            .unwrap_or_default()
            .to_owned()
    };
    Ok(match value["kind"].as_str().unwrap_or_default() {
        "once" => {
            let naive = chrono::NaiveDateTime::parse_from_str(&text("at"), "%Y-%m-%d %H:%M")
                .map_err(|_| invalid("`at` is the date and time it runs, as 2026-12-31 08:30"))?;
            let at = Local
                .from_local_datetime(&naive)
                .earliest()
                .ok_or_else(|| invalid("that time does not exist on this server's clock"))?;
            When::Once {
                at: at.timestamp_millis(),
            }
        }
        "daily" => When::Daily { time: text("time") },
        "weekly" => When::Weekly {
            days: value["days"]
                .as_array()
                .map(|days| {
                    days.iter()
                        .filter_map(Value::as_u64)
                        .filter_map(|day| u8::try_from(day).ok())
                        .collect()
                })
                .unwrap_or_default(),
            time: text("time"),
        },
        "monthly" => When::Monthly {
            day: value["day"]
                .as_u64()
                .and_then(|day| u8::try_from(day).ok())
                .unwrap_or(0),
            time: text("time"),
        },
        "every" => When::Every {
            minutes: value["minutes"]
                .as_u64()
                .and_then(|minutes| u32::try_from(minutes).ok())
                .unwrap_or(0),
        },
        _ => {
            return Err(invalid(
                "`when.kind` is one of once, daily, weekly, monthly, every",
            ))
        }
    })
}

fn names(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

impl Ctx {
    /// The most a schedule made in this run may be granted.
    async fn ceiling(&self) -> Grants {
        match &self.grants {
            Some(own) => own.clone(),
            None => ceiling(&self.state, &self.session, &self.who.caller).await,
        }
    }

    pub(super) async fn planner(&self, name: &str, map: &Map<String, Value>) -> Outcome {
        let schedules = self.state.agents.schedules_of(&self.session);
        match name {
            "schedules" => {
                let all = schedules.all();
                if all.is_empty() {
                    return Ok(ToolOutput::text("This workspace has no schedules."));
                }
                let lines: Vec<String> = all.iter().map(line).collect();
                Ok(ToolOutput::text(format!(
                    "{}\n\nTimes are the server's own ({}).",
                    lines.join("\n"),
                    Local::now().format("%:z")
                )))
            }
            "schedule_set" => {
                let access = self
                    .who
                    .caller
                    .in_workspace(&self.session.id())
                    .unwrap_or(Access::Read);
                if access < Access::Write {
                    return Err(refused(
                        "the person who asked may only read this workspace, and so may not make schedules in it",
                    ));
                }
                let id = map.get("id").and_then(Value::as_str).map(str::to_owned);
                let grants = match map.get("may") {
                    Some(may) => {
                        // A secret is named as the vault names it.
                        let mut secrets = Vec::new();
                        for name in names(&may["secrets"]) {
                            let found = self
                                .state
                                .vault
                                .find(&self.session.id(), &name)
                                .map_err(failed)?;
                            secrets.push(found.name);
                        }
                        Some(Grants {
                            changes: may["changes"].as_bool().unwrap_or(false),
                            browser: may["browser"].as_bool().unwrap_or(false),
                            secrets,
                            plugins: names(&may["plugins"]),
                        })
                    }
                    None => None,
                };
                let ceiling = self.ceiling().await;
                // A change of the request keeps the grants: they are checked again, since
                // they now go with other words.
                let held = match (&grants, &id) {
                    (Some(grants), _) => grants.clone(),
                    (None, Some(id)) => schedules
                        .get(id)
                        .map(|schedule| schedule.grants)
                        .unwrap_or_default(),
                    (None, None) => Grants::default(),
                };
                if let Some(why) = beyond(&held, &ceiling) {
                    return Err(refused(why));
                }
                let scope = match map.get("scope").and_then(Value::as_str) {
                    Some(scope) => Some(scope.to_owned()),
                    None if id.is_none() => Some(self.scope.clone()),
                    None => None,
                };
                let draft = Draft {
                    title: map.get("title").and_then(Value::as_str).map(str::to_owned),
                    ask: map.get("ask").and_then(Value::as_str).map(str::to_owned),
                    scope,
                    when: map.get("when").map(when_of).transpose()?,
                    enabled: map.get("enabled").and_then(Value::as_bool),
                    grants,
                };
                let maker = (Some(self.who.caller.actor.clone()), access);
                let saved = match &id {
                    // A run a person asked for changes it for that person. A schedule's own
                    // run changes it as what it is.
                    Some(id) => schedules.update(id, draft, self.grants.is_none().then_some(maker)),
                    None => schedules.create(draft, maker, true),
                }
                .map_err(failed)?;
                self.session.announce_agent(&self.run);
                Ok(ToolOutput::text(format!(
                    "The schedule is in effect:\n{}",
                    line(&saved)
                )))
            }
            "schedule_remove" => {
                schedules.remove(&text_of(map, "id")?).map_err(failed)?;
                self.session.announce_agent(&self.run);
                Ok(ToolOutput::text("The schedule is removed."))
            }
            _ => Err(invalid(format!("unknown tool: {name}"))),
        }
    }
}

pub(super) fn step_line(name: &str, args: &Value) -> Option<String> {
    Some(match name {
        "schedules" => "Looking at the schedules".to_owned(),
        "schedule_set" => match args["title"].as_str() {
            Some(title) => format!("Setting the schedule \"{}\"", cut(title, 80)),
            None => "Setting a schedule".to_owned(),
        },
        "schedule_remove" => "Removing a schedule".to_owned(),
        _ => return None,
    })
}

pub(super) fn definitions() -> Vec<(&'static str, &'static str, Value)> {
    vec![
        (
            "schedules",
            "List the schedules of this workspace: requests to the agent that start by themselves. Each comes with its id, when it runs, what its runs may do, and its request.",
            json!({"type": "object", "additionalProperties": false, "properties": {}}),
        ),
        (
            "schedule_set",
            "Make a schedule, or change the one `id` names: a request that the agent runs by itself, once at a time to come or again and again. It is in effect at once. Give `ask` (the full request a later run is given, complete without this conversation), `when`, and `may` (what those runs do without a person; leave out what is not needed). Times are the server's own clock.",
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "id": {"type": "string", "description": "The schedule to change. Without it a new one is made."},
                    "title": {"type": "string", "maxLength": 80, "description": "A few words a person knows it by."},
                    "ask": {"type": "string", "minLength": 1, "maxLength": super::schedules::ASK_MAX},
                    "scope": {"type": "string", "description": "A folder its runs are limited to; \"\" for the whole workspace."},
                    "when": {
                        "type": "object",
                        "required": ["kind"],
                        "description": "once: `at` as \"2026-12-31 08:30\". daily: `time` as \"08:30\". weekly: `days` (1 Monday to 7 Sunday) and `time`. monthly: `day` (1 to 31) and `time`. every: `minutes` (15 at the least).",
                        "properties": {
                            "kind": {"type": "string", "enum": ["once", "daily", "weekly", "monthly", "every"]},
                            "at": {"type": "string"},
                            "time": {"type": "string"},
                            "days": {"type": "array", "items": {"type": "integer", "minimum": 1, "maximum": 7}},
                            "day": {"type": "integer", "minimum": 1, "maximum": 31},
                            "minutes": {"type": "integer", "minimum": 15},
                        },
                    },
                    "may": {
                        "type": "object",
                        "description": "What its runs do without a person. Everything left out is not granted: such a run reads, and what it proposes waits for a person.",
                        "properties": {
                            "changes": {"type": "boolean", "description": "Apply the changes to the workspace it proposes."},
                            "browser": {"type": "boolean", "description": "Use the web browser."},
                            "secrets": {"type": "array", "items": {"type": "string"}, "description": "Names of secrets of the vault it types without asking."},
                            "plugins": {"type": "array", "items": {"type": "string"}, "description": "Ids of plugins whose changing tools it runs."},
                        },
                    },
                    "enabled": {"type": "boolean", "description": "false switches it off without removing it."},
                },
            }),
        ),
        (
            "schedule_remove",
            "Remove a schedule.",
            json!({"type": "object", "additionalProperties": false, "required": ["id"],
                   "properties": {"id": {"type": "string", "minLength": 1}}}),
        ),
    ]
}
