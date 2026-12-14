//! The agent of the workspace on screen: its runs, the scope a request goes
//! to, and the calls that ask, apply, pin and delete. The runs are the
//! server's; the window keeps the last answer and asks again when the server
//! says a run changed (the `agent` event).

use gpui_kit::{AsyncApp, Context, Entity, EventEmitter, SharedString, Subscription, WeakEntity};

use crate::api::{AgentState, PluginAgent, Run, Task};
use crate::workspace::{Changed, Workspace};

/// What the agent's model changed. Views that show the runs look again.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentChanged {
    Runs,
}

pub struct Agent {
    workspace: Entity<Workspace>,
    /// `None` until the first answer comes in.
    pub state: Option<AgentState>,
    /// Why the runs could not be read, when they could not.
    pub error: Option<SharedString>,
    /// Every run and every coming time of a schedule, with where each stands. `None` until
    /// the first answer comes in.
    pub tasks: Option<Vec<Task>>,
    /// The scope a request goes to: "" for the whole workspace, else a folder path.
    pub scope: String,
    /// The agent a request goes to: "" for the workspace's own, else the id of a plugin's.
    pub who: String,
    /// Files picked for the next request, by their path in the workspace.
    pub attached: Vec<String>,
    /// How many picked files are still on their way to the workspace.
    pub sending: usize,
    _following: Subscription,
}

impl EventEmitter<AgentChanged> for Agent {}

impl Agent {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Agent {
        let following =
            cx.subscribe(
                &workspace,
                |this: &mut Self, _, change: &Changed, cx| match change {
                    Changed::Agent { .. } | Changed::Settings => this.load(cx),
                    _ => {}
                },
            );
        let mut agent = Agent {
            workspace,
            state: None,
            error: None,
            tasks: None,
            scope: String::new(),
            who: String::new(),
            attached: Vec::new(),
            sending: 0,
            _following: following,
        };
        agent.load(cx);
        agent
    }

    /// The runs of the workspace, as the server has them now.
    pub fn runs(&self) -> &[Run] {
        self.state
            .as_ref()
            .map_or(&[], |state| state.runs.as_slice())
    }

    /// The agents plugins bring to the workspace.
    pub fn agents(&self) -> &[PluginAgent] {
        self.state
            .as_ref()
            .map_or(&[], |state| state.agents.as_slice())
    }

    /// The agent of a plugin a request goes to, when it goes to one.
    pub fn guest(&self) -> Option<&PluginAgent> {
        self.agents().iter().find(|agent| agent.id == self.who)
    }

    /// The runs of the agent a request goes to: each agent has its own thread.
    pub fn thread(&self) -> Vec<Run> {
        self.runs()
            .iter()
            .filter(|run| run.agent.as_deref().unwrap_or_default() == self.who)
            .cloned()
            .collect()
    }

    /// Requests to start from, for the agent a request goes to.
    pub fn picks(&self) -> Vec<String> {
        match (self.guest(), &self.state) {
            (Some(guest), _) => guest.suggestions.clone(),
            (None, Some(state)) => state.suggestions.clone(),
            (None, None) => Vec::new(),
        }
    }

    pub fn busy(&self) -> bool {
        self.state.as_ref().is_some_and(|state| state.busy)
    }

    /// Whether a chat model is set up. Until the answer comes, it is assumed.
    pub fn ready(&self) -> bool {
        self.state.as_ref().is_none_or(|state| state.ready)
    }

    /// What the request field says while it is empty: the folder it asks about, or that no chat
    /// model is set up.
    pub fn hint(&self) -> String {
        if !self.ready() {
            return "No chat model is set up".to_owned();
        }
        if let Some(guest) = self.guest() {
            return format!("Tell {} what to make", guest.name);
        }
        match self
            .scope
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
        {
            Some(folder) if !self.scope.is_empty() => format!("Ask about {folder}"),
            _ => "Ask, or tell Otake what to do".to_owned(),
        }
    }

    /// How many tasks need a person now.
    pub fn needing(&self) -> usize {
        self.tasks.as_ref().map_or(0, |tasks| {
            tasks
                .iter()
                .filter(|task| task.status == "needs_action")
                .count()
        })
    }

