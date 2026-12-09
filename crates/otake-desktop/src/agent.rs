//! The agent of the workspace on screen: its runs, the scope a request goes
//! to, and the calls that ask, apply, pin and delete. The runs are the
//! server's; the window keeps the last answer and asks again when the server
//! says a run changed (the `agent` event).

use gpui_kit::{AsyncApp, Context, Entity, EventEmitter, SharedString, Subscription, WeakEntity};

use crate::api::{AgentState, Run};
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
    /// The scope a request goes to: "" for the whole workspace, else a folder path.
    pub scope: String,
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
            scope: String::new(),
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

    /// Reads the runs again.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().agent(workspace.id())
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(state) => {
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

    /// Asks the agent in `scope` ("" for the whole workspace). The run comes back at once,
    /// running; its steps arrive as events.
    pub fn ask(&mut self, ask: &str, scope: &str, cx: &mut Context<Self>) {
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().start_run(workspace.id(), ask, scope)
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