    /// Reads the tasks again.
    fn load_tasks(&mut self, cx: &mut Context<Self>) {
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().tasks(workspace.id())
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                // A failed read keeps the tasks known: the runs' own error says what is wrong.
                if let Ok(tasks) = answer {
                    this.tasks = Some(tasks);
                    cx.emit(AgentChanged::Runs);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Answers what the run `id` stopped to ask. The run goes on, or ends, by itself.
    pub fn answer_question(&mut self, id: &str, allow: bool, cx: &mut Context<Self>) {
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().answer_run(workspace.id(), id, allow)
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| match answer {
                Ok(()) => this.load(cx),
                Err(error) => this.report(error.message, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Nothing more is wanted of what the run `id` left to do.
    pub fn dismiss(&mut self, id: &str, cx: &mut Context<Self>) {
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().dismiss_run(workspace.id(), id)
        };
        self.answer(call, cx, replace);
        self.load_tasks(cx);
    }

    /// Reads the runs and the tasks again.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.load_tasks(cx);
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().agent(workspace.id())
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(state) => {
                        // An agent whose plugin was switched off is no longer there.
                        if !state.agents.iter().any(|agent| agent.id == this.who) {
                            this.who.clear();
                        }
                        this.state = Some(state);
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error.message.into()),
                }
                cx.emit(AgentChanged::Runs);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Puts the picked files of this computer in the workspace (its attachments folder); the
    /// agent is told of them with the next request.
    pub fn attach(&mut self, files: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let (api, id) = {
            let workspace = self.workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        for file in files {
            let name = file
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (api, id) = (api.clone(), id.clone());
            self.sending += 1;
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                let read = cx
                    .background_executor()
                    .spawn(async move { std::fs::read(file) })
                    .await
                    .map_err(|error| error.to_string());
                let stored = match read {
                    Ok(bytes) => api
                        .upload(&id, None, &name, bytes, "application/octet-stream")
                        .await
                        .map_err(|error| error.message),
                    Err(error) => Err(error),
                };
                this.update(cx, |this, cx| {
                    this.sending = this.sending.saturating_sub(1);
                    match stored {
                        Ok(entry) => this.attached.push(entry.path),
                        Err(message) => this.report(format!("{name}: {message}"), cx),
                    }
                    cx.emit(AgentChanged::Runs);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        cx.emit(AgentChanged::Runs);
        cx.notify();
    }

    /// Takes a picked file off the next request. It stays in the workspace.
    pub fn detach(&mut self, path: &str, cx: &mut Context<Self>) {
        self.attached.retain(|known| known != path);
        cx.emit(AgentChanged::Runs);
        cx.notify();
    }

    /// Asks the agent in `scope` ("" for the whole workspace), with the files picked for this
    /// request. The run comes back at once, running; its steps arrive as events.
    pub fn ask(&mut self, ask: &str, scope: &str, cx: &mut Context<Self>) {
        let attached = std::mem::take(&mut self.attached);
        let call = {
            let workspace = self.workspace.read(cx);
            workspace
                .api()
                .start_run(workspace.id(), ask, scope, &attached, &self.who)
        };
        self.answer(call, cx, |state, run| {
            state.busy = true;
            state.runs.push(run);
        });
    }

    /// Applies the plan items at `items` of the run `id`.
    pub fn apply(&mut self, id: &str, items: Vec<usize>, cx: &mut Context<Self>) {
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().apply_run(workspace.id(), id, &items)
        };
        self.answer(call, cx, replace);
    }

    pub fn pin(&mut self, id: &str, pinned: bool, cx: &mut Context<Self>) {
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().pin_run(workspace.id(), id, pinned)
        };
        self.answer(call, cx, replace);
    }

    /// Takes the run `id` out of the history.
    pub fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().delete_run(workspace.id(), id)
        };
        let id = id.to_owned();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(()) => {
                        if let Some(state) = &mut this.state {
                            state.runs.retain(|run| run.id != id);
                        }
                    }
                    Err(error) => this.report(error.message, cx),
                }
                cx.emit(AgentChanged::Runs);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Runs a call that answers with a run, and puts the answer into the state with `put`.
    fn answer(
        &mut self,
        call: crate::api::Call<Run>,
        cx: &mut Context<Self>,
        put: impl FnOnce(&mut AgentState, Run) + 'static,
    ) {
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(run) => {
                        if let Some(state) = &mut this.state {
                            put(state, run);
                        }
                    }
                    Err(error) => this.report(error.message, cx),
                }
                cx.emit(AgentChanged::Runs);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Says what went wrong, as a toast of the window.
    fn report(&self, message: String, cx: &mut Context<Self>) {
        self.workspace.update(cx, |_, cx| {
            cx.emit(Changed::Failed {
                message: message.into(),
            });
        });
    }
}

/// Puts a run's new state in place of the run it was.
fn replace(state: &mut AgentState, run: Run) {
    match state.runs.iter_mut().find(|known| known.id == run.id) {
        Some(known) => *known = run,
        None => state.runs.push(run),
    }
}
